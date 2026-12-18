//! A scan match is only a candidate, never proof for removal.
use super::{BLOCK, CopyFile, Stamp, open};
use std::{
    fs::File,
    io::{self, Read},
    sync::atomic::{AtomicBool, Ordering},
};

fn check(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
    }
    Ok(())
}

fn open_copy(item: &CopyFile, cancel: &AtomicBool) -> io::Result<File> {
    check(cancel)?;
    // Reject known substitutions before even opening a possible special file.
    if Stamp::at(&item.path)? != item.stamp {
        return Err(io::Error::other("Duplicate path changed"));
    }
    check(cancel)?;
    open(&item.path)
}

fn validate(item: &CopyFile, file: &File) -> io::Result<()> {
    // An open descriptor can outlive a rename or replacement of its path.
    if Stamp::from(&file.metadata()?)? != item.stamp
        || Stamp::at(&item.path)? != item.stamp
    {
        return Err(io::Error::other("Duplicate changed during verification"));
    }
    Ok(())
}

fn compare(
    mut left: &File,
    mut right: &File,
    mut remaining: u64,
    cancel: &AtomicBool,
) -> io::Result<()> {
    let mut a = vec![0; BLOCK];
    let mut b = vec![0; BLOCK];
    while remaining > 0 {
        check(cancel)?;
        let count = remaining.min(BLOCK as u64) as usize;
        left.read_exact(&mut a[..count])?;
        check(cancel)?;
        right.read_exact(&mut b[..count])?;
        if a[..count] != b[..count] {
            return Err(io::Error::other("Duplicate contents differ"));
        }
        remaining -= count as u64;
    }
    // A matching prefix is insufficient even if metadata still reports it.
    for mut file in [left, right] {
        check(cancel)?;
        if file.read(&mut [0])? != 0 {
            return Err(io::Error::other("Duplicate length changed"));
        }
    }
    Ok(())
}

pub(in crate::tui) fn verify(
    target: &CopyFile,
    survivor: &CopyFile,
    cancel: &AtomicBool,
) -> io::Result<()> {
    check(cancel)?;
    let len = target.stamp.len;
    if len == 0
        || len != survivor.stamp.len
        || target.stamp.directory
        || survivor.stamp.directory
        || target.path == survivor.path
        || !target.stamp.independent()
        || !survivor.stamp.independent()
        || !target.stamp.distinct(&survivor.stamp)
    {
        return Err(io::Error::other("Not independent duplicate files"));
    }
    let first = open_copy(target, cancel)?;
    let second = open_copy(survivor, cancel)?;
    validate(target, &first)?;
    validate(survivor, &second)?;
    compare(&first, &second, len, cancel)?;
    check(cancel)?;
    validate(survivor, &second)?;
    validate(target, &first)?;
    check(cancel)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink, path::PathBuf};

    fn snapshot(path: PathBuf) -> CopyFile {
        let stamp = Stamp::at(&path).unwrap();
        CopyFile { path, stamp }
    }

    fn pair(a: &[u8], b: &[u8]) -> (tempfile::TempDir, CopyFile, CopyFile) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let first = root.join("first");
        let second = root.join("second");
        fs::write(&first, a).unwrap();
        fs::write(&second, b).unwrap();
        (dir, snapshot(first), snapshot(second))
    }

    #[test]
    fn compares_middle_and_partial_final_block() {
        let mut bytes = vec![42; 2 * BLOCK + 1];
        let (_dir, a, b) = pair(&bytes, &bytes);
        let cancel = AtomicBool::new(false);
        verify(&a, &b, &cancel).unwrap();
        for index in [BLOCK, 2 * BLOCK] {
            bytes[index] = 0;
            fs::write(&b.path, &bytes).unwrap();
            let updated = snapshot(b.path.clone());
            assert!(verify(&a, &updated, &cancel).is_err());
            bytes[index] = 42;
        }
    }

    #[test]
    fn rejects_empty_unequal_and_incorrect_read_lengths() {
        let cancel = AtomicBool::new(false);
        let (_dir, a, b) = pair(b"", b"");
        assert!(verify(&a, &b, &cancel).is_err());
        let (_dir, a, b) = pair(b"ab", b"abc");
        assert!(verify(&a, &b, &cancel).is_err());
        for len in [2, 3] {
            let left = open(&a.path).unwrap();
            let right = open(&b.path).unwrap();
            assert!(compare(&left, &right, len, &cancel).is_err());
        }
    }

    #[test]
    fn rejects_aliases_links_and_directories() {
        let (dir, a, b) = pair(b"same", b"same");
        let cancel = AtomicBool::new(false);
        assert!(verify(&a, &a, &cancel).is_err());
        let root = dir.path().canonicalize().unwrap();
        let link = root.join("link");
        symlink(&b.path, &link).unwrap();
        let alias = CopyFile {
            path: link,
            stamp: b.stamp.clone(),
        };
        assert!(verify(&a, &alias, &cancel).is_err());
        fs::hard_link(&b.path, root.join("hard")).unwrap();
        let linked = snapshot(b.path);
        assert!(verify(&a, &linked, &cancel).is_err());
        assert!(verify(&snapshot(root), &a, &cancel).is_err());
    }

    #[test]
    fn rejects_replacement_even_with_identical_contents() {
        let (_dir, a, b) = pair(b"same", b"same");
        let cancel = AtomicBool::new(false);
        let old = open(&b.path).unwrap();
        let replacement = b.path.with_extension("new");
        fs::write(&replacement, b"same").unwrap();
        fs::rename(replacement, &b.path).unwrap();
        assert!(verify(&a, &b, &cancel).is_err());
        let current = snapshot(b.path);
        assert!(validate(&current, &old).is_err());
        fs::write(&a.path, b"changed length").unwrap();
        assert!(verify(&a, &current, &cancel).is_err());
    }

    #[test]
    fn cancellation_precedes_open_and_interrupts_comparison() {
        let (_dir, a, b) = pair(b"same", b"same");
        let cancel = AtomicBool::new(true);
        let left = open(&a.path).unwrap();
        let right = open(&b.path).unwrap();
        assert_eq!(
            compare(&left, &right, 4, &cancel).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        fs::remove_file(&a.path).unwrap();
        assert_eq!(
            verify(&a, &b, &cancel).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
    }
}
