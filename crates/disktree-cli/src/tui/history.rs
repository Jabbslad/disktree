//! Browser history stores names, not arena IDs or rows: a refresh can
//! renumber nodes and reorder siblings while a directory is off screen.

use std::collections::VecDeque;
use std::mem;
use std::path::{Component, Path, PathBuf};

use super::{App, SortBy, SubtreeStatus};

// Keep a long session bounded even when paths and filters are large.
const LIMIT: usize = 128;

#[derive(Default)]
pub(super) struct History {
    back: VecDeque<View>,
    forward: VecDeque<View>,
}

struct View {
    path: PathBuf,
    selected: Option<String>,
    filter: String,
    sort: SortBy,
    map_focus: bool,
    fullscreen: bool,
}

fn remember(stack: &mut VecDeque<View>, view: View) {
    if stack.len() == LIMIT {
        stack.pop_front();
    }
    stack.push_back(view);
}

impl App {
    // Unlike rendering, navigation must never substitute the root for a
    // missing directory. Only walk directory edges in the active snapshot.
    fn destination(&self, path: &Path) -> Option<SubtreeStatus> {
        let arena = self.arena.as_ref()?;
        if arena.root_path() != self.root_path || path == self.current_path {
            return None;
        }
        let mut id = arena.root();
        for part in path.strip_prefix(&self.root_path).ok()?.components() {
            let Component::Normal(name) = part else {
                return None;
            };
            let name = name.to_str()?;
            id = arena
                .child_dirs(id)
                .find(|&child| arena.name(child) == name)?;
        }
        Some(arena.node(id).status())
    }

    pub(super) fn visit(&mut self, path: PathBuf) -> Option<PathBuf> {
        let status = self.destination(&path)?;
        // Climbing several levels via a breadcrumb should highlight the
        // branch we came from, just like ascending a single level.
        let selected = self
            .current_path
            .strip_prefix(&path)
            .ok()
            .and_then(|tail| tail.iter().next())
            .and_then(|name| name.to_str())
            .map(str::to_owned);
        let next = View {
            path,
            selected,
            filter: String::new(),
            sort: self.sort_by,
            map_focus: self.map_focus,
            fullscreen: self.fullscreen,
        };
        let previous = self.switch_view(next);
        remember(&mut self.history.back, previous);
        self.history.forward.clear();
        self.navigation_refresh(status)
    }

    pub(super) fn travel(&mut self, back: bool) -> Option<PathBuf> {
        loop {
            let next = if back {
                self.history.back.pop_back()
            } else {
                self.history.forward.pop_back()
            }?;
            // A removed directory should not strand older valid entries.
            let Some(status) = self.destination(&next.path) else {
                continue;
            };
            let previous = self.switch_view(next);
            let reverse = if back {
                &mut self.history.forward
            } else {
                &mut self.history.back
            };
            remember(reverse, previous);
            return self.navigation_refresh(status);
        }
    }

    fn switch_view(&mut self, next: View) -> View {
        let selected =
            self.visible_children().get(self.selected).and_then(|&id| {
                self.arena.as_ref().map(|arena| arena.name(id).to_owned())
            });
        let previous = View {
            selected,
            path: mem::replace(&mut self.current_path, next.path),
            filter: mem::replace(&mut self.filter_text, next.filter),
            sort: mem::replace(&mut self.sort_by, next.sort),
            map_focus: mem::replace(&mut self.map_focus, next.map_focus),
            fullscreen: mem::replace(&mut self.fullscreen, next.fullscreen),
        };
        self.selected = next
            .selected
            .and_then(|name| {
                let arena = self.arena.as_ref()?;
                self.visible_children()
                    .iter()
                    .position(|&id| arena.name(id) == name)
            })
            .unwrap_or(0);
        previous
    }

    // A successful move to a fresh directory needs no scanner interrupt.
    fn navigation_refresh(&mut self, status: SubtreeStatus) -> Option<PathBuf> {
        if matches!(
            status,
            SubtreeStatus::Stale { .. } | SubtreeStatus::Unscanned
        ) {
            self.updating_paths.insert(self.current_path.clone());
            Some(self.current_path.clone())
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use disktree_scanner::{
        ActiveStorageMode, NodeFlags, NodeKind, ScanOptions, TreeArena,
    };

    fn app() -> App {
        let root = PathBuf::from("/demo");
        let mut arena = TreeArena::new(root.clone(), "demo");
        for name in ["alpha", "beta", ".extra", "file"] {
            let kind = if name == "file" {
                NodeKind::File
            } else {
                NodeKind::Directory
            };
            let mut flags = NodeFlags::new(kind);
            flags.set(NodeFlags::HIDDEN, name.starts_with('.'));
            let id = arena.add_child(arena.root(), name, kind, 0, 0, 0, flags);
            if kind == NodeKind::Directory {
                arena
                    .set_dir_status(id, SubtreeStatus::Stale { scanned_at: 1 });
            }
        }
        arena.finish_building();
        let mut app = App::new(
            root,
            ScanOptions::default(),
            ActiveStorageMode::Persistent,
            None,
            None,
        );
        app.options.include_hidden = false;
        app.arena = Some(arena.into());
        app
    }

    #[test]
    fn restores_view_and_finds_selection_after_rows_shift() {
        let mut app = app();
        app.sort_by = SortBy::Name;
        app.filter_text = "a".into();
        app.selected = 1; // beta
        app.map_focus = true;
        app.fullscreen = true;
        let beta = app.root_path.join("beta");
        assert_eq!(app.visit(beta.clone()), Some(beta.clone()));
        assert!(app.filter_text.is_empty());
        app.options.include_hidden = true;
        app.sort_by = SortBy::Files;
        app.map_focus = false;
        app.fullscreen = false;
        app.travel(true);
        assert_eq!(app.current_path, app.root_path);
        assert_eq!(app.filter_text, "a");
        assert_eq!(app.sort_by, SortBy::Name);
        assert!(app.map_focus && app.fullscreen);
        assert_eq!(app.selected, 2); // .extra now precedes alpha and beta
        assert_eq!(app.travel(false), Some(beta));
        assert_eq!(app.sort_by, SortBy::Files);
        assert!(!app.map_focus && !app.fullscreen);
        assert_eq!(app.selected, 0);
    }

    #[test]
    fn bounds_both_directions() {
        let mut app = app();
        for _ in 0..LIMIT {
            app.visit(app.root_path.join("alpha"));
            app.visit(app.root_path.clone());
        }
        assert_eq!(app.history.back.len(), LIMIT);
        for _ in 0..LIMIT {
            app.travel(true);
        }
        assert!(app.history.back.is_empty());
        assert_eq!(app.history.forward.len(), LIMIT);
        assert_eq!(app.travel(true), None);
    }

    #[test]
    fn invalid_visits_preserve_forward_branch_until_a_new_visit() {
        let mut app = app();
        app.visit(app.root_path.join("alpha"));
        app.travel(true);
        for invalid in ["", "missing", "file", "../demo/alpha", "/elsewhere"] {
            assert_eq!(app.visit(app.root_path.join(invalid)), None);
            assert_eq!(app.current_path, app.root_path);
            assert!(app.history.back.is_empty());
            assert_eq!(app.history.forward.len(), 1);
        }
        app.visit(app.root_path.join("beta"));
        assert_eq!(app.travel(false), None);
        assert_eq!(app.current_path, app.root_path.join("beta"));
    }

    #[test]
    fn skips_vanished_directory_and_falls_back_for_missing_selection() {
        let mut app = app();
        app.visit(app.root_path.join("alpha"));
        app.visit(app.root_path.join("beta"));
        app.history.back[1].path = app.root_path.join("gone");
        app.history.back[0].selected = Some("gone".into());
        app.travel(true);
        assert_eq!(app.current_path, app.root_path);
        assert_eq!(app.selected, 0);
        assert_eq!(app.history.forward.len(), 1);
        assert!(app.history.back.is_empty());
    }
}
