use super::*;
use crate::tui::{KeyEvent, KeyModifiers};
use disktree_scanner::{ActiveStorageMode, NodeFlags, ScanOptions, TreeArena};
use ratatui::{Terminal, backend::TestBackend};
use std::fs;

fn fixture() -> (tempfile::TempDir, App) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let mut tree = TreeArena::new(root.clone(), "test");
    for name in ["first", "second"] {
        fs::write(root.join(name), b"abcd").unwrap();
        tree.add_child(
            tree.root(),
            name,
            NodeKind::File,
            4096,
            4,
            0,
            NodeFlags::new(NodeKind::File),
        );
    }
    tree.finish_building();
    tree.aggregate(true, true);
    let mut app = App::new(
        root,
        ScanOptions::default(),
        ActiveStorageMode::InMemory,
        None,
        None,
    );
    app.arena = Some(tree.into());
    app.revalidating = false;
    (tmp, app)
}
fn key(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}
fn prompt(app: &mut App) {
    key(app, KeyCode::Delete);
    assert_eq!(app.mode, InputMode::Trash);
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    terminal.draw(|f| app.draw(f)).unwrap();
    assert!(app.trash.shown, "{}", app.trash.message);
}
#[test]
fn cancel_empty_answer_and_resize_cannot_authorize_trash() {
    let (_tmp, mut app) = fixture();
    if !removal::detect_trash_backend().is_available() {
        return;
    }
    app.marks.insert(app.root_path.join("second"));
    prompt(&mut app);
    assert_eq!(
        app.trash.review.as_ref().unwrap().target.path,
        app.root_path.join("first")
    );
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.mode, InputMode::Normal);
    prompt(&mut app);
    for ch in "TRASH".chars() {
        key(&mut app, KeyCode::Char(ch));
    }
    key(&mut app, KeyCode::Esc);
    prompt(&mut app);
    assert!(app.trash.answer.is_empty());
    let mut term = Terminal::new(TestBackend::new(22, 8)).unwrap();
    term.draw(|f| app.draw(f)).unwrap();
    for ch in "TRASH".chars() {
        key(&mut app, KeyCode::Char(ch));
    }
    key(&mut app, KeyCode::Enter);
    assert!(!app.trash.shown);
    assert!(app.trash.running.is_none());
    assert!(app.root_path.join("first").exists());
    assert!(app.root_path.join("second").exists());
}
#[test]
fn replacement_during_review_aborts_even_after_correct_typing() {
    let (_tmp, mut app) = fixture();
    if !removal::detect_trash_backend().is_available() {
        return;
    }
    prompt(&mut app);
    let file = app.root_path.join("first");
    fs::rename(&file, app.root_path.join("moved")).unwrap();
    fs::write(&file, b"wxyz").unwrap();
    for ch in "TRASH".chars() {
        key(&mut app, KeyCode::Char(ch));
    }
    key(&mut app, KeyCode::Enter);
    assert!(app.trash.running.is_none());
    assert!(app.trash.message.contains("Cancelled"));
    assert_eq!(fs::read(file).unwrap(), b"wxyz");
}
#[test]
fn unsafe_paths_and_missing_survivors_are_blocked() {
    let (_tmp, app) = fixture();
    let first = app.root_path.join("first");
    let second = app.root_path.join("second");
    let mut review = Review {
        target: Target {
            path: first.clone(),
            bytes: 4,
            is_dir: false,
            hidden: false,
        },
        stamp: Stamp::at(&first).unwrap(),
        survivor: Some(CopyFile {
            path: second.clone(),
            stamp: Stamp::at(&second).unwrap(),
        }),
    };
    assert!(review.checked(&first).is_err());
    fs::rename(&second, app.root_path.join("another")).unwrap();
    assert!(review.checked(&app.root_path).is_err());
    review.survivor = None;
    std::os::unix::fs::symlink(&first, &second).unwrap();
    review.target.path = second;
    assert!(review.checked(&app.root_path).is_err());
    assert!(first.exists());
}
