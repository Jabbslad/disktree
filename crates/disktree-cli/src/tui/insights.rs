//! On-demand analysis of the current scanner snapshot. Never opens file contents.
#[cfg(test)]
mod tests;
mod view;
use super::{App, InputMode, KeyCode, PathBuf};
use disktree_core::classify::{Category, category_of_name};
use disktree_scanner::{Metric, NodeId, NodeKind, TreeArena, unix_now};
use std::time::{Duration, Instant};

const DAY: u64 = 86400;
const LIMIT: usize = 32;
const TYPES: [&str; 10] = [
    "AI models",
    "Images",
    "Video",
    "Audio",
    "Archives",
    "Documents",
    "Code & tools",
    "Caches",
    "Other media",
    "Other",
];
const TABS: [&str; 4] =
    ["Largest files", "Recent ≤7d", "Old ≥180d", "Cache folders"];

// A named model takes precedence over its location (e.g. HF cache).
// Cache locations are also reported separately, never added to file totals.
#[derive(Clone, Copy, Default)]
struct Context {
    kind: Option<Category>,
    cache: bool,
    ollama: bool,
    model_blobs: bool,
}
impl Context {
    fn below(self, name: &str) -> Self {
        let kind = category_of_name(name).or(self.kind);
        let ollama = self.ollama
            || name.eq_ignore_ascii_case(".ollama")
            || name.eq_ignore_ascii_case("ollama");
        let cache = self.cache
            || kind == Some(Category::Cache)
            || matches!(
                name,
                ".pytest_cache" | ".mypy_cache" | ".ruff_cache" | ".uv-cache"
            );
        Self {
            kind,
            cache,
            ollama,
            model_blobs: self.model_blobs || (ollama && name == "blobs"),
        }
    }
    fn group(self, name: &str) -> usize {
        let mut bytes = [0u8; 16];
        let ext = name.rsplit_once('.').map_or("", |(_, suffix)| suffix);
        let ext = if let Some(slice) = bytes.get_mut(..ext.len()) {
            slice.copy_from_slice(ext.as_bytes());
            slice.make_ascii_lowercase();
            std::str::from_utf8(slice).unwrap_or_default()
        } else {
            ""
        };
        match ext {
            "safetensors" | "gguf" | "ggml" | "ckpt" | "onnx" | "pth"
            | "pt" | "tflite" | "mlmodel" => 0,
            _ if self.model_blobs && name.starts_with("sha256-") => 0,
            _ if self.cache => 7,
            "png" | "jpeg" | "jpg" | "gif" | "webp" | "heic" | "bmp"
            | "tiff" | "avif" | "svg" | "exr" | "raw" => 1,
            "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "mpg" | "mpeg" => {
                2
            }
            "mp3" | "flac" | "wav" | "ogg" | "aac" | "m4a" | "opus" => 3,
            "gz" | "xz" | "zst" | "zip" | "7z" | "rar" | "tar" | "bz2"
            | "tgz" | "iso" => 4,
            "pdf" | "txt" | "md" | "doc" | "docx" | "odt" | "xls" | "xlsx"
            | "epub" | "csv" | "pptx" => 5,
            "rs" | "go" | "py" | "js" | "ts" | "cpp" | "c" | "h" | "java"
            | "html" | "css" | "so" | "rlib" | "o" | "pack" | "a" => 6,
            _ => match self.kind {
                Some(
                    Category::Code
                    | Category::Git
                    | Category::Toolchain
                    | Category::AgentScratch,
                ) => 6,
                Some(Category::Media) => 8,
                _ => 9,
            },
        }
    }
}

#[derive(Clone, Copy)]
struct Finding {
    id: NodeId,
    bytes: u64,
    age: Option<u64>,
}

// Sorted by size within each time window; a full report retains at most 128 IDs.
fn offer(list: &mut Vec<Finding>, item: Finding) {
    if item.bytes == 0
        || (list.len() == LIMIT && list[LIMIT - 1].bytes >= item.bytes)
    {
        return;
    }
    let at = list.partition_point(|entry| entry.bytes >= item.bytes);
    list.insert(at, item);
    list.truncate(LIMIT);
}

struct Report {
    root: NodeId,
    hidden: bool,
    metric: Metric,
    now: u64,
    pending: Vec<(NodeId, Context)>,
    groups: [u64; TYPES.len()],
    total: u64,
    files: u64,
    errors: u64,
    lists: [Vec<Finding>; TABS.len()],
    // These facets overlap. Sum each before truncating its ranking.
    totals: [u64; TABS.len()],
}
impl Report {
    fn new(
        tree: &TreeArena,
        root: NodeId,
        hidden: bool,
        metric: Metric,
        now: u64,
    ) -> Self {
        // Don't inherit e.g. /tmp from outside the scanned tree.
        let base = Context::default().below(tree.name(tree.root()));
        let path = tree.path_of(root);
        let context = path
            .strip_prefix(tree.root_path())
            .unwrap_or(&path)
            .iter()
            .filter_map(|s| s.to_str())
            .fold(base, Context::below);
        Self {
            root,
            hidden,
            metric,
            now,
            pending: vec![(root, context)],
            groups: [0; TYPES.len()],
            total: 0,
            files: 0,
            errors: u64::from(tree.node(root).read_error()),
            lists: Default::default(),
            totals: [0; TABS.len()],
        }
    }
    fn record(&mut self, tab: usize, item: Finding) {
        self.totals[tab] = self.totals[tab].saturating_add(item.bytes);
        offer(&mut self.lists[tab], item);
    }

    fn step(&mut self, tree: &TreeArena) {
        let start = Instant::now();
        while let Some((parent, context)) = self.pending.pop() {
            for (id, node, name) in tree.child_entries(parent) {
                if !self.hidden && node.hidden() {
                    continue;
                }
                self.errors += u64::from(node.read_error());
                let bytes = node.value(self.metric);
                if node.is_dir() {
                    let next = context.below(name);
                    if next.cache && !context.cache {
                        self.record(
                            3,
                            Finding {
                                id,
                                bytes,
                                age: None,
                            },
                        );
                    }
                    self.pending.push((id, next));
                    continue;
                }
                let group = if node.kind() == NodeKind::File {
                    context.group(name)
                } else {
                    9
                };
                self.groups[group] = self.groups[group].saturating_add(bytes);
                self.total = self.total.saturating_add(bytes);
                self.files = self.files.saturating_add(node.files);
                if node.kind() != NodeKind::File || bytes == 0 {
                    continue;
                }
                let age = u64::try_from(node.modified)
                    .ok()
                    .filter(|&t| t != 0)
                    .and_then(|t| self.now.checked_sub(t));
                let item = Finding { id, bytes, age };
                self.record(0, item);
                if let Some(seconds) = age {
                    if seconds <= 7 * DAY {
                        self.record(1, item);
                    }
                    if seconds >= 180 * DAY {
                        self.record(2, item);
                    }
                }
            }
            // Yield between directories. The scanner's packed leaves decode sequentially.
            if start.elapsed() >= Duration::from_millis(8) {
                break;
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Insights {
    report: Option<Report>,
    tab: usize,
    pub(super) row: usize,
}
impl Insights {
    pub(super) fn invalidate(&mut self) {
        self.report = None;
        self.row = 0;
    }
    pub(super) fn busy(&self) -> bool {
        self.report
            .as_ref()
            .is_some_and(|report| !report.pending.is_empty())
    }
}
impl App {
    pub(super) fn draw_insights(&mut self, frame: &mut super::Frame<'_>) {
        if let (Some(tree), Some(root)) = (&self.arena, self.current_node_id())
        {
            let metric = self.active_metric();
            let hidden = self.options.include_hidden;
            if self.insights.report.as_ref().is_none_or(|r| {
                r.root != root || r.hidden != hidden || r.metric != metric
            }) {
                self.insights.row = 0;
                self.insights.report =
                    Some(Report::new(tree, root, hidden, metric, unix_now()));
            }
            if let Some(report) = &mut self.insights.report {
                report.step(tree);
            }
        }
        view::draw(self, frame);
    }
    pub(super) fn insight_key(&mut self, code: KeyCode) -> Option<PathBuf> {
        let panel = &mut self.insights;
        let last = panel
            .report
            .as_ref()
            .map_or(0, |r| r.lists[panel.tab].len().saturating_sub(1));
        match code {
            KeyCode::Esc | KeyCode::Char('i' | 'q') => {
                self.mode = InputMode::Normal;
            }
            KeyCode::Char(n @ '1'..='4') => {
                panel.tab = usize::from(n as u8 - b'1');
                panel.row = 0;
            }
            KeyCode::Right | KeyCode::Tab | KeyCode::Char('l') => {
                panel.tab = (panel.tab + 1) % TABS.len();
                panel.row = 0;
            }
            KeyCode::Left | KeyCode::BackTab | KeyCode::Char('h') => {
                panel.tab = (panel.tab + TABS.len() - 1) % TABS.len();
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
            KeyCode::Enter if !panel.busy() => {
                let id =
                    panel.report.as_ref()?.lists[panel.tab].get(panel.row)?.id;
                let tree = self.arena.as_ref()?;
                let parent = tree.node(id).parent?;
                let path = tree.path_of(parent);
                let refresh = self.visit(path.clone());
                if self.current_path == path {
                    self.filter_text.clear();
                    self.selected = self
                        .visible_children()
                        .iter()
                        .position(|&child| child == id)
                        .unwrap_or(0);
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
}
