use super::*;
use disktree_scanner::{
    ActiveStorageMode, Freshness, NodeFlags, NodeKind, ScanOptions, TreeArena,
};
use ratatui::{Terminal, backend::TestBackend};
fn fixture() -> App {
    let mut tree = TreeArena::new(PathBuf::from("/demo"), "demo");
    for (name, size) in [("one", 20), ("two", 10)] {
        tree.add_child(
            tree.root(),
            name,
            NodeKind::File,
            size,
            size,
            1,
            NodeFlags::new(NodeKind::File),
        );
    }
    tree.finish_building();
    tree.aggregate(true, true);
    let mut app = App::new(
        tree.root_path().to_path_buf(),
        ScanOptions::default(),
        ActiveStorageMode::InMemory,
        None,
        None,
    );
    app.arena = Some(tree.into());
    app.freshness = Some(Freshness::Live { scanned_at: 1 });
    app.revalidating = false;
    app
}
fn key(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}
fn palette(app: &mut App) {
    app.handle_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL));
}
fn paint(app: &mut App) {
    let mut term = Terminal::new(TestBackend::new(120, 36)).unwrap();
    term.draw(|frame| app.draw(frame)).unwrap();
}
fn click(app: &mut App, action: Action) {
    let (rect, _) = *app
        .ui
        .actions
        .borrow()
        .iter()
        .find(|(_, a)| *a == action)
        .unwrap();
    app.route_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        },
        &mut false,
    );
}
#[test]
fn palette_search_and_cancel_preserve_selection() {
    let mut app = fixture();
    app.selected = 1;
    palette(&mut app);
    for ch in "insights".chars() {
        key(&mut app, KeyCode::Char(ch));
    }
    paint(&mut app);
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.mode, InputMode::Insights);
    palette(&mut app);
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.mode, InputMode::Insights);
    key(&mut app, KeyCode::F(3));
    assert!(app.fullscreen);
    assert_eq!(app.selected, 1);
}
#[test]
fn click_tabs_select_and_reveal_without_marking() {
    let mut app = fixture();
    paint(&mut app);
    click(&mut app, Action::Command(Command::Insights));
    paint(&mut app);
    click(&mut app, Action::Row(1));
    assert_eq!(app.insights.row, 1);
    paint(&mut app);
    click(&mut app, Action::Row(1));
    assert_eq!(app.mode, InputMode::Normal);
    assert_eq!(app.selected, 1);
    assert!(app.marks.is_empty());
}
#[test]
fn settings_can_be_discarded_or_applied_without_saving() {
    let mut app = fixture();
    paint(&mut app);
    click(&mut app, Action::Command(Command::Settings));
    paint(&mut app);
    click(&mut app, Action::Option(1));
    key(&mut app, KeyCode::Esc);
    assert!(app.ui.settings.nav);
    key(&mut app, KeyCode::Char(','));
    key(&mut app, KeyCode::Down);
    key(&mut app, KeyCode::Right);
    key(&mut app, KeyCode::Enter);
    assert!(!app.ui.settings.nav);
    paint(&mut app);
    assert!(app.ui.actions.borrow().is_empty());
    palette(&mut app);
    paint(&mut app);
    assert!(!app.ui.actions.borrow().is_empty());
}
#[test]
fn overlays_intercept_destructive_keys_and_trash_excludes_overlays() {
    let mut app = fixture();
    palette(&mut app);
    key(&mut app, KeyCode::Delete);
    key(&mut app, KeyCode::Char('X'));
    assert_eq!(app.mode, InputMode::Normal);
    key(&mut app, KeyCode::Esc);
    app.mode = InputMode::Trash;
    paint(&mut app);
    assert!(app.ui.actions.borrow().is_empty());
    assert!(
        app.interface_key(KeyEvent::new(
            KeyCode::Char('p'),
            KeyModifiers::CONTROL
        ))
        .is_continue()
    );
}
#[test]
fn resize_while_using_menus() {
    let mut app = fixture();
    for cmd in [Command::Palette, Command::Settings] {
        app.execute_command(cmd);
        for (w, h) in [(10, 4), (38, 12), (54, 14), (80, 20), (120, 36)] {
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
            term.draw(|f| app.draw(f)).unwrap();
            for (r, _) in app.ui.actions.borrow().iter() {
                assert!(r.right() <= w && r.bottom() <= h);
            }
        }
    }
}
