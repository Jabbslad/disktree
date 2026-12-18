//! Explorer header, volume meter, status and split-view details.
use std::path::{Component, MAIN_SEPARATOR_STR, Path, PathBuf};

use ratatui::buffer::Buffer;

use super::explorer::{fill, text};
use super::{App, Color, NodeId, Rect, Style, human_bytes};

fn breadcrumbs(
    buf: &mut Buffer,
    area: Rect,
    root: &Path,
    current: &Path,
    color: Color,
) -> Vec<(Rect, PathBuf)> {
    let mut hits = Vec::new();
    let mut path = root.to_path_buf();
    let mut cursor = area.x;
    let mut separator = false;
    // The scan root is a single destination, even when it has many parts.
    let mut parts = current
        .strip_prefix(root)
        .unwrap_or_else(|_| Path::new(""))
        .components();
    let mut label = root.as_os_str();
    while cursor < area.right() {
        if separator {
            text(buf, cursor, area.y, 1, MAIN_SEPARATOR_STR, color);
            cursor += 1;
        }
        let safe = label.to_string_lossy().replace(char::is_control, "?");
        // Use the writer's actual end cell: a wide grapheme may not fit
        // even though there's one cell left in the header.
        let (next, _) = buf.set_stringn(
            cursor,
            area.y,
            &safe,
            usize::from(area.right() - cursor),
            Style::default().fg(color),
        );
        if next > cursor {
            hits.push((
                Rect::new(cursor, area.y, next - cursor, 1),
                path.clone(),
            ));
        }
        cursor = next;
        separator = !safe.ends_with(std::path::is_separator);
        if area.right() - cursor <= u16::from(separator) {
            break;
        }
        let Some(Component::Normal(name)) = parts.next() else {
            break;
        };
        path.push(name);
        label = name;
    }
    hits
}

/// The caller checks the minimum terminal size before drawing the chrome.
pub(super) fn chrome(
    app: &App,
    buf: &mut Buffer,
    w: u16,
    h: u16,
) -> Vec<(Rect, PathBuf)> {
    let palette = app.palette;
    let state = if app.revalidating || !app.updating_paths.is_empty() {
        "● Scanning"
    } else if app.fullscreen {
        "◆ Map"
    } else {
        "◆ Explorer"
    };
    text(buf, 2, 0, 13, "disktree-cli", palette.mint);
    let hits = breadcrumbs(
        buf,
        Rect::new(16, 0, w - 30, 1),
        &app.root_path,
        &app.current_path,
        palette.fg,
    );
    text(buf, w - 12, 0, 11, state, palette.mint);
    if let Some(space) = app.space {
        let used = space.used().saturating_sub(space.purgeable());
        let label =
            format!("{} / {}", human_bytes(used), human_bytes(space.total));
        text(buf, 2, 2, 24, &label, palette.fg);
        if w >= 55 {
            let bar = w - 46;
            let n = (f64::from(bar) * used as f64 / space.total.max(1) as f64)
                .round() as u16;
            fill(buf, Rect::new(26, 2, bar, 1), palette.line);
            fill(buf, Rect::new(26, 2, n.min(bar), 1), palette.mint);
            text(
                buf,
                w - 18,
                2,
                17,
                &format!("{} avail", human_bytes(space.headline().0)),
                palette.dim,
            );
        }
    }
    let keys = if w >= 78 {
        concat!(
            "Tab focus  ↑↓←→ move  Enter open  h back  f map  ",
            "t theme  / find  ? help  q"
        )
    } else {
        "↑↓ move  Enter open  ?  q quit"
    };
    text(buf, 2, h - 1, w - 2, keys, palette.mint);
    let summary;
    let status = if let Some(message) = &app.status_message {
        message.as_str()
    } else {
        summary = format!(
            "{} marked · {} read errors · {} dirs walked",
            app.marks.len(),
            app.stats.errors,
            app.stats.walked_dirs
        );
        &summary
    };
    text(buf, 2, h - 2, w - 4, status, palette.dim);
    hits
}

// Keep only the four displayed columns, in scan order for equal sizes.
fn largest_four(
    children: impl Iterator<Item = (NodeId, u64)>,
) -> [Option<(NodeId, u64)>; 4] {
    let mut slots = [None; 4];
    for child in children {
        if let Some(pos) = slots
            .iter()
            .position(|slot| slot.is_none_or(|(_, bytes)| bytes < child.1))
        {
            slots[pos..].rotate_right(1);
            slots[pos] = Some(child);
        }
    }
    slots
}

type TopFour = [Option<(NodeId, u64)>; 4];

// A short history prevents a wheel reversal from rescanning wide folders.
#[derive(Default)]
pub(super) struct Summaries(
    std::cell::RefCell<std::collections::VecDeque<(u64, NodeId, TopFour)>>,
);

impl Summaries {
    fn get(
        &self,
        generation: u64,
        id: NodeId,
        compute: impl FnOnce() -> TopFour,
    ) -> TopFour {
        let mut rows = self.0.borrow_mut();
        if let Some((_, _, top)) = rows
            .iter()
            .find(|(rev, key, _)| *rev == generation && *key == id)
        {
            return *top;
        }
        let top = compute();
        if rows.len() == 32 {
            rows.pop_front();
        }
        rows.push_back((generation, id, top));
        top
    }
}

pub(super) fn details(
    app: &App,
    buf: &mut Buffer,
    id: NodeId,
    left: u16,
    end: u16,
    x: u16,
    width: u16,
) {
    let Some(tree) = &app.arena else { return };
    let palette = app.palette;
    let metric = app.active_metric();
    let rule = x + width - 2;
    text(
        buf,
        2,
        end + 1,
        rule,
        &"─".repeat(usize::from(rule)),
        palette.line,
    );
    text(buf, 2, end + 2, left, tree.name(id), palette.mint);
    let node = tree.node(id);
    text(
        buf,
        2,
        end + 4,
        left,
        &format!("{} · {} files", human_bytes(node.value(metric)), node.files),
        palette.fg,
    );
    text(
        buf,
        2,
        end + 5,
        left,
        &format!("{} folders", node.dirs),
        palette.dim,
    );
    if node.is_dir() {
        text(buf, x, end + 2, width, "LARGEST CHILDREN", palette.dim);
        let top = app.summaries.get(app.view.generation(), id, || {
            largest_four(tree.child_entries(id).filter_map(
                |(child, entry, _)| {
                    if app.options.include_hidden || !entry.hidden() {
                        Some((child, entry.value(metric)))
                    } else {
                        None
                    }
                },
            ))
        });
        let col = width / 4;
        for (i, (child, bytes)) in top.into_iter().flatten().enumerate() {
            let pos = x + i as u16 * col;
            text(buf, pos, end + 4, col - 1, tree.name(child), palette.fg);
            text(
                buf,
                pos,
                end + 5,
                col - 1,
                &human_bytes(bytes),
                palette.mint,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breadcrumb_targets_start_at_scan_root_and_skip_separators() {
        let area = Rect::new(16, 0, 30, 1);
        let mut buf = Buffer::empty(area);
        let root = Path::new("/home/demo");
        let child = root.join("界");
        let current = child.join("a\nb");
        let hits = breadcrumbs(&mut buf, area, root, &current, Color::White);
        assert_eq!(
            hits,
            [
                (Rect::new(16, 0, 10, 1), root.to_path_buf()),
                (Rect::new(27, 0, 2, 1), child),
                (Rect::new(30, 0, 3, 1), current),
            ]
        );
        assert_eq!(buf[(31, 0)].symbol(), "?");
    }

    #[test]
    fn clipping_excludes_unpainted_cells_and_keeps_full_destinations() {
        let root = Path::new("/");
        let child = root.join("a界b");
        let current = child.join("more");
        let area = Rect::new(16, 0, 3, 1);
        let mut buf = Buffer::empty(area);
        assert_eq!(
            breadcrumbs(&mut buf, area, root, &current, Color::White),
            [
                (Rect::new(16, 0, 1, 1), root.to_path_buf()),
                (Rect::new(17, 0, 1, 1), child),
            ]
        );
        assert_eq!(buf[(18, 0)].symbol(), " ");
    }

    #[test]
    fn largest_four_retains_late_winners_and_stable_ties() {
        let entries = (0..100_000).map(|i| (NodeId::dir(i), u64::from(i / 2)));
        assert_eq!(
            largest_four(entries),
            [
                Some((NodeId::dir(99_998), 49_999)),
                Some((NodeId::dir(99_999), 49_999)),
                Some((NodeId::dir(99_996), 49_998)),
                Some((NodeId::dir(99_997), 49_998)),
            ]
        );
        let zero = (NodeId::dir(1), 0);
        assert_eq!(
            largest_four(std::iter::once(zero)),
            [Some(zero), None, None, None]
        );
    }
}
