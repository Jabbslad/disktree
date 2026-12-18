//! Read-only ranked suggestions. All analysis uses the current arena; only
//! the explicit duplicate action opens files. A folder always owns its subtree.
mod rules;
#[cfg(test)]
mod tests;
mod view;
use super::{App, InputMode, KeyCode};
use disktree_scanner::{
    Freshness, Metric, NodeId, NodeKind, TreeArena, unix_now,
};
use rules::Context;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, TryRecvError},
    },
    thread,
};

const LIMIT: usize = 64;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    All,
    Build,
    Packages,
    Caches,
    Dependencies,
    Renders,
    Temporary,
    Downloads,
    Old,
    Models,
    Trash,
}
const KINDS: [Kind; 11] = [
    Kind::All,
    Kind::Build,
    Kind::Packages,
    Kind::Caches,
    Kind::Dependencies,
    Kind::Renders,
    Kind::Temporary,
    Kind::Downloads,
    Kind::Old,
    Kind::Models,
    Kind::Trash,
];
impl Kind {
    const fn label(self) -> &'static str {
        match self {
            Self::All => "All candidates",
            Self::Build => "Build output",
            Self::Packages => "Package caches",
            Self::Caches => "App caches",
            Self::Dependencies => "Dependencies",
            Self::Renders => "Render temp",
            Self::Temporary => "Temp / partial",
            Self::Downloads => "Old downloads",
            Self::Old => "Large & old",
            Self::Models => "Model stores",
            Self::Trash => "In Trash",
        }
    }
    const fn guidance(self) -> (&'static str, &'static str) {
        match self {
            Self::All => ("", ""),
            Self::Build => (
                "Recognised build output or compiler cache.",
                "Check the project first; prefer its clean command.",
            ),
            Self::Packages => (
                "Package manager cache or shared package store.",
                "Use the package manager to prune unused data.",
            ),
            Self::Caches => (
                "Application data in a cache location.",
                "Check for offline data. Prefer the app's cache controls.",
            ),
            Self::Dependencies => (
                "Installed environment or dependencies with a manifest.",
                "Check that dependencies and local changes can be restored.",
            ),
            Self::Renders => (
                "ComfyUI temporary render last modified at least 7 days ago.",
                "Check the queue and save any previews you want to keep.",
            ),
            Self::Temporary => (
                "Temporary location or partial download, unchanged ≥7 days.",
                "Check for active jobs and resumable downloads.",
            ),
            Self::Downloads => (
                "In Downloads and last modified at least 30 days ago.",
                "Check for unique files. Modification time is not last use.",
            ),
            Self::Old => (
                "At least 1 GiB logical and unchanged for 180 days.",
                "Size and age do not imply disuse. Check for other copies.",
            ),
            Self::Models => (
                "Shared AI model store; weights can serve multiple projects.",
                "Inspect references with the model manager. Do not remove blobs directly.",
            ),
            Self::Trash => (
                "Already in a Trash location; it may still occupy space.",
                "Review or restore individual items in your desktop Trash.",
            ),
        }
    }
}
#[derive(Clone, Copy)]
struct Item {
    id: NodeId,
    kind: Kind,
    bytes: u64,
    age: Option<u64>,
}
#[derive(Default)]
struct Bucket {
    count: u64,
    total: u64,
    items: Vec<Item>,
}
impl Bucket {
    fn add(&mut self, item: Item) {
        self.count += 1;
        self.total = self.total.saturating_add(item.bytes);
        let pos = self
            .items
            .partition_point(|entry| entry.bytes >= item.bytes);
        if pos < LIMIT {
            self.items.insert(pos, item);
            self.items.truncate(LIMIT);
        }
    }
}
#[derive(Default)]
struct Report {
    buckets: [Bucket; KINDS.len()],
    skipped: u64,
}
impl Report {
    fn visible(&self) -> impl Iterator<Item = Kind> + '_ {
        KINDS
            .into_iter()
            .filter(|&k| k == Kind::All || self.buckets[k as usize].count > 0)
    }
}
#[derive(Default)]
struct Progress {
    cancel: AtomicBool,
    examined: AtomicU64,
}
struct Job {
    progress: Arc<Progress>,
    rx: mpsc::Receiver<Report>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.progress.cancel.store(true, Ordering::Relaxed);
    }
}

fn analyse(
    tree: &TreeArena,
    root: NodeId,
    metric: Metric,
    hidden: bool,
    now: u64,
    progress: &Progress,
) -> Option<Report> {
    let mut report = Report::default();
    let path = tree.path_of(root);
    let context = path
        .strip_prefix(tree.root_path())
        .ok()?
        .iter()
        .filter_map(|s| s.to_str())
        .fold(
            Context::default().below(tree.name(tree.root())),
            Context::below,
        );
    let mut work = vec![(root, context)];
    while let Some((parent, ctx)) = work.pop() {
        for (id, node, name) in tree.child_entries(parent) {
            if progress.cancel.load(Ordering::Relaxed) {
                return None;
            }
            if !hidden && node.hidden() {
                continue;
            }
            progress.examined.fetch_add(1, Ordering::Relaxed);
            if node.read_error()
                || node.lossy_name()
                || name.contains('\u{fffd}')
                || name.chars().any(char::is_control)
            {
                report.skipped += 1;
                continue;
            }
            let bytes = node.value(metric);
            if bytes == 0 {
                continue;
            }
            let age = u64::try_from(node.modified)
                .ok()
                .filter(|&t| t != 0)
                .and_then(|t| now.checked_sub(t));
            let kind = match node.kind() {
                NodeKind::Directory => {
                    if let Some(kind) = ctx.folder(tree, parent, id, name) {
                        kind
                    } else {
                        work.push((id, ctx.below(name)));
                        continue;
                    }
                }
                NodeKind::File => {
                    let Some(kind) = ctx.file(name, node.apparent_bytes, age)
                    else {
                        continue;
                    };
                    kind
                }
                _ => continue,
            };
            let item = Item {
                id,
                kind,
                bytes,
                age,
            };
            report.buckets[0].add(item);
            report.buckets[kind as usize].add(item);
        }
    }
    Some(report)
}

#[derive(Default)]
pub(super) struct Advisor {
    previous: InputMode,
    job: Option<Job>,
    report: Option<Report>,
    pub(super) group: usize,
    pub(super) row: usize,
    note: String,
    pub(super) duplicates: Option<(usize, u64)>,
}
impl Advisor {
    pub(super) fn invalidate(&mut self) {
        *self = Self {
            previous: self.previous,
            note: "Scan changed · press r to update suggestions".into(),
            ..Self::default()
        };
    }
    pub(super) fn poll(&mut self) -> bool {
        let Some(job) = &self.job else {
            return false;
        };
        match job.rx.try_recv() {
            Ok(report) => self.report = Some(report),
            Err(TryRecvError::Empty) => return true,
            Err(TryRecvError::Disconnected) => {
                self.note = "Analysis stopped · r to retry".into();
            }
        }
        self.job = None;
        true
    }
    fn bucket(&self) -> Option<&Bucket> {
        let report = self.report.as_ref()?;
        let kind = report.visible().nth(self.group)?;
        Some(&report.buckets[kind as usize])
    }
}
impl App {
    pub(super) fn start_advisor(&mut self) {
        let previous = if self.mode == InputMode::Advisor {
            self.advisor.previous
        } else {
            self.mode
        };
        self.mode = InputMode::Advisor;
        self.advisor = Advisor {
            previous,
            ..Advisor::default()
        };
        let (Some(tree), Some(root)) = (&self.arena, self.current_node_id())
        else {
            self.advisor.note = "Waiting for scan · r to retry".into();
            return;
        };
        if self.revalidating
            || self.scan_failed
            || !self.updating_paths.is_empty()
            || !matches!(
                self.freshness,
                Some(Freshness::Fresh { .. } | Freshness::Live { .. })
            )
            || tree.path_of(root) != self.current_path
        {
            self.advisor.note =
                "Needs a complete scan · refresh in Explorer, then retry"
                    .into();
            return;
        }
        if super::duplicates::scan::in_trash(&self.current_path) {
            self.advisor.note =
                "Already in Trash · use the desktop Trash to review".into();
            return;
        }
        let tree = Arc::clone(tree);
        let hidden = self.options.include_hidden;
        let metric = self.active_metric();
        let (tx, rx) = mpsc::channel();
        let progress = Arc::<Progress>::default();
        let state = Arc::clone(&progress);
        match thread::Builder::new().name("dtree-advisor".into()).spawn(
            move || {
                if let Some(report) =
                    analyse(&tree, root, metric, hidden, unix_now(), &state)
                {
                    let _ = tx.send(report);
                }
            },
        ) {
            Ok(_) => self.advisor.job = Some(Job { progress, rx }),
            Err(e) => self.advisor.note = e.to_string(),
        }
    }
    pub(super) fn advisor_key(&mut self, code: KeyCode) -> Option<PathBuf> {
        let panel = &mut self.advisor;
        let groups = panel.report.as_ref().map_or(1, |r| r.visible().count());
        let last = panel
            .bucket()
            .map_or(0, |b| b.items.len().saturating_sub(1));
        match code {
            KeyCode::Esc | KeyCode::Char('c' | 'q') => {
                self.mode = panel.previous;
                self.advisor = Advisor::default();
            }
            KeyCode::Char('r') => self.start_advisor(),
            KeyCode::Char('u') => {
                panel.duplicates = None;
                self.start_duplicates();
            }
            KeyCode::Right | KeyCode::Tab | KeyCode::Char('l') => {
                panel.group = (panel.group + 1) % groups;
                panel.row = 0;
            }
            KeyCode::Left | KeyCode::BackTab | KeyCode::Char('h') => {
                panel.group = (panel.group + groups - 1) % groups;
                panel.row = 0;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                panel.row = (panel.row + 1).min(last);
            }
            KeyCode::Up | KeyCode::Char('k') => {
                panel.row = panel.row.saturating_sub(1);
            }
            KeyCode::Home => panel.row = 0,
            KeyCode::End => panel.row = last,
            KeyCode::Enter => {
                let item = *panel.bucket()?.items.get(panel.row)?;
                let tree = self.arena.as_ref()?;
                let parent = tree.path_of(tree.node(item.id).parent?);
                let refresh = self.visit(parent.clone());
                if self.current_path == parent {
                    self.filter_text.clear();
                    if let Some(index) = self
                        .visible_children()
                        .iter()
                        .position(|&id| id == item.id)
                    {
                        self.selected = index;
                        self.split = true;
                        self.fullscreen = false;
                        self.map_focus = false;
                        self.mode = InputMode::Normal;
                        self.advisor = Advisor::default();
                    }
                }
                return refresh;
            }
            _ => {}
        }
        None
    }
}
