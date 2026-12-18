//! Terminal-cell Explorer. Both panes use indices in `visible_children`.
#![allow(
    clippy::many_single_char_names,
    reason = "Cell coordinates use x, y, w and h"
)]
use super::{App, Color, Frame, InputMode, Rect, Style, human_bytes};
use disktree_core::treemap::{Rect as Canvas, squarify};
use ratatui::buffer::Buffer;

use super::{Targets, nested, theme::Theme};

fn text(buf: &mut Buffer, x: u16, y: u16, w: u16, s: &str, c: Color) {
    // Filenames can contain control characters, including terminal escapes.
    let safe = s.replace(char::is_control, "?");
    buf.set_stringn(x, y, safe, usize::from(w), Style::default().fg(c));
}
fn fill(buf: &mut Buffer, r: Rect, c: Color) {
    buf.set_style(r, Style::default().bg(c));
}

pub(super) fn draw(app: &App, frame: &mut Frame<'_>) -> Targets {
    let Theme {
        bg,
        fg,
        dim,
        line,
        mint,
        colors,
    } = app.palette;
    let area = frame.area();
    let buf = frame.buffer_mut();
    let mut hits = Targets::default();
    fill(buf, area, bg);
    let (w, h) = (area.width, area.height);
    if w < 32 || h < 10 {
        text(buf, 0, 0, w, "Resize to 32×10 · q quit", mint);
        return hits;
    }
    let split = !app.fullscreen && w >= 78 && h >= 18;
    let left = if split { (w / 5) * 2 - 4 } else { w - 4 };
    let end = if split { h - 10 } else { h - 3 };
    let state = if app.revalidating || !app.updating_paths.is_empty() {
        "● Scanning"
    } else if app.fullscreen {
        "◆ Map"
    } else {
        "◆ Explorer"
    };
    text(buf, 2, 0, 13, "disktree-cli", mint);
    text(
        buf,
        16,
        0,
        w - 30,
        &app.current_path.display().to_string(),
        fg,
    );
    text(buf, w - 12, 0, 11, state, mint);
    if let Some(space) = app.space {
        let used = space.used().saturating_sub(space.purgeable());
        let label =
            format!("{} / {}", human_bytes(used), human_bytes(space.total));
        text(buf, 2, 2, 24, &label, fg);
        if w >= 55 {
            let bar = w - 46;
            let n = (f64::from(bar) * used as f64 / space.total.max(1) as f64)
                .round() as u16;
            fill(buf, Rect::new(26, 2, bar, 1), line);
            fill(buf, Rect::new(26, 2, n.min(bar), 1), mint);
            text(
                buf,
                w - 18,
                2,
                17,
                &format!("{} avail", human_bytes(space.headline().0)),
                dim,
            );
        }
    }
    let kids = app.visible_children();
    let title = if app.mode == InputMode::Filter || !app.filter_text.is_empty()
    {
        format!("/ {}_", app.filter_text)
    } else {
        format!("ENTRIES  {}   ↓ {}", kids.len(), app.sort_by.label())
    };
    text(
        buf,
        2,
        4,
        left,
        &title,
        if app.map_focus { dim } else { mint },
    );
    let keys = if w >= 78 {
        "Tab focus  ↑↓←→ move  Enter open  h back  f map  t theme  / find  ? help  q"
    } else {
        "↑↓ move  Enter open  ?  q quit"
    };
    text(buf, 2, h - 1, w - 2, keys, mint);
    let status = app.status_message.clone().unwrap_or_else(|| {
        format!(
            "{} marked · {} read errors · {} dirs walked",
            app.marks.len(),
            app.stats.errors,
            app.stats.walked_dirs
        )
    });
    text(buf, 2, h - 2, w - 4, &status, dim);
    let Some(tree) = &app.arena else {
        text(buf, 2, 6, w - 4, "Scanning filesystem…", mint);
        return hits;
    };
    let Some(&id) = kids.get(app.selected) else {
        text(buf, 2, 6, w - 4, "No visible entries", dim);
        return hits;
    };
    let metric = app.active_metric();
    let size = |i: usize| tree.node(kids[i]).value(metric);
    let largest = kids
        .iter()
        .map(|&k| tree.node(k).value(metric))
        .max()
        .unwrap_or(0)
        .max(1);
    let rows = usize::from(end - 6);
    let step = if rows >= kids.len().saturating_mul(2).saturating_sub(1) {
        2
    } else {
        1
    };
    let count = if app.fullscreen {
        0
    } else {
        rows.div_ceil(step)
    };
    let start = app
        .selected
        .saturating_sub(count / 2)
        .min(kids.len().saturating_sub(count));
    for (i, &k) in kids.iter().enumerate().skip(start).take(count) {
        let y = 6 + ((i - start) * step) as u16;
        let r = Rect::new(2, y, left, 1);
        hits.rows.push((r, i));
        let color = colors[i % 8].0;
        if i == app.selected {
            fill(buf, r, colors[0].1);
            text(buf, 2, y, 1, "›", mint);
        } else if app.pointer.hover == Some(i) {
            fill(buf, r, line);
        }
        let marked = app.marks.contains(&tree.path_of(k));
        text(buf, 4, y, 1, if marked { "*" } else { "■" }, color);
        let node = tree.node(k);
        let name =
            format!("{}{}", tree.name(k), if node.is_dir() { "/" } else { "" });
        let bar = (left / 4).min(13);
        text(
            buf,
            6,
            y,
            left - bar - 16,
            &name,
            if node.read_error() {
                Color::Red
            } else if i == app.selected {
                mint
            } else {
                fg
            },
        );
        text(
            buf,
            left - bar - 9,
            y,
            10,
            &format!("{:>10}", human_bytes(size(i))),
            fg,
        );
        let len =
            (size(i) as f64 / largest as f64 * f64::from(bar)).ceil() as usize;
        text(buf, left - bar + 2, y, bar, &"━".repeat(len), color);
    }
    if !split && !app.fullscreen {
        return hits;
    }
    let x = if app.fullscreen { 2 } else { left + 5 };
    let width = w - x - 2;
    let height = end - 6;
    if split {
        text(
            buf,
            x,
            4,
            width,
            if app.map_focus {
                "◆ SPACE BY ENTRY"
            } else {
                "SPACE BY ENTRY"
            },
            if app.map_focus { mint } else { dim },
        );
    } else {
        text(buf, 2, h - 2, w - 4, &" ".repeat(usize::from(w - 4)), dim);
        text(
            buf,
            2,
            h - 2,
            w - 4,
            &format!(
                "{}  ·  {}",
                human_bytes(size(app.selected)),
                tree.name(id)
            ),
            mint,
        );
    }
    // Bound the mosaic's density and keep the selected entry out of Other.
    let limit = (usize::from(width) * usize::from(height) / 48).clamp(3, 40);
    let mut order: Vec<_> = (0..kids.len()).collect();
    let key = |&i: &usize| (i != app.selected, std::cmp::Reverse(size(i)), i);
    if order.len() > limit {
        order.select_nth_unstable_by_key(limit, key);
    }
    let rest = order
        .iter()
        .skip(limit)
        .map(|&i| size(i) as f64)
        .sum::<f64>();
    order.truncate(limit);
    // Keep equal-sized tiles stable when selection moves.
    order.sort_unstable();
    let mut weights: Vec<_> = order.iter().map(|&i| size(i) as f64).collect();
    if rest > 0.0 {
        weights.push(rest);
    }
    let total = weights.iter().sum::<f64>();
    if total == 0. {
        text(buf, x, 6, width, "No bytes to map", dim);
    }
    // A typical glyph is twice as tall as it is wide. Snap shared edges, not widths.
    let canvas = Canvas::new(0., 0., f32::from(width), f32::from(height) * 2.);
    for (j, tile) in squarify(&weights, canvas).iter().enumerate() {
        let l = tile.x.round() as u16;
        let top = (tile.y / 2.).round() as u16;
        let tw = (tile.right().round() as u16).min(width).saturating_sub(l);
        let th = ((tile.bottom() / 2.).round() as u16)
            .min(height)
            .saturating_sub(top);
        if tw == 0 || th == 0 {
            continue;
        }
        let r = Rect::new(x + l, 6 + top, tw, th);
        let index = order.get(j).copied();
        let selected = index == Some(app.selected);
        let hue = colors[index.unwrap_or(7) % 8].0;
        let hovered = index.is_some() && index == app.pointer.hover;
        let strength = if selected {
            68
        } else if hovered {
            38
        } else {
            18
        };
        let surface = app.palette.tint(hue, strength);
        let color = app.palette.ink(surface, if selected { bg } else { hue });
        let detail = app.palette.ink(surface, if selected { bg } else { fg });
        fill(buf, r, surface);
        let name = if let Some(i) = index {
            hits.tiles.push((r, i));
            tree.name(kids[i])
        } else {
            "Other"
        };
        let pad = u16::from(r.width > 9) + 1;
        let room = r.width.saturating_sub(pad + 1);
        if room < 3 {
            continue;
        }
        let y = r.y + u16::from(r.height >= 4);
        let marker = if selected && room >= 9 { 2 } else { 0 };
        if marker > 0 {
            text(buf, r.x + pad, y, 1, "◆", color);
        }
        text(buf, r.x + pad + marker, y, room - marker, name, color);
        let size_label = human_bytes(weights[j] as u64);
        let share = format!("{:.1}%", weights[j] * 100. / total);
        let inline = usize::from(room) >= size_label.len() + share.len() + 3;
        if r.height >= 2 && usize::from(room) >= size_label.len() {
            text(buf, r.x + pad, y + 1, room, &size_label, detail);
            if inline {
                text(
                    buf,
                    r.right() - pad - share.len() as u16,
                    y + 1,
                    share.len() as u16,
                    &share,
                    detail,
                );
            }
        }
        // Child tiles share every edge, including the parent's outer edges.
        // Only the header is reserved; the rest represents the child's share.
        if r.height >= 8
            && r.width >= 15
            && let Some(i) = index
            && tree.node(kids[i]).is_dir()
        {
            let interior = Rect::new(r.x, r.y + 4, r.width, r.height - 4);
            let children = nested::children(app, kids[i], interior);
            if !children.is_empty() {
                for (rank, (child, label)) in children.into_iter().enumerate() {
                    let tones = if selected {
                        [42, 55, 33, 49, 38, 59, 45]
                    } else if hovered {
                        [27, 43, 21, 34, 25, 40, 30]
                    } else {
                        [10, 26, 15, 32, 12, 23, 17]
                    };
                    let shade =
                        app.palette.tint(hue, tones[rank % tones.len()]);
                    fill(buf, child, shade);
                    if child.width >= 6 {
                        let inset = 1 + u16::from(child.width >= 13);
                        text(
                            buf,
                            child.x + inset,
                            child.y + u16::from(child.height >= 3),
                            child.width - inset - 1,
                            &label,
                            app.palette.ink(shade, fg),
                        );
                    }
                }
                continue;
            }
        }
        if !inline && r.height >= 6 && usize::from(room) >= share.len() {
            text(buf, r.x + pad, r.bottom() - 2, room, &share, color);
        }
    }
    if app.fullscreen {
        return hits;
    }
    text(
        buf,
        2,
        end + 1,
        w - 4,
        &"─".repeat(usize::from(w - 4)),
        line,
    );
    text(buf, 2, end + 2, left, tree.name(id), mint);
    let node = tree.node(id);
    text(
        buf,
        2,
        end + 4,
        left,
        &format!("{} · {} files", human_bytes(size(app.selected)), node.files),
        fg,
    );
    text(
        buf,
        2,
        end + 5,
        left,
        &format!("{} folders", node.dirs),
        dim,
    );
    if node.is_dir() {
        text(buf, x, end + 2, width, "LARGEST CHILDREN", dim);
        let mut sub: Vec<_> = tree
            .children(id)
            .filter(|&k| app.options.include_hidden || !tree.node(k).hidden())
            .collect();
        let by_size = |&k: &_| std::cmp::Reverse(tree.node(k).value(metric));
        if sub.len() > 4 {
            sub.select_nth_unstable_by_key(4, by_size);
            sub.truncate(4);
        }
        sub.sort_unstable_by_key(by_size);
        let col = width / 4;
        for (i, &k) in sub.iter().enumerate() {
            let pos = x + i as u16 * col;
            text(buf, pos, end + 4, col - 1, tree.name(k), fg);
            text(
                buf,
                pos,
                end + 5,
                col - 1,
                &human_bytes(tree.node(k).value(metric)),
                mint,
            );
        }
    }
    hits
}
