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
    app.freshness = Some(disktree_scanner::Freshness::Live { scanned_at: 1 });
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
    if !guard::backend_ok(removal::detect_trash_backend()) {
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
    if !guard::backend_ok(removal::detect_trash_backend()) {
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
fn verification_cannot_authorize_trash_or_reuse_cancelled_answers() {
    let (_tmp, mut app) = fixture();
    let job = Verification::start(pair(&app)).unwrap();
    app.mode = InputMode::Trash;
    app.trash.verifying = Some(job);
    for c in "TRASH".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    key(&mut app, KeyCode::Enter);
    assert!(app.trash.answer.is_empty());
    key(&mut app, KeyCode::Esc);
    assert!(!app.poll_verification());
    assert_eq!(app.mode, InputMode::Normal);
    assert!(app.trash.review.is_none());
    assert!(app.trash.running.is_none());
    assert!(app.root_path.join("first").exists());
}

#[test]
fn forged_match_cannot_reach_the_prompt() {
    let (_tmp, mut app) = fixture();
    fs::write(app.root_path.join("second"), b"abce").unwrap();
    app.mode = InputMode::Trash;
    app.trash.verifying = Some(Verification::start(pair(&app)).unwrap());
    let start = std::time::Instant::now();
    while !app.poll_verification() {
        assert!(start.elapsed().as_secs() < 5);
        std::thread::yield_now();
    }
    assert!(app.trash.review.is_none());
    assert!(app.trash.message.contains("differ"));
    assert!(!app.trash_running());
}

#[test]
fn worker_rejects_replaced_ancestors_and_unsafe_backend() {
    let (_tmp, app) = fixture();
    let mut review = pair(&app);
    let backend = removal::TrashBackend::Gio;
    assert!(review.validate(&review.target, backend).is_ok());
    assert!(
        review
            .validate(&review.target, removal::TrashBackend::XdgHome)
            .is_err()
    );
    let other = tempfile::tempdir().unwrap();
    review.parents[0].1 =
        Stamp::at(&other.path().canonicalize().unwrap()).unwrap();
    assert!(review.validate(&review.target, backend).is_err());
}

fn pair(app: &App) -> Review {
    let first = app.root_path.join("first");
    let second = app.root_path.join("second");
    let mut review = Review {
        parents: Vec::new(),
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
    review.bind(&app.root_path).unwrap();
    review
}

#[test]
fn unsafe_paths_and_missing_survivors_are_blocked() {
    let (_tmp, app) = fixture();
    let first = app.root_path.join("first");
    let second = app.root_path.join("second");
    let mut review = pair(&app);
    assert!(review.checked(&first).is_err());
    fs::rename(&second, app.root_path.join("another")).unwrap();
    assert!(review.checked(&app.root_path).is_err());
    review.survivor = None;
    std::os::unix::fs::symlink(&first, &second).unwrap();
    review.target.path = second;
    assert!(review.checked(&app.root_path).is_err());
    assert!(first.exists());
}
