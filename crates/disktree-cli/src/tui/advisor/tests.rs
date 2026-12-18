use super::*;
use crate::tui::{KeyEvent, KeyModifiers};
use disktree_scanner::{ActiveStorageMode, NodeFlags, ScanOptions};
use ratatui::{Terminal, backend::TestBackend};
const NOW: u64 = 500 * rules::DAY;
fn dir(tree: &mut TreeArena, parent: NodeId, name: &str) -> NodeId {
    let mut flags = NodeFlags::new(NodeKind::Directory);
    flags.set(NodeFlags::HIDDEN, name.starts_with('.'));
    tree.add_dir(parent, name, 1, flags, 1)
}
fn file(tree: &mut TreeArena, parent: NodeId, name: &str, size: u64, age: u64) {
    tree.add_child(
        parent,
        name,
        NodeKind::File,
        size,
        size * 2,
        i64::try_from(NOW - age * rules::DAY).unwrap(),
        NodeFlags::new(NodeKind::File),
    );
}
fn fixture() -> TreeArena {
    let mut tree = TreeArena::new(PathBuf::from("/tmp/studio"), "studio");
    let root = tree.root();
    let cache = dir(&mut tree, root, ".cache");
    let pip = dir(&mut tree, cache, "pip");
    let sub = dir(&mut tree, pip, "__pycache__");
    file(&mut tree, sub, "item", 100, 20);
    let hf = dir(&mut tree, cache, "huggingface");
    file(&mut tree, hf, "weights.gguf", 200, 40);
    let downloads = dir(&mut tree, root, "Downloads");
    file(&mut tree, downloads, "new", 300, 29);
    file(&mut tree, downloads, "old", 400, 30);
    let project = dir(&mut tree, root, "project");
    file(&mut tree, project, "Cargo.toml", 1, 100);
    let build = dir(&mut tree, project, "target");
    file(&mut tree, build, "data", 500, 1);
    let personal = dir(&mut tree, root, "target");
    file(&mut tree, personal, "data", 1000, 1);
    tree.finish_building();
    tree.aggregate(true, true);
    tree
}
#[test]
fn categories_are_disjoint_and_manifest_aware() {
    let tree = fixture();
    let report = analyse(
        &tree,
        tree.root(),
        Metric::Bytes,
        true,
        NOW,
        &Progress::default(),
    )
    .unwrap();
    assert_eq!(report.buckets[0].total, 1200);
    assert_eq!(report.buckets[0].count, 4);
    assert_eq!(report.buckets[Kind::Build as usize].total, 500);
    assert_eq!(report.buckets[Kind::Models as usize].total, 200);
    assert_eq!(report.buckets[Kind::Packages as usize].total, 100);
    assert_eq!(report.buckets[Kind::Downloads as usize].total, 400);
    let visible = analyse(
        &tree,
        tree.root(),
        Metric::ApparentBytes,
        false,
        NOW,
        &Progress::default(),
    )
    .unwrap();
    assert_eq!(visible.buckets[0].total, 1800);
}
#[test]
fn conservative_age_thresholds() {
    let ctx = Context::default();
    let day = rules::DAY;
    assert_eq!(ctx.file("foo.part", 10, None), None);
    assert_eq!(ctx.file("foo.part", 10, Some(day * 6)), None);
    assert_eq!(
        ctx.file("foo.PART", 10, Some(day * 7)),
        Some(Kind::Temporary)
    );
    assert_eq!(ctx.file("model.gguf", 1 << 30, Some(day * 179)), None);
    assert_eq!(
        ctx.file("model.gguf", 1 << 30, Some(day * 180)),
        Some(Kind::Old)
    );
    assert_eq!(
        ctx.below("ComfyUI")
            .below("temp")
            .file("clip.mp4", 64, Some(day * 7)),
        Some(Kind::Renders)
    );
}
#[test]
fn rankings_bound_memory_but_keep_totals() {
    let mut tree = TreeArena::new(PathBuf::from("/Downloads"), "Downloads");
    let root = tree.root();
    for i in 1..=100 {
        file(&mut tree, root, &format!("{i}"), i, 31);
    }
    tree.finish_building();
    tree.aggregate(true, true);
    let p = Progress::default();
    let report = analyse(&tree, root, Metric::Bytes, true, NOW, &p).unwrap();
    assert_eq!(report.buckets[0].items.len(), LIMIT);
    assert_eq!(report.buckets[0].items[0].bytes, 100);
    assert_eq!(report.buckets[0].total, 5050);
    p.cancel.store(true, Ordering::Relaxed);
    assert!(analyse(&tree, root, Metric::Bytes, true, NOW, &p).is_none());
}
#[test]
fn review_only_and_keyboard_reveal() {
    let tree = fixture();
    let mut app = App::new(
        tree.root_path().to_path_buf(),
        ScanOptions::default(),
        ActiveStorageMode::InMemory,
        None,
        None,
    );
    app.arena = Some(tree.into());
    app.freshness = Some(Freshness::Live { scanned_at: NOW });
    app.revalidating = false;
    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    app.handle_key(key(KeyCode::Char('c')));
    let start = std::time::Instant::now();
    while app.advisor.job.is_some() {
        app.advisor.poll();
        assert!(start.elapsed().as_secs() < 5);
        std::thread::yield_now();
    }
    for code in [KeyCode::Delete, KeyCode::Char('X'), KeyCode::Char(' ')] {
        app.handle_key(key(code));
        assert_eq!(app.mode, InputMode::Advisor);
        assert!(app.marks.is_empty());
    }
    for (w, h) in [(12, 5), (48, 18), (92, 24), (120, 36)] {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| app.draw(f)).unwrap();
    }
    app.handle_key(key(KeyCode::Tab));
    app.handle_key(key(KeyCode::Enter));
    assert_eq!(app.mode, InputMode::Normal);
    assert_eq!(app.selected_name().as_deref(), Some("target"));
    assert_eq!(app.current_path, PathBuf::from("/tmp/studio/project"));
}
