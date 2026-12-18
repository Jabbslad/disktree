//! Interactive Ratatui terminal UI with instant SWR rendering, per-subtree
//! freshness badges (`fresh` / `stale` / `updating`), and click/enter
//! priority-interruptible revalidation.

mod advisor;
#[cfg(test)]
mod benchmark;
mod cache;
mod changes;
mod commands;
mod duplicates;
mod explorer;
mod history;
mod insights;
mod interface;
mod labels;
mod mosaic;
mod navbar;
mod navigation;
mod nested;
mod pointer;
mod settings;
mod theme;
mod trash;
mod widgets;

#[derive(Default)]
struct Targets {
    rows: Vec<(Rect, usize)>,
    tiles: Vec<(Rect, usize)>,
    crumbs: Vec<(Rect, PathBuf)>,
}

use crossterm::event::{
    DisableMouseCapture, EnableMouseCapture, MouseButton, MouseEventKind,
};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode,
    enable_raw_mode,
};
use disktree_scanner::{
    ActiveStorageMode, FallbackReason, Freshness, Metric, NodeId, ScanEvent,
    ScanOptions, ScanSession, ScanSnapshot, ScanStats, SpaceInfo,
    SubtreeStatus, TreeArena, unix_now,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Clear, Gauge, Paragraph, Row, Table, TableState,
};
use ratatui::{Frame, Terminal};
use rustc_hash::FxHashSet;

use crate::format::{human_age, human_bytes, usage_bar};

/// Sort key for the directory table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortBy {
    #[default]
    Size,
    Files,
    Modified,
    Name,
}

impl SortBy {
    const fn next(self) -> Self {
        match self {
            Self::Size => Self::Files,
            Self::Files => Self::Modified,
            Self::Modified => Self::Name,
            Self::Name => Self::Size,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Size => "size",
            Self::Files => "files",
            Self::Modified => "mtime",
            Self::Name => "name",
        }
    }
}

/// Explicit modal/input state machine for the TUI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InputMode {
    #[default]
    Normal,
    Filter,
    Insights,
    Advisor,
    Duplicates,
    Trash,
    Changes,
    Help,
}

/// Explicit exit transition for the TUI event loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitAction {
    Quit,
    ExportMarked,
}

/// Interactive application state (decoupled from terminal I/O for unit tests).
pub struct App {
    pub root_path: PathBuf,
    pub arena: Option<std::sync::Arc<TreeArena>>,
    /// Path of the currently viewed directory (tracked by path so live arena
    /// refreshes keep the user in the exact same directory!).
    pub current_path: PathBuf,
    pub freshness: Option<Freshness>,
    pub stats: ScanStats,
    pub storage_mode: ActiveStorageMode,
    pub fallback_reason: Option<FallbackReason>,
    pub space: Option<SpaceInfo>,
    pub options: ScanOptions,
    pub sort_by: SortBy,
    pub revalidating: bool,
    pub active_scan_path: Option<PathBuf>,
    pub updating_paths: FxHashSet<PathBuf>,
    pub marks: FxHashSet<PathBuf>,
    pub mode: InputMode,
    pub filter_text: String,
    pub status_message: Option<String>,
    pub selected: usize,
    pub exit: Option<ExitAction>,
    pub tick: usize,
    split: bool,
    hits: Targets,
    palette: theme::Theme,
    use_mint: bool,
    fullscreen: bool,
    map_focus: bool,
    pointer: pointer::Pointer,
    ui: interface::Interface,
    view: cache::ViewCache,
    mosaic: mosaic::MosaicCache,
    history: history::History,
    insights: insights::Insights,
    advisor: advisor::Advisor,
    duplicates: duplicates::Duplicates,
    trash: trash::Trash,
    changes: changes::Changes,
    scan_failed: bool,
    summaries: widgets::Summaries,
}

impl App {
    pub fn new(
        root_path: PathBuf,
        options: ScanOptions,
        storage_mode: ActiveStorageMode,
        fallback_reason: Option<FallbackReason>,
        space: Option<SpaceInfo>,
    ) -> Self {
        Self {
            current_path: root_path.clone(),
            root_path,
            arena: None,
            freshness: None,
            stats: ScanStats::default(),
            storage_mode,
            fallback_reason,
            space,
            options,
            sort_by: SortBy::Size,
            revalidating: true,
            active_scan_path: None,
            updating_paths: FxHashSet::default(),
            marks: FxHashSet::default(),
            mode: InputMode::Normal,
            filter_text: String::new(),
            status_message: None,
            selected: 0,
            exit: None,
            tick: 0,
            split: true,
            hits: Targets::default(),
            #[cfg(test)]
            palette: theme::Theme::mint(),
            #[cfg(not(test))]
            palette: theme::Theme::load(),
            use_mint: false,
            fullscreen: false,
            map_focus: false,
            pointer: pointer::Pointer::default(),
            ui: interface::Interface::default(),
            view: cache::ViewCache::default(),
            mosaic: mosaic::MosaicCache::default(),
            history: history::History::default(),
            insights: insights::Insights::default(),
            advisor: advisor::Advisor::default(),
            duplicates: duplicates::Duplicates::default(),
            trash: trash::Trash::default(),
            changes: changes::Changes::default(),
            scan_failed: false,
            summaries: widgets::Summaries::default(),
        }
    }

    /// Apply an incoming [`ScanEvent`] from `disktree-scanner`.
    #[cfg(test)]
    fn apply_event(&mut self, event: ScanEvent) {
        self.apply_batch([event]);
    }

    // Preserve scanner event order but rebuild the visible view only once per burst.
    fn apply_batch(
        &mut self,
        events: impl IntoIterator<Item = ScanEvent>,
    ) -> bool {
        let mut dirty = false;
        let mut changed = false;
        let mut anchor = None;
        for event in events {
            dirty = true;
            if !changed
                && matches!(
                    &event,
                    ScanEvent::Snapshot(_) | ScanEvent::SubtreeRefreshed { .. }
                )
            {
                anchor = self.selected_name();
                self.cancel_pending_review();
                self.duplicates.invalidate();
                self.ui.reset_pointer();
                self.view.clear();
                self.advisor.invalidate();
                self.insights.invalidate();
                self.pointer = pointer::Pointer::default();
                changed = true;
            }
            self.update(event);
        }
        if changed {
            self.restore_selection(anchor.as_deref());
        }
        dirty
    }

    fn selected_name(&self) -> Option<String> {
        let arena = self.arena.as_ref()?;
        self.visible_children()
            .get(self.selected)
            .map(|&id| arena.name(id).to_owned())
    }

    fn restore_selection(&mut self, name: Option<&str>) {
        let kids = self.visible_children();
        if let (Some(name), Some(tree), Some(current)) =
            (name, &self.arena, self.current_node_id())
            && let Some((id, _, _)) = tree
                .child_entries(current)
                .find(|(_, _, label)| *label == name)
            && let Some(index) = kids.iter().position(|&child| child == id)
        {
            self.selected = index;
        } else {
            self.selected = self.selected.min(kids.len().saturating_sub(1));
        }
    }

    fn update(&mut self, event: ScanEvent) {
        if self.mode == InputMode::Changes
            && !matches!(&event, ScanEvent::Progress { .. })
        {
            self.changes.invalidate();
        }
        match event {
            ScanEvent::Snapshot(snap) => self.apply_snapshot(snap),
            ScanEvent::SubtreeUpdating { path, .. } => {
                self.updating_paths.insert(path.clone());
                // A manual refresh ends with SubtreeRefreshed, not Finished.
                // Keep its lifetime separate from background revalidation.
                self.active_scan_path = Some(path);
            }
            ScanEvent::SubtreeRefreshed {
                path,
                arena: sub,
                scanned_at,
                stats,
                ..
            } => {
                self.updating_paths.remove(&path);
                if let Some(stats) = stats {
                    if path == self.root_path {
                        self.stats = stats;
                    } else {
                        self.stats.errors =
                            self.stats.errors.saturating_add(stats.errors);
                    }
                }
                if self.active_scan_path.as_ref() == Some(&path) {
                    self.active_scan_path = None;
                }
                if let Some(main_arena) = &mut self.arena {
                    if path == main_arena.root_path() {
                        *main_arena = sub;
                        let settings = (
                            self.options.dedup_hardlinks,
                            self.options.include_hidden,
                        );
                        if main_arena.aggregated_state() != Some(settings) {
                            std::sync::Arc::make_mut(main_arena)
                                .aggregate(settings.0, settings.1);
                        }
                        self.scan_failed = false;
                        self.freshness = Some(Freshness::Live { scanned_at });
                    } else if let Ok(rel) =
                        path.strip_prefix(main_arena.root_path())
                    {
                        let parts: Vec<String> = rel
                            .components()
                            .map(|c| {
                                c.as_os_str().to_string_lossy().into_owned()
                            })
                            .collect();
                        if let Some(target_id) = main_arena
                            .find_relative(parts.iter().map(String::as_str))
                        {
                            let main_arena =
                                std::sync::Arc::make_mut(main_arena);
                            main_arena.replace_node_contents(target_id, &sub);
                            main_arena.aggregate(
                                self.options.dedup_hardlinks,
                                self.options.include_hidden,
                            );
                            main_arena
                                .sort_children(self.options.byte_metric());
                        }
                    }
                } else {
                    self.arena = Some(sub);
                }
                self.status_message =
                    Some(format!("Refreshed {}", path.display()));
            }
            ScanEvent::Progress { stats, active_path } => {
                self.stats = stats;
                self.active_scan_path = active_path;
            }
            ScanEvent::StorageFallback { to, reason, .. } => {
                self.storage_mode = to;
                self.fallback_reason = Some(reason);
            }
            ScanEvent::Error { message } => {
                self.cancel_pending_review();
                self.duplicates.invalidate();
                self.insights.invalidate();
                self.advisor.invalidate();
                self.scan_failed = true;
                self.updating_paths.clear();
                self.active_scan_path = None;
                self.status_message = Some(format!("Error: {message}"));
            }
            ScanEvent::Finished => {
                self.revalidating = false;
                self.active_scan_path = None;
                self.updating_paths.clear();
            }
        }
    }

    fn apply_snapshot(&mut self, snap: ScanSnapshot) {
        self.scan_failed = false;
        let mut arena = std::sync::Arc::unwrap_or_clone(snap.arena);
        let settings =
            (self.options.dedup_hardlinks, self.options.include_hidden);
        if arena.aggregated_state() != Some(settings) {
            arena.aggregate(settings.0, settings.1);
        }
        arena.sort_children(self.options.byte_metric());
        self.revalidating = !matches!(
            snap.freshness,
            Freshness::Fresh { .. } | Freshness::Live { .. }
        );
        self.freshness = Some(snap.freshness);
        self.stats = snap.stats;
        self.storage_mode = snap.storage_mode;
        self.fallback_reason = snap.fallback_reason;
        self.arena = Some(std::sync::Arc::new(arena));
    }

    /// Resolve `self.current_path` to its [`NodeId`] in the active arena.
    pub fn current_node_id(&self) -> Option<NodeId> {
        let arena = self.arena.as_ref()?;
        if self.current_path == arena.root_path() {
            return Some(arena.root());
        }
        let rel = self.current_path.strip_prefix(arena.root_path()).ok()?;
        let parts: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        arena
            .find_relative(parts.iter().map(String::as_str))
            .or_else(|| Some(arena.root()))
    }

    /// Visible, filtered, sorted child [`NodeId`]s for the current directory.
    pub fn visible_children(&self) -> std::sync::Arc<[NodeId]> {
        self.view.entries(self)
    }

    fn compute_children(&self) -> Vec<(NodeId, u64)> {
        let Some(arena) = &self.arena else {
            return Vec::new();
        };
        let Some(cur) = self.current_node_id() else {
            return Vec::new();
        };
        let needle = self.filter_text.trim().to_ascii_lowercase();
        // Decode packed leaves sequentially once, not during every comparison.
        let metric = self.active_metric();
        let mut kids: Vec<_> = arena
            .child_entries(cur)
            .filter(|(_, node, name)| {
                (self.options.include_hidden || !node.hidden())
                    && (needle.is_empty()
                        || name.to_ascii_lowercase().contains(&needle))
            })
            .map(|(id, node, name)| {
                let bytes = node.value(metric);
                let rank = match self.sort_by {
                    SortBy::Size => bytes,
                    SortBy::Files => node.files,
                    SortBy::Modified => {
                        node.modified.cast_unsigned() ^ (1 << 63)
                    }
                    SortBy::Name => 0,
                };
                (std::cmp::Reverse(rank), name, id, bytes)
            })
            .collect();
        kids.sort_unstable_by_key(|&(rank, name, _, _)| (rank, name));
        kids.into_iter()
            .map(|(_, _, id, size)| (id, size))
            .collect()
    }

    const fn active_metric(&self) -> Metric {
        if self.options.apparent_size {
            Metric::ApparentBytes
        } else {
            Metric::Bytes
        }
    }

    fn clamp_selection(&mut self) {
        let count = self.visible_children().len();
        if count == 0 {
            self.selected = 0;
        } else if self.selected >= count {
            self.selected = count - 1;
        }
    }

    /// Handle a single keystroke, returning an optional path to immediately
    /// prioritize in the scanner.
    pub fn handle_key(&mut self, key: KeyEvent) -> Option<PathBuf> {
        if key.kind != KeyEventKind::Press || self.trash_running() {
            return None;
        }

        if key.modifiers.contains(KeyModifiers::CONTROL)
            && key.code == KeyCode::Char('c')
        {
            self.exit = Some(ExitAction::Quit);
            return None;
        }

        if let std::ops::ControlFlow::Break(result) = self.interface_key(key) {
            return result;
        }
        if key.code == KeyCode::Char('c')
            && matches!(self.mode, InputMode::Normal | InputMode::Insights)
        {
            self.start_advisor();
            return None;
        }
        if key.code == KeyCode::Char('u')
            && matches!(self.mode, InputMode::Normal | InputMode::Insights)
        {
            self.start_duplicates();
            return None;
        }
        if matches!(key.code, KeyCode::Delete | KeyCode::Char('X'))
            && matches!(self.mode, InputMode::Normal | InputMode::Duplicates)
            && !self.duplicates.busy()
        {
            self.ask_trash();
            return None;
        }
        if key.code == KeyCode::Char('d')
            && matches!(self.mode, InputMode::Insights | InputMode::Normal)
        {
            self.open_changes();
            return None;
        }
        match self.mode {
            InputMode::Advisor => return self.advisor_key(key.code),
            InputMode::Duplicates => return self.duplicate_key(key.code),
            InputMode::Trash => {
                self.trash_key(key.code);
                return None;
            }
            InputMode::Changes => return self.changes_key(key.code),
            InputMode::Insights => return self.insight_key(key.code),
            InputMode::Help => {
                if matches!(key.code, KeyCode::Esc | KeyCode::Char('?' | 'q')) {
                    self.mode = InputMode::Normal;
                }
                return None;
            }
            InputMode::Filter => {
                match key.code {
                    KeyCode::Esc => {
                        self.mode = InputMode::Normal;
                        self.filter_text.clear();
                        self.clamp_selection();
                    }
                    KeyCode::Enter => {
                        self.mode = InputMode::Normal;
                        self.clamp_selection();
                    }
                    KeyCode::Backspace => {
                        self.filter_text.pop();
                        self.clamp_selection();
                    }
                    KeyCode::Char(c) => {
                        self.filter_text.push(c);
                        self.clamp_selection();
                    }
                    _ => {}
                }
                return None;
            }
            InputMode::Normal => {}
        }

        match key.code {
            KeyCode::Left | KeyCode::Right
                if key.modifiers.contains(KeyModifiers::ALT) =>
            {
                return self.travel(key.code == KeyCode::Left);
            }
            KeyCode::Char('q') => {
                self.exit = Some(ExitAction::Quit);
            }
            KeyCode::Char('i') => self.mode = InputMode::Insights,
            KeyCode::Char('?') => {
                self.mode = InputMode::Help;
            }
            KeyCode::Char('v') => {
                self.split = !self.split;
                self.fullscreen = false;
                self.map_focus = false;
            }
            KeyCode::Char('t') if self.split => {
                self.use_mint = !self.use_mint;
                self.palette = if self.use_mint {
                    theme::Theme::mint()
                } else {
                    theme::Theme::load()
                };
            }
            KeyCode::Char('f') if self.split => {
                self.fullscreen = !self.fullscreen;
                self.map_focus = self.fullscreen;
            }
            KeyCode::Tab
                if self.split
                    && !self.fullscreen
                    && !self.hits.tiles.is_empty() =>
            {
                self.map_focus = !self.map_focus;
            }
            KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down
                if self.map_focus =>
            {
                if let Some(next) = navigation::neighbor(
                    &self.hits.tiles,
                    self.selected,
                    key.code,
                ) {
                    self.selected = next;
                } else if !self
                    .hits
                    .tiles
                    .iter()
                    .any(|&(_, i)| i == self.selected)
                    && let Some(&(_, first)) = self.hits.tiles.first()
                {
                    self.selected = first;
                }
            }
            KeyCode::Char('j') | KeyCode::Down => {
                let len = self.visible_children().len();
                if len > 0 && self.selected + 1 < len {
                    self.selected += 1;
                }
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.selected = self.selected.saturating_sub(1);
            }
            KeyCode::Char('g') | KeyCode::Home => {
                self.selected = 0;
            }
            KeyCode::Char('G') | KeyCode::End => {
                let len = self.visible_children().len();
                self.selected = len.saturating_sub(1);
            }
            KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right => {
                let kids = self.visible_children();
                if let Some(&child_id) = kids.get(self.selected)
                    && let Some(arena) = &self.arena
                    && arena.node(child_id).is_dir()
                {
                    return self.visit(arena.path_of(child_id));
                }
            }
            KeyCode::Backspace | KeyCode::Char('h') | KeyCode::Left => {
                if self.current_path != self.root_path
                    && let Some(parent) = self.current_path.parent()
                {
                    return self.visit(parent.to_path_buf());
                }
            }
            KeyCode::Char('a') => {
                let selected = self.selected_name();
                // The view sorts only its own rows. Avoid renumbering the whole arena.
                self.options.apparent_size = !self.options.apparent_size;
                self.restore_selection(selected.as_deref());
                self.status_message = Some(if self.options.apparent_size {
                    "Showing apparent size (zero rescan)".to_owned()
                } else {
                    "Showing allocated disk blocks (zero rescan)".to_owned()
                });
            }
            KeyCode::Char('H') => {
                self.insights.invalidate();
                let selected = self.selected_name();
                self.options.include_hidden = !self.options.include_hidden;
                if let Some(arena) = &mut self.arena {
                    let arena = std::sync::Arc::make_mut(arena);
                    arena.aggregate(
                        self.options.dedup_hardlinks,
                        self.options.include_hidden,
                    );
                    arena.sort_children(self.options.byte_metric());
                }
                self.restore_selection(selected.as_deref());
                self.status_message = Some(if self.options.include_hidden {
                    "Showing hidden entries".to_owned()
                } else {
                    "Hiding dotfiles".to_owned()
                });
            }
            KeyCode::Char('s') => {
                let selected = self.selected_name();
                self.sort_by = self.sort_by.next();
                self.restore_selection(selected.as_deref());
                self.status_message =
                    Some(format!("Sorted by {}", self.sort_by.label()));
            }
            KeyCode::Char('/') => {
                self.mode = InputMode::Filter;
            }
            KeyCode::Char(' ') => {
                let kids = self.visible_children();
                if let Some(&child_id) = kids.get(self.selected)
                    && let Some(arena) = &self.arena
                {
                    let path = arena.path_of(child_id);
                    if !self.marks.remove(&path) {
                        self.marks.insert(path);
                    }
                }
            }
            KeyCode::Char('e') => {
                if self.marks.is_empty() {
                    self.status_message = Some(
                        "No paths marked (press Space to mark)".to_owned(),
                    );
                } else {
                    self.exit = Some(ExitAction::ExportMarked);
                }
            }
            KeyCode::Char('r') => {
                let kids = self.visible_children();
                let target = if let Some(&child_id) = kids.get(self.selected)
                    && let Some(arena) = &self.arena
                    && arena.node(child_id).is_dir()
                {
                    arena.path_of(child_id)
                } else {
                    self.current_path.clone()
                };
                self.updating_paths.insert(target.clone());
                self.status_message =
                    Some(format!("Prioritizing refresh: {}", target.display()));
                return Some(target);
            }
            KeyCode::Char('R') => {
                let target = self.root_path.clone();
                self.updating_paths.insert(target.clone());
                self.status_message = Some("Refreshing full root…".to_owned());
                return Some(target);
            }
            _ => {}
        }
        None
    }

    /// Render the current state to a Ratatui [`Frame`].
    pub fn draw(&mut self, frame: &mut Frame<'_>) {
        self.draw_interface(frame);
    }

    fn draw_content(&mut self, frame: &mut Frame<'_>) {
        self.hits = Targets::default();
        if self.mode == InputMode::Advisor {
            self.draw_advisor(frame);
            return;
        }
        if self.mode == InputMode::Trash {
            self.draw_trash(frame);
            return;
        }
        if self.mode == InputMode::Duplicates {
            self.draw_duplicates(frame);
            return;
        }
        if self.mode == InputMode::Changes {
            self.draw_changes(frame);
            return;
        }
        if self.mode == InputMode::Insights {
            self.draw_insights(frame);
            return;
        }
        if self.split {
            if !self.fullscreen
                && (frame.area().width < 78 || frame.area().height < 18)
            {
                self.map_focus = false;
            }
            self.hits = explorer::draw(self, frame);
            if self.mode == InputMode::Help {
                draw_help_overlay(frame, frame.area());
            }
            return;
        }
        let mut table_area = frame.area();
        if self.ui.settings.nav
            && self.mode == InputMode::Normal
            && table_area.height >= 10
            && table_area.width >= 32
        {
            table_area.y += 1;
            table_area.height -= 1;
        }
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3),
                Constraint::Length(1),
                Constraint::Min(5),
                Constraint::Length(2),
            ])
            .split(table_area);

        self.draw_header(frame, chunks[0]);
        self.draw_space_bar(frame, chunks[1]);
        self.draw_table(frame, chunks[2]);
        self.draw_footer(frame, chunks[3]);

        if self.mode == InputMode::Help {
            draw_help_overlay(frame, frame.area());
        }
    }

    fn draw_header(&self, frame: &mut Frame<'_>, area: Rect) {
        let now = unix_now();
        let spinner =
            ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"][self.tick % 10];

        let (badge_text, badge_color) = if !self.updating_paths.is_empty() {
            (format!("{spinner} UPDATING"), Color::Cyan)
        } else if self.revalidating {
            match &self.freshness {
                Some(Freshness::Stale { newest_at, .. }) => (
                    format!(
                        "{spinner} STALE ({}) · REVALIDATING",
                        human_age(now.saturating_sub(*newest_at))
                    ),
                    Color::Yellow,
                ),
                Some(Freshness::Partial { .. }) => {
                    (format!("{spinner} PARTIAL · SCANNING"), Color::Yellow)
                }
                _ => (format!("{spinner} SCANNING"), Color::Cyan),
            }
        } else {
            match &self.freshness {
                Some(Freshness::Fresh { .. }) => {
                    ("FRESH".to_owned(), Color::Green)
                }
                Some(Freshness::Live { .. }) => {
                    ("LIVE".to_owned(), Color::Green)
                }
                Some(Freshness::Stale { newest_at, .. }) => (
                    format!(
                        "STALE · {}",
                        human_age(now.saturating_sub(*newest_at))
                    ),
                    Color::Yellow,
                ),
                _ => ("READY".to_owned(), Color::DarkGray),
            }
        };

        let storage_label = match (&self.storage_mode, &self.fallback_reason) {
            (ActiveStorageMode::Persistent, _) => "db".to_owned(),
            (ActiveStorageMode::TempDb, _) => "temp-db".to_owned(),
            (ActiveStorageMode::InMemory, Some(reason)) => {
                format!("in-memory ({reason:?})")
            }
            (ActiveStorageMode::InMemory, None) => "in-memory".to_owned(),
            (ActiveStorageMode::Streaming, _) => "stream".to_owned(),
        };

        let mode_label = if self.options.apparent_size {
            "apparent"
        } else {
            "blocks"
        };

        let title = Line::from(vec![
            Span::styled(
                " DiskTree TUI ",
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
            Span::styled(
                self.current_path.display().to_string(),
                Style::default().add_modifier(Modifier::BOLD),
            ),
            Span::raw("  "),
            Span::styled(
                format!("[{badge_text}]"),
                Style::default()
                    .fg(badge_color)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw("  "),
            Span::styled(
                format!(
                    "{mode_label} · sort:{} · {storage_label}",
                    self.sort_by.label()
                ),
                Style::default().fg(Color::DarkGray),
            ),
        ]);

        let current_summary = if let Some(arena) = &self.arena
            && let Some(cur) = self.current_node_id()
        {
            let node = arena.node(cur);
            let bytes = if self.options.apparent_size {
                node.apparent_bytes
            } else {
                node.allocated_bytes
            };
            format!(
                " {} · {} files · {} dirs · {} marked",
                human_bytes(bytes),
                node.files,
                node.dirs,
                self.marks.len()
            )
        } else {
            " Scanning filesystem…".to_owned()
        };

        let header = Paragraph::new(current_summary)
            .block(Block::default().borders(Borders::ALL).title(title));
        frame.render_widget(header, area);
    }

    fn draw_space_bar(&self, frame: &mut Frame<'_>, area: Rect) {
        if let Some(space) = self.space {
            let retained = space.used().saturating_sub(space.purgeable());
            let ratio =
                (retained as f64 / space.total.max(1) as f64).clamp(0.0, 1.0);
            let scope = if space.purgeable() > 0 {
                "non-purgeable"
            } else {
                "used"
            };
            let label = format!(
                "Volume: {} {scope} / {} total ({} available)",
                human_bytes(retained),
                human_bytes(space.total),
                human_bytes(space.headline().0),
            );
            let color = if ratio > 0.90 {
                Color::Red
            } else if ratio > 0.75 {
                Color::Yellow
            } else {
                Color::Blue
            };
            let gauge = Gauge::default()
                .ratio(ratio)
                .label(label)
                .gauge_style(Style::default().fg(color).bg(Color::DarkGray));
            frame.render_widget(gauge, area);
        }
    }

    fn draw_table(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let Some(arena) = &self.arena else {
            let placeholder = Paragraph::new(
                "Scanning… (subsequent runs within 15m load from cache in milliseconds)",
            )
            .block(Block::default().borders(Borders::ALL).title("Entries"));
            frame.render_widget(placeholder, area);
            return;
        };

        let cur = self.current_node_id().unwrap_or_else(|| arena.root());
        let parent_total = arena.node(cur).value(self.active_metric()).max(1);
        let kids = self.visible_children();
        let now = unix_now();

        // Two borders and the column header occupy three rows.
        let count = usize::from(area.height.saturating_sub(3));
        let first = self
            .selected
            .saturating_sub(count / 2)
            .min(kids.len().saturating_sub(count));
        for offset in 0..count.min(kids.len().saturating_sub(first)) {
            self.hits.rows.push((
                Rect::new(area.x, area.y + 2 + offset as u16, area.width, 1),
                first + offset,
            ));
        }
        let rows: Vec<Row<'_>> = kids
            .iter()
            .enumerate()
            .skip(first)
            .take(count)
            .map(|(index, &id)| {
                let node = arena.node(id);
                let path = arena.path_of(id);
                let marked = if self.marks.contains(&path) { "*" } else { " " };
                let bytes = if self.options.apparent_size {
                    node.effective_apparent_bytes()
                } else {
                    node.effective_allocated_bytes()
                };
                let frac = node.value(self.active_metric()) as f64
                    / parent_total as f64;
                let pct = format!("{:>5.1}%", frac * 100.0);
                let bar = usage_bar(frac, 14);

                let (status_str, status_color) = if !node.is_dir() {
                    (String::new(), Color::DarkGray)
                } else if self.updating_paths.contains(&path) {
                    ("updating…".to_owned(), Color::Cyan)
                } else {
                    match node.status() {
                        SubtreeStatus::Fresh { .. } => {
                            ("fresh".to_owned(), Color::Green)
                        }
                        SubtreeStatus::Stale { scanned_at } => (
                            format!(
                                "stale {}",
                                human_age(now.saturating_sub(scanned_at))
                            ),
                            Color::Yellow,
                        ),
                        SubtreeStatus::Updating { .. } => {
                            ("updating…".to_owned(), Color::Cyan)
                        }
                        SubtreeStatus::Unscanned => {
                            ("unscanned".to_owned(), Color::DarkGray)
                        }
                    }
                };

                let mut display_name = arena.name(id).to_owned();
                if node.is_dir() {
                    display_name.push('/');
                }
                if node.read_error() {
                    display_name.push_str(" [unreadable]");
                }

                let name_style = if node.read_error() {
                    Style::default().fg(Color::Red)
                } else if node.hidden() {
                    Style::default().fg(Color::DarkGray)
                } else if node.is_dir() {
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                };

                Row::new(vec![
                    Span::styled(
                        marked,
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(format!("{:>10}", human_bytes(bytes))),
                    Span::styled(pct, Style::default().fg(Color::DarkGray)),
                    Span::styled(bar, Style::default().fg(Color::Blue)),
                    Span::styled(
                        format!("{:>7}", node.files),
                        Style::default().fg(Color::DarkGray),
                    ),
                    Span::styled(status_str, Style::default().fg(status_color)),
                    Span::styled(display_name, name_style),
                ])
                .style(if self.pointer.hover == Some(index) {
                    Style::default().bg(self.palette.line)
                } else {
                    Style::default()
                })
            })
            .collect();

        let header = Row::new(vec![
            " ",
            "Size",
            "Share",
            "Usage",
            "Files",
            "Freshness",
            "Name",
        ])
        .style(
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        );

        let title = if self.mode == InputMode::Filter {
            format!("Filter: {}_", self.filter_text)
        } else if !self.filter_text.is_empty() {
            format!("Entries (filter: {})", self.filter_text)
        } else {
            format!("Entries ({})", kids.len())
        };

        let table = Table::new(
            rows,
            [
                Constraint::Length(1),
                Constraint::Length(11),
                Constraint::Length(7),
                Constraint::Length(15),
                Constraint::Length(8),
                Constraint::Length(16),
                Constraint::Min(16),
            ],
        )
        .header(header)
        .block(Block::default().borders(Borders::ALL).title(title))
        .row_highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        );

        let mut table_state = TableState::default();
        if !kids.is_empty() && count > 0 {
            table_state.select(Some(self.selected - first));
        }
        frame.render_stateful_widget(table, area, &mut table_state);
    }

    fn draw_footer(&self, frame: &mut Frame<'_>, area: Rect) {
        let line1 = if let Some(active) = &self.active_scan_path {
            Line::from(vec![
                Span::styled(
                    format!(
                        "walked:{} skipped:{} err:{} ",
                        self.stats.walked_dirs,
                        self.stats.skipped_fresh_dirs,
                        self.stats.errors,
                    ),
                    Style::default().fg(Color::Cyan),
                ),
                Span::styled(
                    active.display().to_string(),
                    Style::default().fg(Color::DarkGray),
                ),
            ])
        } else if let Some(msg) = &self.status_message {
            Line::from(Span::styled(
                msg.as_str(),
                Style::default().fg(Color::Yellow),
            ))
        } else {
            Line::from(Span::styled(
                format!(
                    "walked:{} skipped-fresh:{} ({} ms)",
                    self.stats.walked_dirs,
                    self.stats.skipped_fresh_dirs,
                    self.stats.duration_ms
                ),
                Style::default().fg(Color::DarkGray),
            ))
        };

        let line2 = Line::from(Span::styled(
            "j/k move · Enter/l open · h/Bksp up · r refresh · R full · a apparent · H hidden · s sort · / filter · Space mark · e export · ? help · q quit",
            Style::default().fg(Color::DarkGray),
        ));

        frame.render_widget(Paragraph::new(vec![line1, line2]), area);
    }
}

fn draw_help_overlay(frame: &mut Frame<'_>, area: Rect) {
    let width = 62u16.min(area.width.saturating_sub(4));
    let height = 27u16.min(area.height.saturating_sub(2));
    let rect = Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, rect);
    let help = Paragraph::new(vec![
        Line::from("  c                    Cleanup Advisor · read-only"),
        Line::from("  u                    Scan folder for duplicates"),
        Line::from("  Del / X              Review ONE selection for Trash"),
        Line::from("  i                    Insights for the whole folder"),
        Line::from("  d                    Compare snapshots; s saves locally"),
        Line::from("  Ctrl+P / ,           Commands / settings"),
        Line::from("  F2–F5                Explorer, map, insights, changes"),
        Line::from("  F6 / F7 / v          Duplicates / advisor / table"),
        Line::from("  Tab / arrows         Focus list or map / move spatially"),
        Line::from("  Alt+Left / Right     Back / forward; click a path above"),
        Line::from("  f / t                Fullscreen map / Mint or Omarchy"),
        Line::from("  Click / double-click Select / open; right-click goes up"),
        Line::from("  Wheel / hover        Move selection / highlight"),
        Line::from("  j / k / Up / Down    Move selection"),
        Line::from("  Enter / l / Right    Descend (prioritizes stale dir)"),
        Line::from("  Backspace / h / Left Ascend to parent directory"),
        Line::from("  r                    Immediate priority refresh of dir"),
        Line::from("  R                    Force full refresh of root"),
        Line::from("  a                    Toggle apparent vs allocated bytes"),
        Line::from("  H                    Toggle hidden dotfiles"),
        Line::from("  s                    Cycle sort (size/files/mtime/name)"),
        Line::from("  /                    Filter current directory"),
        Line::from("  Space                Mark / unmark path (read-only)"),
        Line::from("  e                    Exit & print marked paths list"),
        Line::from("  ? / Esc / q          Close help / quit"),
    ])
    .block(
        Block::default()
            .borders(Borders::ALL)
            .title(" DiskTree TUI keys ")
            .style(Style::default().bg(Color::Black)),
    );
    frame.render_widget(help, rect);
}

/// Run the interactive Ratatui event loop until the user quits.
/// Returns the sorted list of marked paths if the user pressed `e` to export.
pub fn run_tui(
    session: &ScanSession,
    root: &Path,
    options: ScanOptions,
    storage_mode: ActiveStorageMode,
    fallback_reason: Option<FallbackReason>,
    space: Option<SpaceInfo>,
) -> io::Result<Vec<PathBuf>> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut app = App::new(
        root.to_path_buf(),
        options,
        storage_mode,
        fallback_reason,
        space,
    );

    app.init_interface();
    let loop_res = (|| -> io::Result<()> {
        let mut dirty = true;
        while app.exit.is_none() {
            // Bound bursts so continuous progress cannot starve keyboard input.
            dirty |= app.apply_batch(
                std::iter::from_fn(|| session.try_recv().ok()).take(128),
            );
            dirty |= app.duplicates.poll();
            dirty |= app.advisor.poll();
            dirty |= app.poll_trash(session);
            // Avoid sorting large directories again on idle polls or mouse motion.
            if dirty {
                app.tick = app.tick.wrapping_add(1);
                terminal.draw(|frame| app.draw(frame))?;
                dirty = false;
            }

            let poll_ms =
                if app.mode == InputMode::Insights && app.insights.busy() {
                    dirty = true;
                    8
                } else if app.revalidating || !app.updating_paths.is_empty() {
                    33
                } else {
                    120
                };
            if event::poll(Duration::from_millis(poll_ms))? {
                let priority = match event::read()? {
                    Event::Resize(..) => {
                        app.ui.reset_pointer();
                        app.pointer = pointer::Pointer::default();
                        dirty = true;
                        continue;
                    }
                    Event::Key(key) => {
                        app.pointer = pointer::Pointer::default();
                        app.ui.reset_pointer();
                        dirty = true;
                        app.handle_key(key)
                    }
                    Event::Mouse(mouse) => app.route_mouse(mouse, &mut dirty),
                    _ => continue,
                };
                if let Some(prio_path) = priority
                    && let Err(err) = session.prioritize(&prio_path)
                {
                    app.update(ScanEvent::Error {
                        message: err.to_string(),
                    });
                }
            }
        }
        Ok(())
    })();

    session.cancel();
    let _ = disable_raw_mode();
    let _ = execute!(
        terminal.backend_mut(),
        DisableMouseCapture,
        LeaveAlternateScreen
    );
    let _ = terminal.show_cursor();

    loop_res?;

    if app.exit == Some(ExitAction::ExportMarked) {
        let mut exported: Vec<PathBuf> = app.marks.into_iter().collect();
        exported.sort();
        Ok(exported)
    } else {
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use disktree_scanner::{NodeFlags, NodeKind};
    use ratatui::backend::TestBackend;

    fn sample_app() -> App {
        let mut arena = TreeArena::new(PathBuf::from("/demo"), "demo");
        let stale_dir = arena.add_child(
            arena.root(),
            "stale_dir",
            NodeKind::Directory,
            0,
            0,
            100,
            NodeFlags::new(NodeKind::Directory),
        );
        arena
            .set_dir_status(stale_dir, SubtreeStatus::Stale { scanned_at: 10 });
        arena.add_child(
            stale_dir,
            "big.bin",
            NodeKind::File,
            8192,
            4000,
            100,
            NodeFlags::new(NodeKind::File),
        );
        let mut hidden_flags = NodeFlags::new(NodeKind::File);
        hidden_flags.set(NodeFlags::HIDDEN, true);
        arena.add_child(
            arena.root(),
            ".env",
            NodeKind::File,
            4096,
            20,
            100,
            hidden_flags,
        );
        arena.finish_building();
        arena.aggregate(true, true);
        arena.sort_children(Metric::Bytes);

        let mut app = App::new(
            PathBuf::from("/demo"),
            ScanOptions::default(),
            ActiveStorageMode::Persistent,
            None,
            Some(SpaceInfo {
                important_available: None,
                total: 1_000_000,
                free: 400_000,
                available: 350_000,
            }),
        );
        app.apply_event(ScanEvent::Snapshot(ScanSnapshot {
            arena: Arc::new(arena),
            freshness: Freshness::Stale {
                oldest_at: 10,
                newest_at: 10,
                stale_dirs: 1,
            },
            stats: ScanStats::default(),
            storage_mode: ActiveStorageMode::Persistent,
            fallback_reason: None,
        }));
        app
    }

    #[test]
    fn refresh_burst_preserves_selection_and_rebuilds_once() {
        let mut app = sample_app();
        let snapshot = || {
            let mut arena = TreeArena::new(PathBuf::from("/demo"), "demo");
            for (name, size) in [("new", 16384), ("stale_dir", 8192)] {
                let dir = arena.add_child(
                    arena.root(),
                    name,
                    NodeKind::Directory,
                    0,
                    0,
                    100,
                    NodeFlags::new(NodeKind::Directory),
                );
                arena.add_child(
                    dir,
                    "data",
                    NodeKind::File,
                    size,
                    size,
                    100,
                    NodeFlags::new(NodeKind::File),
                );
            }
            ScanEvent::Snapshot(ScanSnapshot {
                arena: Arc::new(arena),
                freshness: Freshness::Live { scanned_at: 200 },
                stats: ScanStats::default(),
                storage_mode: ActiveStorageMode::Persistent,
                fallback_reason: None,
            })
        };
        let before = app.view.generation();
        app.apply_batch([snapshot(), snapshot()]);
        assert_eq!(app.view.generation(), before + 2); // one clear, one rebuild
        assert_eq!(app.selected, 1);
        assert_eq!(app.selected_name().as_deref(), Some("stale_dir"));
        app.apply_event(ScanEvent::Finished);
        assert_eq!(app.view.generation(), before + 2);
    }

    #[test]
    fn large_maps_reveal_an_extra_level() {
        let mut app = sample_app();
        let tree = std::sync::Arc::make_mut(app.arena.as_mut().unwrap());
        let dir = tree.find_relative(["stale_dir"]).unwrap();
        tree.add_child(
            dir,
            "second.bin",
            NodeKind::File,
            8192,
            4000,
            100,
            NodeFlags::new(NodeKind::File),
        );
        tree.aggregate(true, true);
        let labels = |width, height| {
            nested::children(
                &app,
                app.arena.as_ref().unwrap().root(),
                Rect::new(0, 0, width, height),
            )
        };
        assert!(!labels(20, 8).iter().any(|(_, name)| name == "second.bin"));
        assert!(labels(100, 30).iter().any(|(_, name)| name == "second.bin"));
    }

    #[test]
    fn mosaic_has_no_gutters_or_background_coloured_children() {
        let mut app = sample_app();
        app.palette = theme::Theme::mint();
        app.options.include_hidden = true;
        let mut term = Terminal::new(TestBackend::new(120, 34)).unwrap();
        for fullscreen in [false, true] {
            app.fullscreen = fullscreen;
            term.draw(|f| app.draw(f)).unwrap();
            let buf = term.backend().buffer();
            let (left, bottom) = if fullscreen { (2, 31) } else { (49, 24) };
            for y in 6..bottom {
                for x in left..118 {
                    assert_ne!(
                        buf[(x, y)].bg,
                        app.palette.bg,
                        "gap at {x},{y}"
                    );
                    assert_eq!(
                        app.hits
                            .tiles
                            .iter()
                            .filter(|(r, _)| r.contains((x, y).into()))
                            .count(),
                        1
                    );
                }
            }
        }
    }

    #[test]
    fn fullscreen_and_mouse_keep_the_selected_directory() {
        let mut app = sample_app();
        let mut term = Terminal::new(TestBackend::new(120, 34)).unwrap();
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        term.draw(|f| app.draw(f)).unwrap();
        app.handle_key(key(KeyCode::Tab));
        assert!(app.map_focus);
        app.handle_key(key(KeyCode::Char('f')));
        term.draw(|f| app.draw(f)).unwrap();
        assert!(app.hits.rows.is_empty());
        let (r, index) = app.hits.tiles[0];
        let mouse = |kind| event::MouseEvent {
            kind,
            column: r.x,
            row: r.y,
            modifiers: KeyModifiers::NONE,
        };
        let mut dirty = false;
        app.mouse(mouse(MouseEventKind::Moved), &mut dirty);
        assert_eq!(app.pointer.hover, Some(index));
        assert!(dirty);
        let click = mouse(MouseEventKind::Down(MouseButton::Left));
        assert_eq!(app.mouse(click, &mut dirty), None);
        assert_eq!(app.selected, index);
        assert_eq!(app.mouse(click, &mut dirty), Some(KeyCode::Enter));
        assert_eq!(
            app.mouse(
                mouse(MouseEventKind::Down(MouseButton::Right)),
                &mut dirty
            ),
            Some(KeyCode::Backspace)
        );
        app.handle_key(key(KeyCode::Char('f')));
        term.draw(|f| app.draw(f)).unwrap();
        assert!(!app.hits.rows.is_empty());
        assert_eq!(app.selected, index);
        app.handle_key(key(KeyCode::Char('t')));
        assert_eq!(app.palette.bg, theme::Theme::mint().bg);
    }

    #[test]
    fn explorer_tiles_track_rows_and_resize() {
        let mut app = sample_app();
        for (w, h) in [(120, 34), (78, 18), (60, 16), (32, 10), (18, 5)] {
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
            term.draw(|f| app.draw(f)).unwrap();
            let count = app
                .hits
                .rows
                .iter()
                .chain(&app.hits.tiles)
                .filter(|(_, i)| *i == 0)
                .count();
            assert_eq!(count, if w >= 78 { 2 } else { usize::from(w >= 32) });
            for (r, _) in app.hits.rows.iter().chain(&app.hits.tiles) {
                assert!(r.right() <= w && r.bottom() <= h);
            }
        }
        app.handle_key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE));
        assert!(!app.split);
    }

    #[test]
    fn gauge_labels_the_non_purgeable_share() {
        let mut app = sample_app();
        app.space = Some(SpaceInfo {
            total: 100,
            free: 10,
            available: 10,
            important_available: Some(50),
        });
        let mut terminal = Terminal::new(TestBackend::new(100, 1)).unwrap();
        terminal.draw(|f| app.draw_space_bar(f, f.area())).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect();
        assert!(
            text.contains(&format!("{} non-purgeable", human_bytes(50))),
            "{text}"
        );
    }

    #[test]
    fn tui_draws_frames_and_prioritizes_stale_dir_on_enter() {
        let mut app = sample_app();
        let backend = TestBackend::new(100, 24);
        let mut terminal = Terminal::new(backend).expect("terminal");

        terminal.draw(|f| app.draw(f)).expect("draw initial");
        let buf = terminal.backend().buffer();
        let rendered: String = buf
            .content()
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect();
        assert!(rendered.contains("DiskTree TUI"));
        assert!(rendered.contains("stale_dir/"));

        // Pressing Enter on `stale_dir` descends AND returns it for immediate
        // priority revalidation!
        let prio =
            app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(prio, Some(PathBuf::from("/demo/stale_dir")));
        assert_eq!(app.current_path, PathBuf::from("/demo/stale_dir"));

        // Press Backspace to climb back up, toggle hidden (`H`) and apparent (`a`),
        // open help (`?`), and draw again without panicking.
        assert!(
            app.handle_key(KeyEvent::new(
                KeyCode::Backspace,
                KeyModifiers::NONE
            ))
            .is_none()
        );
        assert_eq!(app.visible_children().len(), 2);
        app.handle_key(KeyEvent::new(KeyCode::Char('H'), KeyModifiers::SHIFT));
        assert_eq!(app.visible_children().len(), 1);
        app.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE));
        assert!(app.options.apparent_size);
        app.handle_key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));
        assert_eq!(app.mode, InputMode::Help);
        terminal.draw(|f| app.draw(f)).expect("draw help");
    }
}
