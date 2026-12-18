use super::*;
use disktree_scanner::{
    ActiveStorageMode, NodeFlags, NodeKind, ScanOptions, TreeArena,
};
use ratatui::{Terminal, backend::TestBackend};
fn fixture() -> App {
    let mut arena = TreeArena::new(PathBuf::from("/demo"), "demo");
    let dir = arena.add_dir(
        arena.root(),
        "models",
        1,
        NodeFlags::new(NodeKind::Directory),
        1,
    );
    for (parent, name) in
        [(dir, "private-model.gguf"), (arena.root(), "private.txt")]
    {
        arena.add_child(
            parent,
            name,
            NodeKind::File,
            4096,
            42,
            1,
            NodeFlags::new(NodeKind::File),
        );
    }
    arena.finish_building();
    arena.aggregate(true, true);
    let mut app = App::new(
        PathBuf::from("/demo"),
        ScanOptions::default(),
        ActiveStorageMode::InMemory,
        None,
        None,
    );
    app.arena = Some(arena.into());
    app.revalidating = false;
    app.freshness = Some(Freshness::Live { scanned_at: 1 });
    app
}
fn snapshot(saved: u64, items: &[(&str, u64)]) -> Snapshot {
    Snapshot {
        saved,
        scanned: saved,
        sizes: items.iter().map(|&(s, n)| (s.to_owned(), n)).collect(),
    }
}
#[test]
fn signed_changes_include_new_missing_and_zero_byte_folders() {
    let before = snapshot(
        1,
        &[("gone", 100), ("grew", 20), ("smaller", 50), ("same", 1)],
    );
    let after = snapshot(
        2,
        &[("grew", 100), ("new", 0), ("smaller", 49), ("same", 1)],
    );
    let rows = compare(&before, &after);
    assert_eq!(
        rows.iter().map(Change::delta).collect::<Vec<_>>(),
        [-100, 80, -1, 0]
    );
    assert_eq!(rows[0].after, None);
    assert_eq!(rows[3].before, None);
    assert_eq!(
        rows.iter().map(Change::delta).sum::<i128>(),
        i128::from(after.total()) - i128::from(before.total())
    );
}
#[test]
fn captures_whole_folder_and_rejects_incomplete_scans() {
    let mut app = fixture();
    app.filter_text = "absent".into();
    let snap = capture(&app).unwrap();
    assert_eq!(snap.total(), 8192);
    assert_eq!(snap.sizes[""], 4096);
    assert!(!serde_json::to_string(&snap).unwrap().contains("private"));
    app.options.apparent_size = true;
    assert_eq!(capture(&app).unwrap().total(), 84);
    app.stats.errors = 1;
    assert!(capture(&app).is_err());
    app.stats.errors = 0;
    app.revalidating = true;
    assert!(capture(&app).is_err());
}
#[test]
fn persistence_is_bounded_and_preserves_invalid_or_unrelated_records() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("data.json");
    let mut app = fixture();
    let scope = Scope::from_app(&app);
    assert!(store::load(&path, &scope).unwrap().is_empty());
    assert!(!path.exists());
    for t in 1..=35 {
        store::save(&path, &scope, snapshot(t, &[("a", t)])).unwrap();
    }
    let data = store::load(&path, &scope).unwrap();
    assert_eq!(data.len(), 32);
    assert_eq!(data[0].saved, 35);
    assert_eq!(data[31].saved, 4);
    app.options.include_hidden = false;
    assert!(
        store::save(&path, &Scope::from_app(&app), Snapshot::default())
            .is_err()
    );
    std::fs::write(&path, "broken").unwrap();
    assert!(store::save(&path, &scope, Snapshot::default()).is_err());
    assert_eq!(std::fs::read_to_string(path).unwrap(), "broken");
}
#[test]
fn age_cutoff_never_substitutes_a_newer_baseline() {
    let mut panel = Changes {
        records: vec![
            snapshot(999_999, &[]),
            snapshot(913_600, &[]),
            snapshot(300_000, &[]),
        ],
        ..Changes::default()
    };
    panel.older_than(1, 1_000_000);
    assert_eq!(panel.baseline, 1);
    panel.older_than(7, 1_000_000);
    assert_eq!(panel.baseline, 2);
    panel.older_than(10, 1_000_000);
    assert_eq!(panel.baseline, 2);
    assert!(!panel.message.is_empty());
}
#[test]
fn manual_refresh_finishes_without_a_second_background_finished_event() {
    use disktree_scanner::{Priority, ScanEvent};
    let mut app = fixture();
    let path = app.root_path.clone();
    app.apply_event(ScanEvent::SubtreeUpdating {
        path: path.clone(),
        priority: Priority::Immediate,
    });
    assert!(capture(&app).is_err());
    app.apply_event(ScanEvent::SubtreeRefreshed {
        path,
        arena: fixture().arena.unwrap(),
        scanned_at: 2,
        stats: Some(disktree_scanner::ScanStats::default()),
        priority: Priority::Immediate,
    });
    assert_eq!(capture(&app).unwrap().scanned, 2);
}

#[test]
fn resize_and_open_existing_folder() {
    let mut app = fixture();
    app.mode = InputMode::Changes;
    app.changes.current = Some(capture(&app).unwrap());
    app.changes.records.push(snapshot(1, &[("", 4096)]));
    app.changes.choose(0);
    for (w, h) in [(16, 5), (48, 15), (120, 36)] {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| app.draw(f)).unwrap();
    }
    app.changes_key(KeyCode::Enter);
    assert_eq!(app.current_path, PathBuf::from("/demo/models"));
}
