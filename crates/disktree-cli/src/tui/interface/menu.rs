use super::super::{
    commands,
    explorer::{fill, text},
};
use super::{Action, App, Frame, KeyCode, Overlay, PathBuf, Rect, Settings};
use ratatui::{
    style::Style,
    widgets::{Block, Borders, Clear},
};

const OPTIONS: [&str; 6] = [
    "Colour theme",
    "Navigation bar",
    "Mouse hover",
    "Double-click",
    "Startup view",
    "Startup sort",
];
const TIMES: [u16; 4] = [0, 250, 450, 650];
fn change(s: &mut Settings, i: usize, back: bool) {
    let next =
        |n: usize, len: usize| (n + if back { len - 1 } else { 1 }) % len;
    match i {
        0 => s.mint = !s.mint,
        1 => s.nav = !s.nav,
        2 => s.hover = !s.hover,
        3 => {
            let pos = TIMES.iter().position(|&n| n == s.double_ms).unwrap_or(2);
            s.double_ms = TIMES[next(pos, TIMES.len())];
        }
        4 => s.startup = next(s.startup, 3),
        5 => s.sort = next(s.sort, 4),
        _ => {}
    }
}
fn values(s: Settings) -> [String; 6] {
    let toggle = |v| if v { "On".to_owned() } else { "Off".to_owned() };
    [
        if s.mint { "Mint" } else { "Omarchy / auto" }.to_owned(),
        toggle(s.nav),
        toggle(s.hover),
        if s.double_ms == 0 {
            "Off".into()
        } else {
            format!("{} ms", s.double_ms)
        },
        ["Explorer", "Map", "Table"][s.startup].into(),
        ["Size", "Files", "Modified", "Name"][s.sort].into(),
    ]
}
impl App {
    pub(super) fn menu_key(&mut self, code: KeyCode) -> Option<PathBuf> {
        if code == KeyCode::Esc {
            self.ui.open(Overlay::Closed);
            return None;
        }
        let i = self.ui.cursor;
        match &mut self.ui.overlay {
            Overlay::Closed => {}
            Overlay::Palette { query } => match code {
                KeyCode::Enter => {
                    let action = *commands::search(query).get(i)?;
                    return self.execute_command(action);
                }
                KeyCode::Char(ch) if !ch.is_control() && query.len() < 128 => {
                    query.push(ch);
                    self.ui.cursor = 0;
                }
                KeyCode::Backspace => {
                    query.pop();
                    self.ui.cursor = 0;
                }
                KeyCode::Up | KeyCode::BackTab => {
                    self.ui.cursor = i.saturating_sub(1);
                }
                KeyCode::Down | KeyCode::Tab => {
                    self.ui.cursor = (i + 1)
                        .min(commands::search(query).len().saturating_sub(1));
                }
                _ => {}
            },
            Overlay::Settings { draft, message } => match code {
                KeyCode::Enter | KeyCode::Char('s') => {
                    if code == KeyCode::Char('s')
                        && let Err(e) = draft.save()
                    {
                        *message = format!("Save failed: {e}");
                        return None;
                    }
                    let chosen = *draft;
                    self.ui.open(Overlay::Closed);
                    self.set_preferences(chosen);
                    self.status_message=Some(if code==KeyCode::Enter{"Preferences applied to this session"}else{"Preferences saved · startup defaults apply next launch"}.into());
                }
                KeyCode::Up | KeyCode::BackTab | KeyCode::Char('k') => {
                    self.ui.cursor = i.saturating_sub(1);
                }
                KeyCode::Down | KeyCode::Tab | KeyCode::Char('j') => {
                    self.ui.cursor = (i + 1).min(OPTIONS.len() - 1);
                }
                KeyCode::Left | KeyCode::Right | KeyCode::Char(' ') => {
                    change(draft, i, code == KeyCode::Left);
                    message.clear();
                }
                KeyCode::Char('r') => {
                    *draft = Settings::default();
                    message.clear();
                }
                _ => {}
            },
        }
        None
    }
    pub(super) fn draw_menu(&self, frame: &mut Frame<'_>) {
        let area = frame.area();
        let palette = self.palette;
        let width = area.width.min(78);
        let height = area.height.min(17);
        if width < 38 || height < 12 {
            frame.render_widget(Clear, area);
            if !area.is_empty() {
                text(
                    frame.buffer_mut(),
                    0,
                    0,
                    width,
                    "Resize to 38×12 · Esc back",
                    palette.mint,
                );
            }
            return;
        }
        let rect = Rect::new(
            (area.width - width) / 2,
            (area.height - height) / 2,
            width,
            height,
        );
        // Preserve the map behind the overlay, without competing with its text.
        for cell in &mut frame.buffer_mut().content {
            cell.fg = palette.tint(palette.fg, 38);
            cell.bg = palette.tint(cell.bg, 24);
        }
        let surface = palette.tint(palette.mint, 6);
        frame.render_widget(Clear, rect);
        frame.render_widget(
            Block::default()
                .borders(Borders::ALL)
                .border_type(ratatui::widgets::BorderType::Rounded)
                .style(Style::default().bg(surface).fg(palette.mint)),
            rect,
        );
        let buf = frame.buffer_mut();
        let x = rect.x + 2;
        let w = width - 4;
        let top = rect.y + 1;
        let foot = rect.bottom() - 2;
        let cursor = self.ui.cursor;
        let active = |i: usize, action| {
            if i == cursor {
                palette.colors[0].1
            } else if self.ui.hovered(action) {
                palette.line
            } else {
                surface
            }
        };
        match &self.ui.overlay {
            Overlay::Closed => {}
            Overlay::Palette { query } => {
                let matches = commands::search(query);
                text(
                    buf,
                    x,
                    top,
                    w,
                    &format!("◆ COMMANDS  › {query}_"),
                    palette.mint,
                );
                if query.is_empty() && w >= 46 {
                    text(
                        buf,
                        x + 16,
                        top,
                        w - 16,
                        "type to search",
                        palette.dim,
                    );
                }
                let count = usize::from(height - 7);
                let first = cursor
                    .saturating_sub(count / 2)
                    .min(matches.len().saturating_sub(count));
                if matches.is_empty() {
                    text(
                        buf,
                        x,
                        top + 2,
                        w,
                        "No matching commands",
                        palette.dim,
                    );
                }
                for (i, &cmd) in
                    matches.iter().enumerate().skip(first).take(count)
                {
                    let y = top + 2 + (i - first) as u16;
                    let r = Rect::new(x, y, w, 1);
                    let hit = Action::Command(cmd);
                    self.ui.hit(r, hit);
                    fill(buf, r, active(i, hit));
                    text(
                        buf,
                        x,
                        y,
                        15,
                        &format!(
                            "{} {}",
                            if i == cursor { "›" } else { " " },
                            cmd.label()
                        ),
                        if i == cursor {
                            palette.mint
                        } else {
                            palette.fg
                        },
                    );
                    if w >= 55 {
                        text(buf, x + 16, y, w - 29, cmd.hint(), palette.dim);
                    }
                    text(
                        buf,
                        r.right() - 10,
                        y,
                        10,
                        &format!("{:>10}", cmd.shortcut()),
                        palette.fg,
                    );
                }
                if w < 55
                    && let Some(cmd) = matches.get(cursor)
                {
                    text(buf, x, foot - 1, w, cmd.hint(), palette.fg);
                }
                text(
                    buf,
                    x,
                    foot,
                    w,
                    &format!(
                        "↑↓ move   Enter run   Esc back   ·   {} match{}",
                        matches.len(),
                        if matches.len() == 1 { "" } else { "es" }
                    ),
                    palette.dim,
                );
            }
            Overlay::Settings { draft, message } => {
                text(buf, x, top, w, "◆ SETTINGS", palette.mint);
                let start = top + if height >= 14 { 2 } else { 1 };
                for (i, value) in values(*draft).iter().enumerate() {
                    let y = start + i as u16;
                    let r = Rect::new(x, y, w, 1);
                    let hit = Action::Option(i);
                    self.ui.hit(r, hit);
                    fill(buf, r, active(i, hit));
                    let ink = if i == cursor {
                        palette.mint
                    } else {
                        palette.fg
                    };
                    text(
                        buf,
                        x,
                        y,
                        w - 18,
                        &format!(
                            "{} {}",
                            if i == cursor { "›" } else { " " },
                            OPTIONS[i]
                        ),
                        ink,
                    );
                    text(
                        buf,
                        r.right() - 18,
                        y,
                        18,
                        &format!("‹ {value:^14} ›"),
                        ink,
                    );
                }
                if height >= 15 {
                    let hint = match cursor {
                        0 => {
                            "Follow your Omarchy colours or use the built-in Mint theme."
                        }
                        1 => {
                            "Ctrl+P and F2–F7 still work when the navigation bar is hidden."
                        }
                        2 => {
                            "Highlight the item under the pointer without changing selection."
                        }
                        3 => {
                            "Set the interval for opening an item, or disable double-click."
                        }
                        _ => {
                            "Startup defaults take effect next launch after saving."
                        }
                    };
                    text(buf, x, foot - 3, w, hint, palette.dim);
                }
                if message.is_empty() {
                    text(
                        buf,
                        x,
                        foot - 1,
                        w,
                        "←→ change   r reset   Esc cancel",
                        palette.dim,
                    );
                } else {
                    text(buf, x, foot - 1, w, message, palette.colors[4].0);
                }
                let buttons = [
                    ("Enter apply", KeyCode::Enter),
                    ("s save", KeyCode::Char('s')),
                    ("Esc back", KeyCode::Esc),
                ];
                let mut left = x;
                for (label, key) in buttons {
                    let len = label.len() as u16;
                    let hit = Action::Key(key);
                    let r = Rect::new(left, foot, len, 1);
                    self.ui.hit(r, hit);
                    if self.ui.hovered(hit) {
                        fill(buf, r, palette.line);
                    }
                    text(buf, left, foot, len, label, palette.mint);
                    left += len + 3;
                }
            }
        }
    }
}
