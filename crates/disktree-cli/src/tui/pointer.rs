//! Hover is visual only: moving the pointer must not change what Space marks.
use super::{App, KeyCode, MouseButton, MouseEventKind};
use crossterm::event::MouseEvent;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct Pointer {
    pub(super) hover: Option<usize>,
    previous: Option<(Instant, PathBuf, u16, u16)>,
}

impl App {
    pub(super) fn mouse(
        &mut self,
        mouse: MouseEvent,
        dirty: &mut bool,
    ) -> Option<KeyCode> {
        let point = (mouse.column, mouse.row).into();
        let tile = self
            .hits
            .tiles
            .iter()
            .find(|(rect, _)| rect.contains(point));
        let hit = tile
            .or_else(|| {
                self.hits.rows.iter().find(|(rect, _)| rect.contains(point))
            })
            .map(|&(_, i)| i);
        match mouse.kind {
            MouseEventKind::Moved => {
                *dirty |= self.pointer.hover != hit;
                self.pointer.hover = hit;
                None
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let prev = self.pointer.previous.take();
                let i = hit?;
                let tree = self.arena.as_ref()?;
                let path = tree.path_of(*self.visible_children().get(i)?);
                self.selected = i;
                self.map_focus = tile.is_some();
                self.pointer.hover = None;
                *dirty = true;
                let interval = self.ui.settings.double_ms;
                if interval > 0
                    && prev.is_some_and(|(time, p, x, y)| {
                        time.elapsed()
                            <= Duration::from_millis(u64::from(interval))
                            && (x, y) == (mouse.column, mouse.row)
                            && p == path
                    })
                {
                    return Some(KeyCode::Enter);
                }
                self.pointer.previous =
                    Some((Instant::now(), path, mouse.column, mouse.row));
                None
            }
            kind => {
                let key = match kind {
                    MouseEventKind::ScrollDown => KeyCode::Char('j'),
                    MouseEventKind::ScrollUp => KeyCode::Char('k'),
                    MouseEventKind::Down(MouseButton::Right) => {
                        KeyCode::Backspace
                    }
                    _ => return None,
                };
                self.pointer = Pointer::default();
                Some(key)
            }
        }
    }
}
