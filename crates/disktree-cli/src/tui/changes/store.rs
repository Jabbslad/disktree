//! Opt-in per-folder records. No file contents or individual leaf names.
use super::super::App;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

const LIMIT: usize = 32;
const MAX_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Scope {
    root: PathBuf,
    folder: PathBuf,
    hidden: bool,
    apparent: bool,
    dedup: bool,
    follow: bool,
    one_fs: bool,
    depth: Option<usize>,
}
impl Scope {
    pub(super) fn from_app(app: &App) -> Self {
        let opt = &app.options;
        Self {
            root: app.root_path.clone(),
            folder: app.current_path.clone(),
            hidden: opt.include_hidden,
            apparent: opt.apparent_size,
            dedup: opt.dedup_hardlinks,
            follow: opt.follow_links,
            one_fs: opt.one_filesystem,
            depth: opt.max_depth,
        }
    }
    pub(super) fn path(&self) -> Result<PathBuf> {
        let base = env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| env::home_dir().map(|p| p.join(".local/state")))
            .context("Cannot locate state directory")?;
        // The hash is just a portable filename. Verify the full scope on read.
        let hash = serde_json::to_vec(self)?
            .into_iter()
            .fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
            });
        Ok(base
            .join("disktree-cli/history-v1")
            .join(format!("{hash:016x}.json")))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub(super) struct Snapshot {
    pub(super) saved: u64,
    pub(super) scanned: u64,
    // Empty key represents all immediate non-directory entries together.
    pub(super) sizes: BTreeMap<String, u64>,
}
impl Snapshot {
    pub(super) fn total(&self) -> u64 {
        self.sizes.values().copied().fold(0, u64::saturating_add)
    }
}

#[derive(Serialize, Deserialize)]
struct Records {
    scope: Scope,
    snapshots: Vec<Snapshot>,
}

pub(super) fn load(path: &Path, scope: &Scope) -> Result<Vec<Snapshot>> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut data = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= MAX_BYTES, "History exceeds size limit");
    let records: Records =
        serde_json::from_slice(&data).context("Invalid history data")?;
    ensure!(records.scope == *scope, "History scope mismatch");
    ensure!(records.snapshots.len() <= LIMIT, "Too many snapshots");
    Ok(records.snapshots)
}

pub(super) fn save(
    path: &Path,
    scope: &Scope,
    snapshot: Snapshot,
) -> Result<Vec<Snapshot>> {
    let dir = path.parent().context("No history directory")?;
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(dir)?;
    // Reload under the lock so concurrent terminals cannot erase each other's saves.
    let lock = File::options()
        .create(true)
        .append(true)
        .open(dir.join(".lock"))?;
    lock.try_lock().context("History busy; retry save")?;
    let mut snapshots = load(path, scope)?;
    snapshots.insert(0, snapshot);
    snapshots.truncate(LIMIT);
    let mut records = Records {
        scope: scope.clone(),
        snapshots,
    };
    let mut tmp = NamedTempFile::new_in(dir)?;
    loop {
        let data = serde_json::to_vec(&records)?;
        if data.len() as u64 <= MAX_BYTES {
            tmp.write_all(&data)?;
            break;
        }
        ensure!(records.snapshots.len() > 1, "Snapshot exceeds 16 MiB");
        records.snapshots.pop();
    }
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(records.snapshots)
}
