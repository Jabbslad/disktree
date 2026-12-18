use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::Arc;

use super::{App, NodeId, SortBy};

/// One directory at a time. Snapshot replacement must clear the cache:
/// the same path can resolve to different IDs in a new arena.
#[derive(Default)]
pub(super) struct ViewCache {
    view: RefCell<Option<View>>,
    generation: Cell<u64>,
}

struct View {
    path: PathBuf,
    filter: String,
    sort: SortBy,
    include_hidden: bool,
    apparent_size: bool,
    entries: Arc<[NodeId]>,
    sizes: Arc<[u64]>,
    largest: u64,
}

impl ViewCache {
    pub(super) fn entries(&self, app: &App) -> Arc<[NodeId]> {
        // Compare borrowed inputs so a redraw never clones the path or filter.
        if let Some(view) = self.view.borrow().as_ref()
            && view.path == app.current_path
            && view.filter == app.filter_text
            && view.sort == app.sort_by
            && view.include_hidden == app.options.include_hidden
            && view.apparent_size == app.options.apparent_size
        {
            return Arc::clone(&view.entries);
        }

        let (ids, sizes): (Vec<_>, Vec<_>) =
            app.compute_children().into_iter().unzip();
        let entries: Arc<[NodeId]> = ids.into();
        self.replace(Some(View {
            path: app.current_path.clone(),
            filter: app.filter_text.clone(),
            sort: app.sort_by,
            include_hidden: app.options.include_hidden,
            apparent_size: app.options.apparent_size,
            entries: Arc::clone(&entries),
            largest: sizes.iter().copied().max().unwrap_or(0).max(1),
            sizes: sizes.into(),
        }));
        entries
    }

    pub(super) fn sizes(&self) -> Option<(Arc<[u64]>, u64)> {
        self.view
            .borrow()
            .as_ref()
            .map(|view| (Arc::clone(&view.sizes), view.largest))
    }

    pub(super) fn clear(&self) {
        self.replace(None);
    }

    fn replace(&self, view: Option<View>) {
        *self.view.borrow_mut() = view;
        self.generation.set(self.generation().wrapping_add(1));
    }

    pub(super) const fn generation(&self) -> u64 {
        self.generation.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use disktree_scanner::{
        ActiveStorageMode, NodeFlags, NodeKind, ScanOptions, TreeArena,
    };

    fn app_with_child() -> App {
        let root = PathBuf::from("/demo");
        let mut arena = TreeArena::new(root.clone(), "demo");
        arena.add_child(
            arena.root(),
            "child",
            NodeKind::Directory,
            0,
            0,
            0,
            NodeFlags::new(NodeKind::Directory),
        );
        arena.finish_building();
        let mut app = App::new(
            root,
            ScanOptions::default(),
            ActiveStorageMode::Persistent,
            None,
            None,
        );
        app.arena = Some(arena.into());
        app
    }

    #[test]
    fn reuses_entries_until_cleared() {
        let mut app = app_with_child();
        let cache = ViewCache::default();
        assert_eq!(cache.generation(), 0);
        let first = cache.entries(&app);
        assert_eq!(first.len(), 1);
        assert_eq!(cache.generation(), 1);
        app.tick += 1;
        assert!(Arc::ptr_eq(&first, &cache.entries(&app)));
        assert_eq!(cache.generation(), 1);

        cache.clear();
        assert_eq!(cache.generation(), 2);
        let fresh = cache.entries(&app);
        assert_eq!(cache.generation(), 3);
        assert_eq!(fresh, first);
        assert!(!Arc::ptr_eq(&fresh, &first));
    }

    #[test]
    fn each_key_change_recomputes_once() {
        let mut app = app_with_child();
        let cache = ViewCache::default();
        let check = |app: &App, generation| {
            let entries = cache.entries(app);
            assert!(
                entries
                    .iter()
                    .copied()
                    .eq(app.compute_children().into_iter().map(|(id, _)| id))
            );
            assert!(Arc::ptr_eq(&entries, &cache.entries(app)));
            assert_eq!(cache.generation(), generation);
        };
        check(&app, 1);
        app.sort_by = SortBy::Name;
        check(&app, 2);
        app.options.include_hidden = !app.options.include_hidden;
        check(&app, 3);
        app.options.apparent_size = !app.options.apparent_size;
        check(&app, 4);
        app.filter_text.push_str("child");
        check(&app, 5);
        app.current_path.push("child");
        check(&app, 6);
        assert!(cache.entries(&app).is_empty());
    }
}
