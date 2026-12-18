//! A duplicate scan is explicit, cancellable and scoped to the current folder.
mod meter;
pub(super) mod scan;
use super::{
    App, Frame, InputMode, KeyCode, PathBuf, Rect,
    explorer::{fill, text},
    human_bytes,
};
use scan::{CopyFile, Job, Results};
use std::{
    path::Path,
    sync::{Arc, atomic::Ordering, mpsc::TryRecvError},
};

#[derive(Default)]
pub(super) struct Duplicates {
    job: Option<Job>,
    report: Results,
    group: usize,
    pub(super) row: usize,
    pub(super) note: String,
    previous: InputMode,
    finished: bool,
}
impl Duplicates {
    pub(super) fn invalidate(&mut self) {
        if self.job.is_some()
            || !self.report.groups.is_empty()
            || !self.note.is_empty()
        {
            self.job = None;
            self.finished = false;
            self.report = Results::default();
            self.group = 0;
            self.row = 0;
            self.note = "Snapshot changed · press r to scan again".into();
        }
    }
    pub(super) const fn busy(&self) -> bool {
        self.job.is_some()
    }
    pub(super) fn poll(&mut self) -> bool {
        let Some(job) = &self.job else {
            return false;
        };
        match job.rx.try_recv() {
            Ok(report) => {
                self.report = report;
                self.finished = true;
                self.note = format!(
                    "{} read · {} hash hits · {} skipped · {}",
                    human_bytes(job.progress.bytes.load(Ordering::Relaxed)),
                    job.progress.hits.load(Ordering::Relaxed),
                    job.progress.skipped.load(Ordering::Relaxed),
                    if job.progress.cache_error.load(Ordering::Relaxed) {
                        "cache not saved"
                    } else {
                        "SHA-256"
                    }
                );
            }
            Err(TryRecvError::Disconnected) => {
                self.note = "Scan interrupted · r to retry".into();
            }
            Err(TryRecvError::Empty) => return true,
        }
        self.job = None;
        true
    }
    pub(super) fn pair(&self) -> Option<(CopyFile, CopyFile)> {
        let group = self.report.groups.get(self.group)?;
        let target = group.get(self.row)?;
        let survivor = group
            .iter()
            .find(|f| f.path != target.path && f.unchanged())?;
        Some((target.clone(), survivor.clone()))
    }
    pub(super) fn removed(&mut self, path: &Path) {
        if let Some(group) = self.report.groups.get_mut(self.group) {
            group.retain(|entry| entry.path != path);
            if group.len() < 2 {
                self.report.groups.remove(self.group);
            }
        }
        self.group = self.group.min(self.report.groups.len().saturating_sub(1));
        self.row = 0;
    }
}
impl App {
    pub(super) fn start_duplicates(&mut self) {
        let previous = if self.mode == InputMode::Duplicates {
            self.duplicates.previous
        } else {
            self.mode
        };
        self.mode = InputMode::Duplicates;
        self.duplicates = Duplicates {
            previous,
            ..Duplicates::default()
        };
        if !cfg!(unix) {
            self.duplicates.note =
                "Duplicate scanning requires Unix file identities".into();
            return;
        }
        if self.revalidating
            || !matches!(
                self.freshness,
                Some(
                    super::Freshness::Fresh { .. }
                        | super::Freshness::Live { .. }
                )
            )
            || !self.updating_paths.is_empty()
            || self.scan_failed
            || self.arena.is_none()
        {
            self.duplicates.note =
                "Wait for a complete scan, then press r to retry".into();
            return;
        }
        if let (Some(tree), Some(root)) = (&self.arena, self.current_node_id())
        {
            if scan::in_trash(&self.current_path) {
                self.duplicates.note = "Choose a folder outside Trash".into();
                return;
            }
            if tree.path_of(root) != self.current_path {
                self.duplicates.note = "Folder unavailable".into();
                return;
            }
            match Job::start(
                Arc::clone(tree),
                root,
                self.options.include_hidden,
            ) {
                Ok(job) => self.duplicates.job = Some(job),
                Err(err) => self.duplicates.note = err.to_string(),
            }
        }
    }
    pub(super) fn duplicate_key(&mut self, code: KeyCode) -> Option<PathBuf> {
        let panel = &mut self.duplicates;
        let groups = &panel.report.groups;
        match code {
            KeyCode::Esc | KeyCode::Char('u' | 'q') => {
                self.mode = panel.previous;
                if self.mode == InputMode::Advisor && panel.finished {
                    self.advisor.duplicates = Some((
                        panel.report.groups.len(),
                        panel.report.excess(),
                    ));
                }
                self.duplicates = Duplicates::default();
            }
            _ if panel.busy() => {}
            KeyCode::Char('r') => self.start_duplicates(),
            _ if groups.is_empty() => {}
            KeyCode::Right | KeyCode::Tab | KeyCode::Char('l') => {
                panel.group = (panel.group + 1) % groups.len();
                panel.row = 0;
            }
            KeyCode::Left | KeyCode::BackTab | KeyCode::Char('h') => {
                panel.group = (panel.group + groups.len() - 1) % groups.len();
                panel.row = 0;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                panel.row = (panel.row + 1).min(groups[panel.group].len() - 1);
            }
            KeyCode::Up | KeyCode::Char('k') => {
                panel.row = panel.row.saturating_sub(1);
            }
            KeyCode::Enter => {
                let file = &groups[panel.group][panel.row];
                if !file.unchanged() {
                    panel.note = "File changed · r to rescan".into();
                    return None;
                }
                let path = file.path.clone();
                let parent = path.parent()?;
                let refresh = self.visit(parent.to_path_buf());
                if self.current_path == parent {
                    self.filter_text.clear();
                    self.restore_selection(path.file_name()?.to_str());
                    self.duplicates = Duplicates::default();
                    self.advisor = super::advisor::Advisor::default();
                    self.mode = InputMode::Normal;
                    self.split = true;
                    self.fullscreen = false;
                    self.map_focus = false;
                }
                return refresh;
            }
            _ => {}
        }
        None
    }
    pub(super) fn draw_duplicates(&self, frame: &mut Frame<'_>) {
        let area = frame.area();
        let buf = frame.buffer_mut();
        let p = self.palette;
        let (width, height) = (area.width, area.height);
        fill(buf, area, p.bg);
        if width < 46 || height < 15 {
            if !area.is_empty() {
                text(buf, 0, 0, width, "Resize to 46×15 · Esc back", p.mint);
            }
            return;
        }
        let room = width - 4;
        text(buf, 2, 0, 15, "◆ DUPLICATES", p.mint);
        text(
            buf,
            18,
            0,
            width - 20,
            &self.current_path.display().to_string(),
            p.fg,
        );
        let panel = &self.duplicates;
        if let Some(job) = &panel.job {
            let progress = &job.progress;
            text(
                buf,
                2,
                3,
                room,
                "Checking sizes → samples → SHA-256",
                p.mint,
            );
            text(
                buf,
                2,
                5,
                room,
                &format!(
                    "{} files · {} skipped",
                    progress.files.load(Ordering::Relaxed),
                    progress.skipped.load(Ordering::Relaxed)
                ),
                p.fg,
            );
            let total = progress.total.load(Ordering::Relaxed);
            let done = progress.done.load(Ordering::Relaxed).min(total);
            let (plan, io) = meter::lines(
                job.started.elapsed(),
                progress.bytes.load(Ordering::Relaxed),
                total,
                done,
                progress.hits.load(Ordering::Relaxed),
            );
            fill(buf, Rect::new(2, 7, room, 1), p.line);
            if total > 0 {
                let filled = (u128::from(room) * u128::from(done)
                    / u128::from(total)) as u16;
                if filled > 0 {
                    fill(buf, Rect::new(2, 7, filled, 1), p.mint);
                }
            }
            text(buf, 2, 9, room, &plan, p.fg);
            text(buf, 2, 10, room, &io, p.dim);
            text(
                buf,
                2,
                12,
                room,
                "Esc cancel · no source files changed",
                p.dim,
            );
            return;
        }
        text(buf, 2, height - 3, room, &panel.note, p.dim);
        if self.stats.errors > 0 {
            text(
                buf,
                2,
                3,
                room,
                "Incomplete scan: read errors · results may omit files",
                p.colors[2].0,
            );
        }
        text(
            buf,
            2,
            height - 1,
            room,
            if width >= 84 {
                "←→ group   ↑↓ copy   Enter reveal   Del trash   r rescan   Esc back"
            } else {
                "←→ group  ↑↓ copy  Del trash  r scan  Esc"
            },
            p.mint,
        );
        let groups = &panel.report.groups;
        let Some(group) = groups.get(panel.group) else {
            text(buf, 2, 3, room, "No verified duplicate groups", p.fg);
            return;
        };
        let size = group[0].stamp.len;
        self.ui.arrows(2, 4, 16);
        text(
            buf,
            2,
            2,
            room,
            &format!(
                "{} group{}  ·  {} extra content (not free space)",
                groups.len(),
                if groups.len() == 1 { "" } else { "s" },
                human_bytes(panel.report.excess())
            ),
            p.fg,
        );
        text(
            buf,
            2,
            4,
            room,
            &format!(
                "‹ Group {}/{} ›  ·  {} copies × {}",
                panel.group + 1,
                groups.len(),
                group.len(),
                human_bytes(size)
            ),
            p.mint,
        );
        let count = usize::from(height - 11);
        let start = panel
            .row
            .saturating_sub(count / 2)
            .min(group.len().saturating_sub(count));
        for (i, item) in group.iter().enumerate().skip(start).take(count) {
            let y = 6 + (i - start) as u16;
            self.mouse_row(buf, Rect::new(2, y, room, 1), i);
            let selected = i == panel.row;
            if selected {
                fill(buf, Rect::new(2, y, room, 1), p.colors[0].1);
                text(buf, 2, y, 1, "›", p.mint);
            }
            let relative = item
                .path
                .strip_prefix(&self.current_path)
                .unwrap_or(&item.path);
            text(
                buf,
                4,
                y,
                room - 2,
                &relative.display().to_string(),
                if selected { p.mint } else { p.fg },
            );
        }
        text(
            buf,
            2,
            height - 4,
            room,
            "No original assumed · one confirmation per item",
            p.dim,
        );
    }
}
