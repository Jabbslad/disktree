//! Only same-length candidates are opened. Sample hashes never establish equality.
use disktree_scanner::{NodeId, NodeKind, TreeArena};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
};

#[cfg(all(test, unix))]
mod bench;
mod cache;
#[cfg(all(test, unix))]
mod tests;
pub(in crate::tui) mod verify;

const SAMPLE: usize = 64 * 1024;
const BLOCK: usize = 1024 * 1024;
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::tui) struct Stamp {
    pub(in crate::tui) len: u64,
    pub(in crate::tui) directory: bool,
    modified: std::time::SystemTime,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64, u64),
}
impl Stamp {
    fn from(meta: &fs::Metadata) -> io::Result<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        if !meta.is_file() && !meta.is_dir() {
            return Err(io::Error::other("Not a regular file or folder"));
        }
        Ok(Self {
            len: meta.len(),
            directory: meta.is_dir(),
            modified: meta.modified()?,
            #[cfg(unix)]
            identity: (
                meta.dev(),
                meta.ino(),
                meta.ctime(),
                meta.ctime_nsec(),
                meta.nlink(),
            ),
        })
    }
    pub(in crate::tui) fn at(path: &Path) -> io::Result<Self> {
        if !path.is_absolute() || path.canonicalize()? != path {
            return Err(io::Error::other("Ambiguous or linked path"));
        }
        Self::from(&fs::symlink_metadata(path)?)
    }
    pub(in crate::tui) const fn distinct(&self, other: &Self) -> bool {
        #[cfg(unix)]
        {
            self.identity.0 != other.identity.0
                || self.identity.1 != other.identity.1
        }
        #[cfg(not(unix))]
        {
            let _ = other;
            false
        }
    }
    const fn independent(&self) -> bool {
        #[cfg(unix)]
        {
            self.identity.4 == 1
        }
        #[cfg(not(unix))]
        {
            false
        }
    }
}
#[derive(Clone, Debug)]
pub(in crate::tui) struct CopyFile {
    pub(in crate::tui) path: PathBuf,
    pub(in crate::tui) stamp: Stamp,
}
impl CopyFile {
    pub(in crate::tui) fn unchanged(&self) -> bool {
        Stamp::at(&self.path).is_ok_and(|s| s == self.stamp)
    }
}
#[derive(Default)]
pub(super) struct Progress {
    pub(super) cancel: AtomicBool,
    pub(super) files: AtomicU64,
    pub(super) bytes: AtomicU64,
    pub(super) skipped: AtomicU64,
    pub(super) hits: AtomicU64,
    pub(super) total: AtomicU64,
    pub(super) done: AtomicU64,
    pub(super) cache_error: AtomicBool,
}
impl Progress {
    fn check(&self) -> io::Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            Err(io::Error::other("Cancelled"))
        } else {
            Ok(())
        }
    }
    fn advance(&self, n: u64) {
        let _ = self.done.fetch_update(
            Ordering::Relaxed,
            Ordering::Relaxed,
            |old| Some(old.saturating_add(n)),
        );
    }
    fn skip(&self) {
        self.skipped.fetch_add(1, Ordering::Relaxed);
    }
}
#[derive(Default)]
pub(super) struct Results {
    pub(super) groups: Vec<Vec<CopyFile>>,
}
impl Results {
    pub(super) fn excess(&self) -> u64 {
        self.groups.iter().fold(0u64, |sum, g| {
            sum.saturating_add(
                g[0].stamp.len.saturating_mul((g.len() - 1) as u64),
            )
        })
    }
}

pub(super) struct Job {
    pub(super) started: std::time::Instant,
    pub(super) progress: Arc<Progress>,
    pub(super) rx: mpsc::Receiver<Results>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.progress.cancel.store(true, Ordering::Relaxed);
    }
}
impl Job {
    pub(super) fn start(
        tree: Arc<TreeArena>,
        root: NodeId,
        hidden: bool,
    ) -> io::Result<Self> {
        let progress = Arc::<Progress>::default();
        let state = Arc::clone(&progress);
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("dtree-duplicates".into())
            .spawn(move || {
                let mut cache = cache::Cache::load();
                if let Ok(data) =
                    scan_with_cache(&tree, root, hidden, &state, &mut cache)
                    && state.check().is_ok()
                {
                    if cache.save().is_err() {
                        state.cache_error.store(true, Ordering::Relaxed);
                    }
                    let _ = tx.send(data);
                }
            })?;
        Ok(Self {
            progress,
            rx,
            started: std::time::Instant::now(),
        })
    }
}

#[cfg(target_os = "linux")]
fn open(path: &Path) -> io::Result<File> {
    use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, openat2};
    Ok(File::from(openat2(
        CWD,
        path,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOFOLLOW,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    )?))
}
#[cfg(not(target_os = "linux"))]
fn open(path: &Path) -> io::Result<File> {
    File::open(path)
}

fn digest(
    item: &CopyFile,
    sample: bool,
    buf: &mut [u8],
    progress: &Progress,
) -> io::Result<[u8; 32]> {
    progress.check()?;
    let mut file = open(&item.path)?;
    if Stamp::from(&file.metadata()?)? != item.stamp {
        return Err(io::Error::other("File changed"));
    }
    let mut hash = Sha256::new();
    let mut left = item.stamp.len;
    let partial = sample && left > 2 * SAMPLE as u64;
    while left > 0 {
        progress.check()?;
        let n = if partial {
            SAMPLE
        } else {
            left.min(buf.len() as u64) as usize
        };
        file.read_exact(&mut buf[..n])?;
        hash.update(&buf[..n]);
        progress.bytes.fetch_add(n as u64, Ordering::Relaxed);
        progress.advance(n as u64);
        left -= n as u64;
        if partial && left > 0 {
            left = SAMPLE as u64;
            file.seek(SeekFrom::Start(item.stamp.len - left))?;
        }
    }
    if Stamp::from(&file.metadata()?)? != item.stamp || !item.unchanged() {
        return Err(io::Error::other("File changed"));
    }
    Ok(hash.finalize().into())
}

// Do not treat files already in a trash directory as a surviving backup.
fn is_bin(name: &str) -> bool {
    matches!(name, "Trash" | ".Trash" | ".Trashes" | "$RECYCLE.BIN")
        || name.starts_with(".Trash-")
}
pub(in crate::tui) fn in_trash(path: &Path) -> bool {
    path.iter().any(|name| name.to_str().is_some_and(is_bin))
}

#[cfg(all(test, unix))]
fn scan(
    tree: &TreeArena,
    root: NodeId,
    hidden: bool,
    progress: &Progress,
) -> io::Result<Results> {
    let tmp = tempfile::tempdir()?;
    let mut cache = cache::Cache::load_from(&tmp.path().join("test-cache"));
    scan_with_cache(tree, root, hidden, progress, &mut cache)
}

const fn budget(len: u64) -> u64 {
    if len > 2 * SAMPLE as u64 {
        len.saturating_add(2 * SAMPLE as u64)
    } else {
        len
    }
}

fn scan_with_cache(
    tree: &TreeArena,
    root: NodeId,
    hidden: bool,
    progress: &Progress,
    cache: &mut cache::Cache,
) -> io::Result<Results> {
    let mut work = vec![root];
    let mut candidates = Vec::new();
    while let Some(dir) = work.pop() {
        progress.check()?;
        for (id, node, name) in tree.child_entries(dir) {
            progress.check()?;
            if !hidden && node.hidden() {
                continue;
            }
            if node.read_error()
                || (node.is_dir() && is_bin(name))
                || node.lossy_name()
                || name.contains('\u{fffd}')
                || name.chars().any(char::is_control)
            {
                progress.skip();
                continue;
            }
            if node.is_dir() {
                work.push(id);
            } else if node.kind() == NodeKind::File && node.apparent_bytes > 0 {
                candidates.push((node.apparent_bytes, id));
                progress.files.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    candidates.sort_unstable_by_key(|&(len, _)| std::cmp::Reverse(len));
    let planned = candidates
        .chunk_by(|a, b| a.0 == b.0)
        .filter(|b| b.len() > 1)
        .fold(0u64, |sum, b| {
            sum.saturating_add(budget(b[0].0).saturating_mul(b.len() as u64))
        });
    progress.total.store(planned, Ordering::Relaxed);
    let mut buf = vec![0; BLOCK];
    let mut results = Results::default();
    for batch in candidates.chunk_by(|a, b| a.0 == b.0) {
        progress.check()?;
        if batch.len() < 2 {
            continue;
        }
        let mut items = Vec::new();
        let len = batch[0].0;
        let start = progress.done.load(Ordering::Relaxed);
        #[cfg(unix)]
        let mut seen = rustc_hash::FxHashSet::default();
        for &(len, id) in batch {
            progress.check()?;
            let path = tree.path_of(id);
            let Ok(stamp) = Stamp::at(&path) else {
                progress.skip();
                continue;
            };
            if !stamp.independent() || stamp.directory || stamp.len != len {
                progress.skip();
                continue;
            }
            // Bind mounts may expose one inode twice even with nlink == 1.
            #[cfg(unix)]
            if !seen.insert((stamp.identity.0, stamp.identity.1)) {
                progress.skip();
                continue;
            }
            let cached = cache.get(&stamp);
            if cached.is_some() {
                // A cached digest cannot establish current read access or identity.
                if !open(&path)
                    .and_then(|f| Stamp::from(&f.metadata()?))
                    .is_ok_and(|s| s == stamp)
                {
                    progress.skip();
                    continue;
                }
                progress.hits.fetch_add(1, Ordering::Relaxed);
            }
            items.push((CopyFile { path, stamp }, cached));
        }
        // Mixed batches must compare cached and new files together. Otherwise a
        // newly copied model could never match an older cached original.
        if len > 2 * SAMPLE as u64
            && items.iter().any(|(_, hash)| hash.is_none())
        {
            let mut samples = BTreeMap::<_, Vec<_>>::new();
            for (file, hash) in std::mem::take(&mut items) {
                progress.check()?;
                if let Ok(sample) = digest(&file, true, &mut buf, progress) {
                    samples.entry(sample).or_default().push((file, hash));
                } else {
                    progress.skip();
                }
            }
            for group in samples.into_values() {
                if group.len() > 1 {
                    items.extend(group);
                } else {
                    progress.advance(len);
                }
            }
        }
        let mut verified = BTreeMap::<_, Vec<_>>::new();
        for (item, cached) in items {
            progress.check()?;
            let key = if let Some(hash) = cached {
                progress.advance(len);
                hash
            } else if let Ok(hash) = digest(&item, false, &mut buf, progress) {
                cache.put(&item.stamp, hash);
                hash
            } else {
                progress.skip();
                continue;
            };
            verified.entry(key).or_default().push(item);
        }
        results
            .groups
            .extend(verified.into_values().filter(|g| g.len() > 1));
        progress.done.store(
            start
                .saturating_add(budget(len).saturating_mul(batch.len() as u64)),
            Ordering::Relaxed,
        );
    }
    // Recheck names after the last large read, not only when each file was hashed.
    for group in &mut results.groups {
        progress.check()?;
        group.retain(|item| {
            if item.unchanged() {
                true
            } else {
                progress.skip();
                false
            }
        });
        group.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    }
    results.groups.retain(|group| group.len() > 1);
    results.groups.sort_by_key(|g| {
        std::cmp::Reverse(g[0].stamp.len.saturating_mul((g.len() - 1) as u64))
    });
    Ok(results)
}
