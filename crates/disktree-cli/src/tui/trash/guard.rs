//! A verification can only produce a review, never authorize a removal.
use super::{CopyFile, Review, Stamp};
use crate::tui::duplicates::scan::{in_trash, verify::verify};
use anyhow::{Result, ensure};
use disktree_core::removal::{Target, TrashBackend};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

pub(super) struct Verification {
    cancel: Arc<AtomicBool>,
    pub(super) rx: mpsc::Receiver<io::Result<Review>>,
}
impl Drop for Verification {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
impl Verification {
    pub(super) fn start(review: Review) -> io::Result<Self> {
        let cancel = Arc::<AtomicBool>::default();
        let token = cancel.clone();
        let (tx, rx) = mpsc::channel();
        thread::Builder::new().name("dtree-verify".into()).spawn(
            move || {
                let item = CopyFile {
                    path: review.target.path.clone(),
                    stamp: review.stamp.clone(),
                };
                let result = review
                    .survivor
                    .as_ref()
                    .ok_or_else(|| io::Error::other("Missing survivor"))
                    .and_then(|other| verify(&item, other, &token));
                let _ = tx.send(result.map(|()| review));
            },
        )?;
        Ok(Self { cancel, rx })
    }
}

pub(super) const fn backend_ok(backend: TrashBackend) -> bool {
    // The core's legacy rename fallback cannot guarantee no-clobber semantics.
    matches!(
        backend,
        TrashBackend::Gio | TrashBackend::TrashPut | TrashBackend::MacOs
    )
}

impl Review {
    pub(super) fn bind(&mut self, root: &Path) -> Result<()> {
        for path in std::iter::once(&self.target.path)
            .chain(self.survivor.iter().map(|f| &f.path))
        {
            ensure!(path.starts_with(root) && path != root, "Invalid scope");
            for parent in
                path.ancestors().skip(1).take_while(|p| p.starts_with(root))
            {
                self.parents.push((parent.to_owned(), Stamp::at(parent)?));
            }
        }
        Ok(())
    }
    pub(super) fn validate(
        &self,
        target: &Target,
        backend: TrashBackend,
    ) -> Result<()> {
        ensure!(
            backend_ok(backend),
            "No safe Trash tool; install gio or trash-put"
        );
        ensure!(
            target.path == self.target.path
                && target.is_dir == self.stamp.directory
                && !self.parents.is_empty(),
            "Unexpected target"
        );
        let trash = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| {
                std::env::home_dir().map(|home| home.join(".local/share"))
            })
            .map(|data| data.join("Trash"));
        let bin = trash.as_ref().and_then(|path| path.canonicalize().ok());
        let bin_id = bin.as_deref().and_then(|path| Stamp::at(path).ok());
        for (parent, stamp) in &self.parents {
            let live = Stamp::at(parent)?;
            ensure!(
                live.directory && !stamp.distinct(&live),
                "Ancestor replaced"
            );
            ensure!(
                bin_id.as_ref().is_none_or(|id| id.distinct(&live)),
                "Trash alias"
            );
        }
        let path = &target.path;
        ensure!(
            !in_trash(path)
                && !trash
                    .iter()
                    .chain(bin.iter())
                    .any(|bin| bin.starts_with(path) || path.starts_with(bin)),
            "Unsafe Trash location"
        );
        if let Some(other) = &self.survivor {
            ensure!(
                self.stamp.distinct(&other.stamp)
                    && !in_trash(&other.path)
                    && other.unchanged(),
                "Surviving copy changed"
            );
        }
        ensure!(Stamp::at(path)? == self.stamp, "Target changed");
        Ok(())
    }
}
