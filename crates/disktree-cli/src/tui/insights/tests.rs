use super::*;
use crossterm::event::{KeyEvent, KeyModifiers};
use disktree_scanner::{ActiveStorageMode, NodeFlags, ScanOptions};
use ratatui::{Terminal, backend::TestBackend};

const NOW: u64 = 500 * DAY;
fn file(
    tree: &mut TreeArena,
    parent: NodeId,
    name: &str,
    bytes: u64,
    modified: u64,
) -> NodeId {
    let mut flags = NodeFlags::new(NodeKind::File);
    flags.set(NodeFlags::HIDDEN, name.starts_with('.'));
    tree.add_child(
        parent,
        name,
        NodeKind::File,
        bytes,
        bytes * 2,
        i64::try_from(modified).unwrap(),
        flags,
    )
}
fn arena() -> TreeArena {
    let mut tree = TreeArena::new(PathBuf::from("/tmp/fixture"), "fixture");
    let root = tree.root();
    let cache =
        tree.add_dir(root, "cache", 1, NodeFlags::new(NodeKind::Directory), 1);
    let nested = tree.add_dir(
        cache,
        "__pycache__",
        1,
        NodeFlags::new(NodeKind::Directory),
        1,
    );
    file(&mut tree, nested, "data", 10, NOW - 7 * DAY);
    file(&mut tree, cache, "model.GGUF", 100, NOW - 180 * DAY);
    file(&mut tree, root, "scene.png", 50, 0);
    file(&mut tree, root, ".movie.mp4", 20, NOW + 1);
    tree.finish_building();
    tree.aggregate(true, true);
    tree
}
fn analyse(tree: &TreeArena, hidden: bool, metric: Metric) -> Report {
    let mut report = Report::new(tree, tree.root(), hidden, metric, NOW);
    while !report.pending.is_empty() {
        report.step(tree);
    }
    report
}
#[test]
fn groups_are_exclusive_and_cache_candidates_do_not_overlap() {
    let tree = arena();
    let r = analyse(&tree, true, Metric::Bytes);
    assert_eq!(r.groups, [100, 50, 20, 0, 0, 0, 0, 10, 0, 0]);
    assert_eq!(r.total, 180);
    assert_eq!(r.totals, [180, 10, 100, 110]);
    assert_eq!(r.lists[3].len(), 1);
    assert_eq!(r.lists[3][0].bytes, 110);
    assert_eq!(r.lists[1].len(), 1);
    assert_eq!(r.lists[1][0].bytes, 10);
    assert_eq!(r.lists[2].len(), 1);
    assert_eq!(r.lists[2][0].bytes, 100);
    let apparent = analyse(&tree, false, Metric::ApparentBytes);
    assert_eq!(apparent.total, 320);
    assert_eq!(apparent.groups[2], 0);
}
#[test]
fn deduped_links_do_not_inflate_totals_or_rankings() {
    let mut tree = TreeArena::new(PathBuf::from("/demo"), "demo");
    let root = tree.root();
    for name in ["one", "two"] {
        let id = file(&mut tree, root, name, 8192, NOW);
        tree.record_hardlink(id, 1, 77);
    }
    tree.finish_building();
    tree.aggregate(true, true);
    let r = analyse(&tree, true, Metric::Bytes);
    assert_eq!(r.total, 8192);
    assert_eq!(r.lists[0].len(), 1);
}
#[test]
fn retains_largest_entries_even_when_they_arrive_last() {
    let mut tree = TreeArena::new(PathBuf::from("/demo"), "demo");
    let root = tree.root();
    for i in 1..=99 {
        file(&mut tree, root, &format!("{i}.mp4"), i, NOW);
    }
    tree.finish_building();
    tree.aggregate(true, true);
    let r = analyse(&tree, true, Metric::Bytes);
    assert_eq!(r.lists[0].len(), LIMIT);
    assert_eq!(r.lists[0][0].bytes, 99);
    assert_eq!(r.lists[0][LIMIT - 1].bytes, 68);
    assert_eq!(r.total, 4950);
    assert_eq!(r.totals, [4950, 4950, 0, 0]);
}
#[test]
fn insights_resizes_reveals_and_returns_to_explorer() {
    let mut app = App::new(
        PathBuf::from("/tmp/fixture"),
        ScanOptions::default(),
        ActiveStorageMode::InMemory,
        None,
        None,
    );
    app.arena = Some(arena().into());
    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    app.handle_key(key(KeyCode::Char('i')));
    assert_eq!(app.mode, InputMode::Insights);
    for (w, h) in [(12, 5), (48, 16), (80, 20), (96, 21), (120, 36)] {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| app.draw(f)).unwrap();
        while app.insights.busy() {
            term.draw(|f| app.draw(f)).unwrap();
        }
    }
    app.handle_key(key(KeyCode::Right));
    assert_eq!(app.insights.tab, 1);
    app.handle_key(key(KeyCode::Left));
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(app.mode, InputMode::Normal);
    assert_eq!(app.current_path, PathBuf::from("/tmp/fixture/cache"));
    assert_eq!(app.selected_name().as_deref(), Some("model.GGUF"));
    assert!(app.marks.is_empty());
}
