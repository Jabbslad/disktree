//! Shared navigation and overlays. Trash review never routes events here.
mod menu;
#[cfg(test)]
mod tests;
use super::{
    App, Frame, InputMode, KeyCode, KeyEvent, KeyModifiers, Rect, SortBy,
    commands::Command, navbar, settings::Settings, theme::Theme,
};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use std::{
    cell::RefCell,
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Command(Command),
    Row(usize),
    Group(usize),
    Key(KeyCode),
    Option(usize),
}
#[derive(Default)]
enum Overlay {
    #[default]
    Closed,
    Palette {
        query: String,
    },
    Settings {
        draft: Settings,
        message: String,
    },
}
#[derive(Default)]
pub(super) struct Interface {
    pub(super) settings: Settings,
    overlay: Overlay,
    cursor: usize,
    actions: RefCell<Vec<(Rect, Action)>>,
    hover: Option<Action>,
    previous: Option<(Instant, usize, u16, u16)>,
}
impl Interface {
    pub(super) fn hit(&self, area: Rect, action: Action) {
        self.actions.borrow_mut().push((area, action));
    }
    pub(super) fn hovered(&self, action: Action) -> bool {
        self.hover == Some(action)
    }
    pub(super) fn arrows(&self, x: u16, y: u16, width: u16) {
        let half = width / 2;
        self.hit(Rect::new(x, y, half, 1), Action::Key(KeyCode::Left));
        self.hit(
            Rect::new(x + half, y, width - half, 1),
            Action::Key(KeyCode::Right),
        );
    }
    pub(super) const fn reset_pointer(&mut self) {
        self.previous = None;
        self.hover = None;
    }
    fn open(&mut self, overlay: Overlay) {
        self.overlay = overlay;
        self.cursor = 0;
        self.reset_pointer();
    }
}
impl App {
    pub(super) fn mouse_row(
        &self,
        buf: &mut ratatui::buffer::Buffer,
        rect: Rect,
        index: usize,
    ) {
        let action = Action::Row(index);
        self.ui.hit(rect, action);
        if self.ui.hovered(action) {
            super::explorer::fill(buf, rect, self.palette.line);
        }
    }
    pub(super) fn init_interface(&mut self) {
        match Settings::load() {
            Ok(s) => {
                self.set_preferences(s);
                self.split = s.startup != 2;
                self.fullscreen = s.startup == 1;
                self.map_focus = self.fullscreen;
                self.sort_by = [
                    SortBy::Size,
                    SortBy::Files,
                    SortBy::Modified,
                    SortBy::Name,
                ][s.sort];
            }
            Err(e) => {
                self.status_message = Some(format!("Settings not loaded: {e}"));
            }
        }
    }
    fn set_preferences(&mut self, s: Settings) {
        self.ui.settings = s;
        self.use_mint = s.mint;
        self.palette = if s.mint { Theme::mint() } else { Theme::load() };
        self.pointer = super::pointer::Pointer::default();
    }
    const fn active_view(&self) -> Command {
        match self.mode {
            InputMode::Insights => Command::Insights,
            InputMode::Changes => Command::Changes,
            InputMode::Duplicates => Command::Duplicates,
            InputMode::Advisor => Command::Advisor,
            _ if !self.split => Command::Table,
            _ if self.fullscreen => Command::Mosaic,
            _ => Command::Explorer,
        }
    }
    pub(super) fn draw_interface(&mut self, frame: &mut Frame<'_>) {
        self.ui.actions.get_mut().clear();
        self.draw_content(frame);
        if matches!(
            self.mode,
            InputMode::Trash | InputMode::Help | InputMode::Filter
        ) {
            return;
        }
        let area = frame.area();
        if self.ui.settings.nav && area.height >= 10 && area.width >= 32 {
            let y = u16::from(self.active_view() != Command::Table);
            let buttons = navbar::draw(
                frame.buffer_mut(),
                area.width,
                y,
                self.palette,
                self.active_view(),
            );
            for (r, cmd) in buttons {
                let action = Action::Command(cmd);
                if self.ui.hovered(action) && cmd != self.active_view() {
                    frame.buffer_mut().set_style(
                        r,
                        super::Style::default()
                            .bg(self.palette.line)
                            .fg(self.palette.fg),
                    );
                }
                self.ui.hit(r, action);
            }
        }
        if !matches!(self.ui.overlay, Overlay::Closed) {
            self.ui.actions.get_mut().clear();
            self.draw_menu(frame);
        }
    }
    pub(super) fn interface_key(
        &mut self,
        key: KeyEvent,
    ) -> std::ops::ControlFlow<Option<PathBuf>> {
        use std::ops::ControlFlow::{Break, Continue};
        if matches!(
            self.mode,
            InputMode::Trash | InputMode::Help | InputMode::Filter
        ) {
            return Continue(());
        }
        if !matches!(self.ui.overlay, Overlay::Closed) {
            let close = key.modifiers.contains(KeyModifiers::CONTROL)
                && key.code == KeyCode::Char('p');
            return Break(self.menu_key(if close {
                KeyCode::Esc
            } else {
                key.code
            }));
        }
        let cmd = match key.code {
            KeyCode::Char('p')
                if key.modifiers.contains(KeyModifiers::CONTROL) =>
            {
                Command::Palette
            }
            KeyCode::Char(',') => Command::Settings,
            KeyCode::F(2) => Command::Explorer,
            KeyCode::F(3) => Command::Mosaic,
            KeyCode::F(4) => Command::Insights,
            KeyCode::F(5) => Command::Changes,
            KeyCode::F(6) => Command::Duplicates,
            KeyCode::F(7) => Command::Advisor,
            _ => return Continue(()),
        };
        Break(self.execute_command(cmd))
    }
    fn execute_command(&mut self, cmd: Command) -> Option<PathBuf> {
        self.pointer = super::pointer::Pointer::default();
        self.ui.open(Overlay::Closed);
        if cmd == self.active_view() {
            return None;
        }
        match cmd {
            Command::Palette => {
                self.ui.open(Overlay::Palette {
                    query: String::new(),
                });
                return None;
            }
            Command::Settings => {
                let mut draft = self.ui.settings;
                draft.mint = self.use_mint;
                self.ui.open(Overlay::Settings {
                    draft,
                    message: String::new(),
                });
                return None;
            }
            Command::Theme => {
                let mut settings = self.ui.settings;
                settings.mint = !self.use_mint;
                self.set_preferences(settings);
                return None;
            }
            _ => {}
        }
        // A direct tab switch abandons secondary views and cancels their jobs.
        self.mode = InputMode::Normal;
        self.advisor = super::advisor::Advisor::default();
        self.duplicates = super::duplicates::Duplicates::default();
        self.changes = super::changes::Changes::default();
        let code = match cmd {
            Command::Explorer | Command::Mosaic | Command::Table => {
                self.split = cmd != Command::Table;
                self.fullscreen = cmd == Command::Mosaic;
                self.map_focus = self.fullscreen;
                return None;
            }
            Command::Insights => KeyCode::Char('i'),
            Command::Changes => KeyCode::Char('d'),
            Command::Duplicates => KeyCode::Char('u'),
            Command::Advisor => KeyCode::Char('c'),
            Command::Help => KeyCode::Char('?'),
            Command::Filter => KeyCode::Char('/'),
            Command::Refresh => KeyCode::Char('r'),
            Command::Hidden => KeyCode::Char('H'),
            Command::Apparent => KeyCode::Char('a'),
            Command::Sort => KeyCode::Char('s'),
            Command::Back | Command::Forward => {
                return self.travel(cmd == Command::Back);
            }
            Command::Focus => {
                self.split = true;
                self.fullscreen = false;
                self.map_focus = !self.map_focus;
                return None;
            }
            Command::Theme | Command::Settings | Command::Palette => {
                return None;
            }
        };
        self.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
    }
    pub(super) fn route_mouse(
        &mut self,
        mouse: MouseEvent,
        dirty: &mut bool,
    ) -> Option<PathBuf> {
        if self.mode == InputMode::Trash {
            return None;
        }
        let point = (mouse.column, mouse.row).into();
        let hit = self
            .ui
            .actions
            .borrow()
            .iter()
            .rev()
            .find(|(rect, _)| rect.contains(point))
            .map(|&(r, a)| (r, a));
        let overlay = !matches!(self.ui.overlay, Overlay::Closed);
        if mouse.kind == MouseEventKind::Moved {
            if !self.ui.settings.hover {
                return None;
            }
            let action = hit.map(|(_, action)| action);
            *dirty |= action != self.ui.hover;
            self.ui.hover = action;
            if !overlay && self.mode == InputMode::Normal {
                self.mouse(mouse, dirty);
            }
            return None;
        }
        if !matches!(
            mouse.kind,
            MouseEventKind::Down(_)
                | MouseEventKind::ScrollUp
                | MouseEventKind::ScrollDown
        ) {
            return None;
        }
        *dirty = true;
        self.ui.hover = None;
        if mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && let Some((rect, action)) = hit
        {
            let prev = self.ui.previous.take();
            self.pointer = super::pointer::Pointer::default();
            match action {
                Action::Command(cmd) => return self.execute_command(cmd),
                Action::Option(i) => {
                    self.ui.cursor = i;
                    let back = mouse.column >= rect.right() - 18
                        && mouse.column < rect.right() - 9;
                    return self.menu_key(if back {
                        KeyCode::Left
                    } else {
                        KeyCode::Right
                    });
                }
                Action::Group(i) => {
                    self.advisor.group = i;
                    self.advisor.row = 0;
                    return None;
                }
                Action::Key(code) => {
                    return self
                        .handle_key(KeyEvent::new(code, KeyModifiers::NONE));
                }
                Action::Row(i) => {
                    match self.mode {
                        InputMode::Advisor => self.advisor.row = i,
                        InputMode::Duplicates => self.duplicates.row = i,
                        InputMode::Insights => self.insights.row = i,
                        InputMode::Changes => self.changes.selected = i,
                        _ => return None,
                    }
                    let ms = self.ui.settings.double_ms;
                    if ms > 0
                        && prev.is_some_and(|(time, row, x, y)| {
                            row == i
                                && (x, y) == (mouse.column, mouse.row)
                                && time.elapsed()
                                    <= Duration::from_millis(u64::from(ms))
                        })
                    {
                        return self.handle_key(KeyEvent::new(
                            KeyCode::Enter,
                            KeyModifiers::NONE,
                        ));
                    }
                    self.ui.previous =
                        Some((Instant::now(), i, mouse.column, mouse.row));
                    return None;
                }
            }
        }
        self.ui.previous = None;
        let code = if overlay || self.mode != InputMode::Normal {
            match mouse.kind {
                MouseEventKind::Down(MouseButton::Right) => KeyCode::Esc,
                MouseEventKind::ScrollUp => KeyCode::Up,
                MouseEventKind::ScrollDown => KeyCode::Down,
                _ => return None,
            }
        } else {
            if mouse.kind == MouseEventKind::Down(MouseButton::Left)
                && let Some((_, path)) =
                    self.hits.crumbs.iter().find(|(r, _)| r.contains(point))
            {
                self.pointer = super::pointer::Pointer::default();
                return self.visit(path.clone());
            }
            self.mouse(mouse, dirty)?
        };
        self.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
    }
}
