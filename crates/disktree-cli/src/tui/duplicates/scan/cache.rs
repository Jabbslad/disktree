//! Full hashes are hints for grouping, never authority to remove a file.
use super::Stamp;
use std::{io, path::Path};

#[cfg(unix)]
use {
    sha2::{Digest, Sha256},
    std::{
        collections::{BTreeMap, HashMap},
        env, fs,
        io::{Read, Write},
        os::unix::fs::{DirBuilderExt, MetadataExt},
        path::PathBuf,
        time::UNIX_EPOCH,
    },
    tempfile::NamedTempFile,
};

type Hash = [u8; 32];

#[cfg(unix)]
const VERSION: &[u8; 8] = b"DTHASH01";
// One fixed-size key and one full digest per record, oldest first. Limit
// the payload to 8 MiB even when scanning millions of distinct candidates.
#[cfg(unix)]
const LIMIT: usize = 131_072;
#[cfg(unix)]
const RECORD: usize = 2 * size_of::<Hash>();
#[cfg(unix)]
const MAX_BYTES: usize = VERSION.len() + RECORD * LIMIT + size_of::<Hash>();

#[cfg(unix)]
fn key(stamp: &Stamp) -> Option<Hash> {
    let (dev, ino, seconds, nanos, links) = stamp.identity;
    if stamp.directory
        || stamp.len == 0
        || !stamp.independent()
        || ino == 0
        || !(0..1_000_000_000).contains(&nanos)
    {
        return None;
    }
    // Preserve pre-epoch times without rounding or aliasing their magnitude.
    let modified = match stamp.modified.duration_since(UNIX_EPOCH) {
        Ok(delta) => i128::try_from(delta.as_nanos()).ok()?,
        Err(error) => -i128::try_from(error.duration().as_nanos()).ok()?,
    };
    // Hash fixed-width fields so the file need not expose raw inode metadata.
    Some(
        Sha256::new()
            .chain_update(VERSION)
            .chain_update(dev.to_le_bytes())
            .chain_update(ino.to_le_bytes())
            .chain_update(seconds.to_le_bytes())
            .chain_update(nanos.to_le_bytes())
            .chain_update(links.to_le_bytes())
            .chain_update(stamp.len.to_le_bytes())
            .chain_update(modified.to_le_bytes())
            .finalize()
            .into(),
    )
}

#[derive(Default)]
pub(super) struct Cache {
    #[cfg(unix)]
    path: Option<PathBuf>,
    #[cfg(unix)]
    entries: HashMap<Hash, (Hash, u64)>,
    #[cfg(unix)]
    ages: BTreeMap<u64, Hash>,
    #[cfg(unix)]
    first_touch: u64,
}

#[cfg(unix)]
impl Cache {
    pub(super) fn load() -> Self {
        let base = env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| {
                env::home_dir()
                    .filter(|p| p.is_absolute())
                    .map(|home| home.join(".cache"))
            });
        let Some(base) = base else {
            return Self::default();
        };
        Self::load_from(&base.join("disktree-cli/duplicate-hashes"))
    }

    pub(super) fn load_from(path: &Path) -> Self {
        let Ok(path) = std::path::absolute(path) else {
            return Self::default();
        };
        let mut cache = Self::default();
        if cache.read(&path).is_none() {
            // A duplicate key near the end invalidates even the prefix.
            cache.entries.clear();
            cache.ages.clear();
        }
        cache.first_touch = cache.ages.len() as u64;
        cache.path = Some(path);
        cache
    }

    fn read(&mut self, path: &Path) -> Option<()> {
        check_dir(path.parent()?).ok()?;
        let meta = path.symlink_metadata().ok()?;
        #[cfg(target_os = "linux")]
        if meta.uid() != rustix::process::geteuid().as_raw() {
            return None;
        }
        if !meta.is_file()
            || meta.nlink() != 1
            || meta.mode() & 0o077 != 0
            || meta.len() > MAX_BYTES as u64
        {
            return None;
        }
        let file = super::open(path).ok()?;
        let opened = file.metadata().ok()?;
        if (opened.dev(), opened.ino()) != (meta.dev(), meta.ino()) {
            return None;
        }
        // Bound the read separately: the file could grow after stat.
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        file.take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() as u64 != meta.len() {
            return None;
        }
        let (body, checksum) = bytes.split_last_chunk::<32>()?;
        let expected: Hash = Sha256::digest(body).into();
        if expected != *checksum {
            return None;
        }
        let (records, tail) = body.strip_prefix(VERSION)?.as_chunks::<RECORD>();
        if !tail.is_empty() {
            return None;
        }
        for record in records {
            let (id, hash) = record.split_at(size_of::<Hash>());
            let id: Hash = id.try_into().ok()?;
            if self.entries.contains_key(&id) {
                return None;
            }
            self.touch(id, hash.try_into().ok()?);
        }
        Some(())
    }

    // Keep only one age per key, even after arbitrarily many hits. Ages
    // restart on load; only relative order needs to survive across scans.
    fn touch(&mut self, id: Hash, hash: Hash) {
        let age = self.ages.last_key_value().map_or(0, |(&last, _)| last + 1);
        if let Some((_, old)) = self.entries.insert(id, (hash, age)) {
            self.ages.remove(&old);
        }
        self.ages.insert(age, id);
        if self.ages.len() > LIMIT
            && let Some((_, oldest)) = self.ages.pop_first()
        {
            self.entries.remove(&oldest);
        }
    }

    pub(super) fn get(&mut self, stamp: &Stamp) -> Option<Hash> {
        let id = key(stamp)?;
        let (hash, _) = *self.entries.get(&id)?;
        self.touch(id, hash);
        Some(hash)
    }

    pub(super) fn put(&mut self, stamp: &Stamp, hash: Hash) {
        if let Some(id) = key(stamp) {
            self.touch(id, hash);
        }
    }

    pub(super) fn save(&self) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if self.ages.range(self.first_touch..).next().is_none() {
            return Ok(());
        }
        let dir = path
            .parent()
            .ok_or_else(|| io::Error::other("Missing cache directory"))?;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        check_dir(dir)?;
        // Merge only this scan's touches. Concurrent sessions may have saved
        // unrelated directories during a long model scan.
        let lock = fs::File::open(dir)?;
        lock.try_lock().map_err(io::Error::other)?;
        let mut latest = Self::load_from(path);
        for (_, id) in self.ages.range(self.first_touch..) {
            latest.touch(*id, self.entries[id].0);
        }
        let mut bytes =
            Vec::with_capacity(VERSION.len() + RECORD * latest.entries.len());
        bytes.extend_from_slice(VERSION);
        for id in latest.ages.values() {
            bytes.extend_from_slice(id);
            bytes.extend_from_slice(&latest.entries[id].0);
        }
        let mut tmp = NamedTempFile::new_in(dir)?;
        tmp.write_all(&bytes)?;
        tmp.write_all(&Sha256::digest(&bytes))?;
        tmp.as_file().sync_all()?;
        tmp.persist(path)?;
        Ok(())
    }
}

#[cfg(unix)]
fn check_dir(dir: &Path) -> io::Result<()> {
    // Never chmod a caller's existing directory. A read-only-to-others
    // parent is fine: NamedTempFile creates the file itself with mode 0600.
    let meta = dir.symlink_metadata()?;
    if !meta.is_dir() || meta.mode() & 0o022 != 0 {
        return Err(io::Error::other("Unsafe hash cache directory"));
    }
    #[cfg(target_os = "linux")]
    if meta.uid() != rustix::process::geteuid().as_raw() {
        return Err(io::Error::other("Foreign hash cache directory"));
    }
    Ok(())
}

#[cfg(not(unix))]
#[allow(
    clippy::unused_self,
    clippy::unnecessary_wraps,
    dead_code,
    reason = "Match the Unix API without trusting incomplete file identities"
)]
impl Cache {
    pub(super) const fn load() -> Self {
        Self {}
    }
    pub(super) const fn load_from(_: &Path) -> Self {
        Self {}
    }
    pub(super) const fn get(&mut self, _: &Stamp) -> Option<Hash> {
        None
    }
    pub(super) const fn put(&mut self, _: &Stamp, _: Hash) {}
    pub(super) const fn save(&self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{
        os::unix::fs::{PermissionsExt, symlink},
        time::Duration,
    };

    fn stamp(ino: u64) -> Stamp {
        Stamp {
            len: 42,
            directory: false,
            modified: UNIX_EPOCH - Duration::from_nanos(1),
            identity: (3, ino, 123, 456, 1),
        }
    }

    #[test]
    fn isolated_files_retain_unvisited_entries() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let a = tmp.path().join("private/a");
        let b = tmp.path().join("private/b");
        let mut cache = Cache::load_from(&a);
        cache.put(&stamp(1), [1; 32]);
        cache.put(&stamp(2), [2; 32]);
        cache.save()?;
        let mut other = Cache::load_from(&b);
        assert_eq!(other.get(&stamp(1)), None);
        other.put(&stamp(1), [3; 32]);
        other.save()?;
        let mut partial = Cache::load_from(&a);
        assert_eq!(partial.get(&stamp(1)), Some([1; 32]));
        partial.put(&stamp(1), [4; 32]);
        partial.save()?;
        let mut reloaded = Cache::load_from(&a);
        assert_eq!(reloaded.get(&stamp(1)), Some([4; 32]));
        assert_eq!(reloaded.get(&stamp(2)), Some([2; 32]));
        assert_eq!(Cache::load_from(&b).get(&stamp(1)), Some([3; 32]));
        Ok(())
    }

    #[test]
    fn overlapping_sessions_keep_both_sets_of_hashes() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("private/cache");
        let mut a = Cache::load_from(&path);
        let mut b = Cache::load_from(&path);
        a.put(&stamp(1), [1; 32]);
        b.put(&stamp(2), [2; 32]);
        a.save()?;
        b.save()?;
        let mut latest = Cache::load_from(&path);
        assert_eq!(latest.get(&stamp(1)), Some([1; 32]));
        assert_eq!(latest.get(&stamp(2)), Some([2; 32]));
        Ok(())
    }

    #[test]
    fn every_stamp_field_matters() {
        let mut cache = Cache::default();
        cache.put(&stamp(1), [1; 32]);
        for identity in [
            (4, 1, 123, 456, 1),
            (3, 2, 123, 456, 1),
            (3, 1, 124, 456, 1),
            (3, 1, 123, 457, 1),
            (3, 1, 123, 456, 2),
        ] {
            assert_eq!(
                cache.get(&Stamp {
                    identity,
                    ..stamp(1)
                }),
                None
            );
        }
        assert_eq!(
            cache.get(&Stamp {
                len: 43,
                ..stamp(1)
            }),
            None
        );
        for modified in [
            UNIX_EPOCH + Duration::from_nanos(1),
            UNIX_EPOCH - Duration::from_nanos(2),
        ] {
            assert_eq!(
                cache.get(&Stamp {
                    modified,
                    ..stamp(1)
                }),
                None
            );
        }
        for invalid in [
            stamp(0),
            Stamp {
                directory: true,
                ..stamp(1)
            },
            Stamp {
                identity: (3, 1, 123, 456, 2),
                ..stamp(1)
            },
        ] {
            cache.put(&invalid, [2; 32]);
            assert_eq!(cache.get(&invalid), None);
        }
        assert_eq!(cache.entries.len(), 1);
    }

    #[test]
    fn reject_corrupt_incompatible_and_oversized_data() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("private/cache");
        let mut cache = Cache::load_from(&path);
        cache.put(&stamp(1), [1; 32]);
        cache.save()?;
        let mut data = fs::read(&path)?;
        data[VERSION.len()] ^= 1;
        fs::write(&path, &data)?;
        assert!(Cache::load_from(&path).entries.is_empty());
        data[0] ^= 1;
        let (body, checksum) = data.split_last_chunk_mut::<32>().unwrap();
        checksum.copy_from_slice(&Sha256::digest(body));
        fs::write(&path, &data)?;
        assert!(Cache::load_from(&path).entries.is_empty());
        fs::File::options()
            .write(true)
            .open(&path)?
            .set_len(MAX_BYTES as u64 + 1)?;
        assert!(Cache::load_from(&path).entries.is_empty());
        Ok(())
    }

    #[test]
    fn eviction_respects_hits_across_reloads() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("private/cache");
        let mut cache = Cache::load_from(&path);
        for ino in 1..=LIMIT as u64 {
            cache.put(&stamp(ino), [9; 32]);
        }
        assert!(cache.get(&stamp(1)).is_some());
        cache.save()?;
        assert_eq!(path.metadata()?.len(), MAX_BYTES as u64);
        drop(cache);
        let mut cache = Cache::load_from(&path);
        cache.put(&stamp(LIMIT as u64 + 1), [8; 32]);
        assert!(cache.get(&stamp(1)).is_some());
        assert!(cache.get(&stamp(2)).is_none());
        assert_eq!(cache.entries.len(), LIMIT);
        assert_eq!(cache.ages.len(), LIMIT);
        Ok(())
    }

    #[test]
    fn private_permissions_and_no_following_links() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().join("private");
        let path = dir.join("cache");
        let mut cache = Cache::load_from(&path);
        cache.put(&stamp(1), [1; 32]);
        cache.save()?;
        assert_eq!(dir.metadata()?.mode() & 0o777, 0o700);
        assert_eq!(path.metadata()?.mode() & 0o777, 0o600);
        let link = dir.join("link");
        symlink(&path, &link)?;
        assert!(Cache::load_from(&link).entries.is_empty());
        Cache::load_from(&link).save()?;
        assert!(Cache::load_from(&path).get(&stamp(1)).is_some());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
        assert!(Cache::load_from(&path).entries.is_empty());
        Ok(())
    }
}
