//! Single-target trash only. No path from marks, no permanent fallback.
use super::{
    App, Frame, InputMode, KeyCode,
    duplicates::scan::{CopyFile, Stamp},
    explorer::{fill, text},
    human_bytes,
};
use anyhow::{Context, Result, ensure};
use disktree_core::removal::{
    self, RemovalEvent, RemovalHandle, RemovalMode, Target,
};
use disktree_scanner::{NodeKind, ScanSession};
use ratatui::text::Span;
use std::{
    path::{Path, PathBuf},
    sync::mpsc::TryRecvError,
};
mod guard;
use guard::Verification;
#[cfg(all(test, unix))]
mod tests;

#[derive(Default)]
pub(super) struct Trash {
    previous: InputMode,
    review: Option<Review>,
    verifying: Option<Verification>,
    running: Option<RemovalHandle>,
    message: String,
    answer: String,
    shown: bool,
}
struct Review {
    target: Target,
    stamp: Stamp,
    survivor: Option<CopyFile>,
    parents: Vec<(PathBuf, Stamp)>,
}
impl Review {
    fn checked(&self, root: &Path) -> Result<removal::Plan> {
        let path = &self.target.path;
        ensure!(
            !super::duplicates::scan::in_trash(path),
            "Items inside Trash cannot be moved again"
        );
        ensure!(
            path != root && path.starts_with(root) && path.is_absolute(),
            "Refusing root or out-of-scope path"
        );
        ensure!(
            path.to_str()
                .is_some_and(|s| !s.contains('\u{fffd}')
                    && !s.chars().any(char::is_control)),
            "Unsafe filename"
        );
        self.validate(&self.target, removal::detect_trash_backend())?;
        let plan = removal::plan(std::slice::from_ref(&self.target), root);
        if let Some(blocked) = plan.blocked.first() {
            anyhow::bail!("{}", blocked.reason);
        }
        ensure!(
            plan.targets.len() == 1
                && plan.targets[0].path == *path
                && plan.root == root,
            "Target did not pass safety checks"
        );
        ensure!(
            Stamp::at(path)? == self.stamp
                && self.stamp.directory == self.target.is_dir,
            "Target changed; please rescan"
        );
        if let Some(other) = &self.survivor {
            ensure!(
                other.path != *path
                    && other.path.starts_with(root)
                    && self.stamp.distinct(&other.stamp)
                    && !super::duplicates::scan::in_trash(&other.path)
                    && other.unchanged(),
                "Another verified copy is no longer available; rescan"
            );
        }
        Ok(plan)
    }
}

impl App {
    fn prepare_trash(&self) -> Result<Review> {
        ensure!(cfg!(unix), "Trash needs Unix file identities on this build");
        ensure!(
            !self.scan_failed
                && !self.revalidating
                && self.updating_paths.is_empty(),
            "Wait for a complete scan or refresh with R"
        );
        ensure!(
            matches!(
                self.freshness,
                Some(
                    super::Freshness::Fresh { .. }
                        | super::Freshness::Live { .. }
                )
            ),
            "Scan incomplete; refresh first"
        );
        let mut review = if self.mode == InputMode::Duplicates {
            let (item, other) = self
                .duplicates
                .pair()
                .context("No other unchanged, verified copy; rescan")?;
            Review {
                target: Target {
                    path: item.path,
                    bytes: item.stamp.len,
                    is_dir: false,
                    hidden: false,
                },
                stamp: item.stamp,
                survivor: Some(other),
                parents: Vec::new(),
            }
        } else {
            let tree = self.arena.as_ref().context("Nothing selected")?;
            let id = *self
                .visible_children()
                .get(self.selected)
                .context("Nothing selected")?;
            let node = tree.node(id);
            ensure!(
                matches!(node.kind(), NodeKind::Directory | NodeKind::File)
                    && !node.read_error()
                    && !node.lossy_name(),
                "Cannot trash links, special or unreadable entries"
            );
            // In map focus an unrepresented selection must not act on an unseen tail entry.
            ensure!(
                !self.map_focus
                    || self.hits.tiles.iter().any(|&(_, i)| i == self.selected),
                "Select a visible tile or use the list"
            );
            if node.is_dir() {
                ensure!(
                    self.stats.errors == 0 && self.options.max_depth.is_none(),
                    "Incomplete coverage; refusing folder move"
                );
                let mut dirs = vec![id];
                while let Some(dir) = dirs.pop() {
                    for (child, entry, _) in tree.child_entries(dir) {
                        ensure!(
                            !entry.read_error(),
                            "Folder contains unreadable entries"
                        );
                        if entry.is_dir() {
                            dirs.push(child);
                        }
                    }
                }
            }
            let path = tree.path_of(id);
            ensure!(
                path.parent() == Some(self.current_path.as_path()),
                "Selection changed; refresh first"
            );
            let stamp = Stamp::at(&path)?;
            ensure!(
                node.is_dir() || node.apparent_bytes == stamp.len,
                "Size changed; refresh first"
            );
            Review {
                target: Target {
                    path,
                    bytes: node.apparent_bytes,
                    is_dir: node.is_dir(),
                    hidden: node.hidden(),
                },
                stamp,
                survivor: None,
                parents: Vec::new(),
            }
        };
        review.bind(&self.root_path)?;
        review.checked(&self.root_path)?;
        Ok(review)
    }
    pub(super) fn ask_trash(&mut self) {
        let mut trash = Trash {
            previous: self.mode,
            ..Trash::default()
        };
        match self.prepare_trash() {
            Ok(item) if item.survivor.is_some() => {
                match Verification::start(item) {
                    Ok(job) => {
                        trash.verifying = Some(job);
                        trash.message =
                            "Comparing both files byte for byte…".into();
                    }
                    Err(err) => {
                        trash.message =
                            format!("Verification unavailable: {err}");
                    }
                }
            }
            Ok(item) => trash.review = Some(item),
            Err(err) => trash.message = format!("Blocked: {err}"),
        }
        self.trash = trash;
        self.mode = InputMode::Trash;
    }
    pub(super) fn trash_key(&mut self, code: KeyCode) {
        if self.trash.running.is_some() {
            return;
        }
        if self.trash.verifying.is_some()
            && !matches!(code, KeyCode::Esc | KeyCode::Char('n' | 'N' | 'q'))
        {
            return;
        }
        if matches!(code, KeyCode::Esc | KeyCode::Char('n' | 'N' | 'q'))
            || self.trash.review.is_none()
        {
            self.mode = self.trash.previous;
            self.trash = Trash::default();
            return;
        }
        if !self.trash.shown {
            return;
        }
        match code {
            KeyCode::Backspace => {
                self.trash.answer.pop();
            }
            KeyCode::Char(c) => {
                if c.is_ascii_alphabetic() && self.trash.answer.len() < 5 {
                    self.trash.answer.push(c);
                } else {
                    self.trash.answer.clear();
                }
            }
            KeyCode::Enter if self.trash.answer == "TRASH" => {
                let Some(review) = self.trash.review.take() else {
                    return;
                };
                self.trash.answer.clear();
                if self.scan_failed
                    || self.revalidating
                    || !self.updating_paths.is_empty()
                {
                    self.trash.message =
                        "Cancelled: scan changed; review again".into();
                    return;
                }
                match review.checked(&self.root_path) {
                    Ok(plan) => {
                        self.trash.running = Some(removal::spawn_guarded(
                            plan,
                            RemovalMode::Trash,
                            move |target, backend| {
                                review
                                    .validate(target, backend)
                                    .map_err(std::io::Error::other)
                            },
                        ));
                        self.trash.message = "Moving to Trash…".into();
                    }
                    Err(err) => {
                        self.trash.message = format!("Cancelled: {err}");
                    }
                }
            }
            KeyCode::Enter => {
                self.mode = self.trash.previous;
                self.trash = Trash::default();
            }
            _ => {}
        }
    }
    pub(super) const fn trash_running(&self) -> bool {
        self.trash.running.is_some()
    }
    pub(super) fn cancel_pending_review(&mut self) {
        if self.trash.verifying.is_some() || self.trash.review.is_some() {
            self.trash.verifying = None;
            self.trash.review = None;
            self.trash.answer.clear();
            self.trash.message = "Scan changed; review again".into();
        }
    }
    fn poll_verification(&mut self) -> bool {
        let Some(job) = &self.trash.verifying else {
            return false;
        };
        match job.rx.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                self.trash.message = "Verification interrupted".into();
            }
            Ok(Err(err)) => {
                self.trash.message = format!("Verification failed: {err}");
            }
            Ok(Ok(item)) => match item.checked(&self.root_path) {
                Ok(_) => {
                    self.trash.review = Some(item);
                    self.trash.answer.clear();
                    self.trash.shown = false;
                }
                Err(err) => self.trash.message = format!("Blocked: {err}"),
            },
        }
        self.trash.verifying = None;
        true
    }
    pub(super) fn poll_trash(&mut self, session: &ScanSession) -> bool {
        if self.poll_verification() {
            return true;
        }
        let Some(handle) = &self.trash.running else {
            return false;
        };
        loop {
            let (path, outcome) = match handle.try_poll() {
                Ok(RemovalEvent::Start { .. }) => continue,
                Ok(RemovalEvent::Item { path, outcome, .. }) => (path, outcome),
                Err(TryRecvError::Empty) => return false,
                _ => {
                    self.trash.running = None;
                    self.trash.message =
                        "Unknown outcome · refresh with R before retrying"
                            .into();
                    self.scan_failed = true;
                    return true;
                }
            };
            self.trash.running = None;
            match outcome {
                Ok(()) => {
                    self.marks.retain(|marked| !marked.starts_with(&path));
                    self.duplicates.removed(&path);
                    self.insights.invalidate();
                    self.advisor.invalidate();
                    self.space =
                        disktree_scanner::space_info(&self.root_path).ok();
                    let cache_error = session
                        .invalidate(std::slice::from_ref(&path))
                        .is_err();
                    self.trash.message = match session
                        .prioritize(&self.root_path)
                    {
                        Ok(()) => {
                            self.updating_paths.insert(self.root_path.clone());
                            if cache_error {
                                "Moved · cache invalidation failed; rerun --fresh".into()
                            } else {
                                "Moved to Trash · refreshing scan".into()
                            }
                        }
                        Err(err) => {
                            self.scan_failed = true;
                            format!("Moved to Trash · refresh failed: {err}")
                        }
                    };
                }
                Err(err) => self.trash.message = format!("Trash failed: {err}"),
            }
            return true;
        }
    }
    pub(super) fn draw_trash(&mut self, frame: &mut Frame<'_>) {
        let area = frame.area();
        let buf = frame.buffer_mut();
        let p = self.palette;
        fill(buf, area, p.bg);
        self.trash.shown = false;
        let (width, height) = (area.width, area.height);
        if width < 48 || height < 15 {
            self.trash.answer.clear();
            if !area.is_empty() {
                text(
                    buf,
                    0,
                    0,
                    width,
                    "Resize for Trash review · Esc cancel",
                    p.mint,
                );
            }
            return;
        }
        let room = width - 4;
        let warn = p.colors[4].0;
        text(buf, 2, 1, room, "◆ MOVE TO TRASH", warn);
        let Some(review) = &self.trash.review else {
            text(buf, 2, 4, room, &self.trash.message, p.fg);
            if self.trash.verifying.is_some() {
                text(
                    buf,
                    2,
                    7,
                    room,
                    "Esc cancels · confirmation still required",
                    p.dim,
                );
            } else if self.trash.running.is_none() {
                text(buf, 2, 7, room, "Enter or Esc to return", p.dim);
            }
            return;
        };
        let label = if review.target.is_dir {
            "FOLDER + ALL CONTENTS, including hidden files"
        } else {
            "ONE FILE"
        };
        text(buf, 2, 3, room, label, warn);
        let mut lines = wrap_path(&review.target.path, room);
        if let Some(other) = &review.survivor {
            lines.push(String::new());
            lines.push("Verified byte-for-byte against:".into());
            lines.extend(wrap_path(&other.path, room));
        }
        if lines.len() > usize::from(height - 11) {
            self.trash.answer.clear();
            text(
                buf,
                2,
                5,
                room,
                "Path too long · enlarge terminal or Esc",
                warn,
            );
            return;
        }
        for (i, line) in lines.iter().enumerate() {
            text(buf, 2, 5 + i as u16, room, line, p.fg);
        }
        let size = human_bytes(review.target.bytes);
        let info = if review.target.is_dir {
            format!("{size} logical · whole folder moves")
        } else {
            format!("{size} logical · Trash retains space")
        };
        text(buf, 2, height - 5, room, &info, p.dim);
        text(
            buf,
            2,
            height - 3,
            room,
            "Type TRASH then Enter · Esc cancels",
            warn,
        );
        text(
            buf,
            2,
            height - 2,
            room,
            &format!("> {}_", self.trash.answer),
            p.mint,
        );
        self.trash.shown = true;
    }
}

fn wrap_path(path: &Path, width: u16) -> Vec<String> {
    // Quote and escape controls and bidi markers. Never ellipsize a deletion target.
    let label = format!("\"{}\"", path.to_string_lossy().escape_debug());
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut used = 0;
    for glyph in
        Span::raw(label.as_str()).styled_graphemes(super::Style::default())
    {
        let cells = Span::raw(glyph.symbol).width();
        if used + cells > usize::from(width) {
            lines.push(std::mem::take(&mut line));
            used = 0;
        }
        line.push_str(glyph.symbol);
        used += cells;
    }
    lines.push(line);
    lines
}
