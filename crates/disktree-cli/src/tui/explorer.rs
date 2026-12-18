//! Soft Mosaic composition. Geometry and entry order are independent of paint.
use super::{
    App, Color, Frame, InputMode, NodeId, Rect, Style, Targets, human_bytes,
    labels, mosaic::Tile, widgets,
};
use ratatui::buffer::Buffer;

pub(super) fn text(
    buf: &mut Buffer,
    x: u16,
    y: u16,
    width: u16,
    label: &str,
    color: Color,
) {
    let safe = labels::fit(label, width);
    buf.set_stringn(
        x,
        y,
        &safe,
        usize::from(width),
        Style::default().fg(color),
    );
}

pub(super) fn fill(buf: &mut Buffer, area: Rect, color: Color) {
    buf.set_style(area, Style::default().bg(color));
}

pub(super) fn draw(app: &App, frame: &mut Frame<'_>) -> Targets {
    let area = frame.area();
    let buf = frame.buffer_mut();
    let palette = app.palette;
    fill(buf, area, palette.bg);
    let (width, height) = (area.width, area.height);
    if width < 32 || height < 10 {
        if !area.is_empty() {
            text(buf, 0, 0, width, "Resize to 32×10 · q quit", palette.mint);
        }
        return Targets::default();
    }
    let mut hits = Targets {
        crumbs: widgets::chrome(app, buf, width, height),
        ..Targets::default()
    };
    let split = !app.fullscreen && width >= 78 && height >= 18;
    let left = if split {
        (width / 5) * 2 - 4
    } else {
        width - 4
    };
    let end = if split { height - 10 } else { height - 3 };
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
        if app.map_focus {
            palette.dim
        } else {
            palette.mint
        },
    );
    let Some(tree) = &app.arena else {
        text(buf, 2, 6, width - 4, "Scanning filesystem…", palette.mint);
        return hits;
    };
    let Some(&id) = kids.get(app.selected) else {
        text(buf, 2, 6, width - 4, "No visible entries", palette.dim);
        return hits;
    };
    if !app.fullscreen {
        rows(app, buf, &kids, Rect::new(2, 6, left, end - 6), &mut hits);
        if !split {
            return hits;
        }
    }
    let x = if app.fullscreen { 2 } else { left + 5 };
    let map = Rect::new(x, 6, width - x - 2, end - 6);
    if split {
        let (heading, ink) = if app.map_focus {
            ("◆ SPACE BY ENTRY", palette.mint)
        } else {
            ("SPACE BY ENTRY", palette.dim)
        };
        text(buf, x, 4, map.width, heading, ink);
        widgets::details(app, buf, id, left, end, x, map.width);
    } else {
        text(
            buf,
            2,
            height - 2,
            width - 4,
            &" ".repeat(usize::from(width - 4)),
            palette.dim,
        );
        text(
            buf,
            2,
            height - 2,
            width - 4,
            &format!(
                "{}  ·  {}",
                human_bytes(tree.node(id).value(app.active_metric())),
                tree.name(id)
            ),
            palette.mint,
        );
    }
    let tiles = app.mosaic.layout(app, &kids, map, app.view.generation());
    if tiles.is_empty() {
        text(buf, x, 6, map.width, "No bytes to map", palette.dim);
    }
    for tile in tiles.iter() {
        let name = if let Some(i) = tile.index {
            hits.tiles.push((tile.rect, i));
            tree.name(kids[i])
        } else {
            "Other"
        };
        paint_tile(app, buf, tile, name);
    }
    hits
}

fn rows(
    app: &App,
    buf: &mut Buffer,
    kids: &[NodeId],
    area: Rect,
    hits: &mut Targets,
) {
    let Some(tree) = &app.arena else {
        return;
    };
    let Some((sizes, largest)) = app.view.sizes() else {
        return;
    };
    let palette = app.palette;
    let height = usize::from(area.height);
    let step = if height >= kids.len().saturating_mul(2).saturating_sub(1) {
        2
    } else {
        1
    };
    let count = height.div_ceil(step);
    let start = app
        .selected
        .saturating_sub(count / 2)
        .min(kids.len().saturating_sub(count));
    let bar = (area.width / 4).min(13);
    for (i, &id) in kids.iter().enumerate().skip(start).take(count) {
        let y = area.y + ((i - start) * step) as u16;
        let rect = Rect::new(area.x, y, area.width, 1);
        hits.rows.push((rect, i));
        let name = tree.name(id);
        let color = palette.colors[labels::slot(name)].0;
        if i == app.selected {
            fill(buf, rect, palette.colors[0].1);
            text(buf, area.x, y, 1, "›", palette.mint);
        } else if app.pointer.hover == Some(i) {
            fill(buf, rect, palette.line);
        }
        let marked =
            !app.marks.is_empty() && app.marks.contains(&tree.path_of(id));
        text(buf, area.x + 2, y, 1, if marked { "*" } else { "■" }, color);
        let node = tree.node(id);
        let ink = if node.read_error() {
            Color::Red
        } else if i == app.selected {
            palette.mint
        } else {
            palette.fg
        };
        let label = if node.is_dir() {
            std::borrow::Cow::Owned(format!("{name}/"))
        } else {
            std::borrow::Cow::Borrowed(name)
        };
        text(buf, area.x + 4, y, area.width - bar - 16, &label, ink);
        text(
            buf,
            area.right() - bar - 11,
            y,
            10,
            &format!("{:>10}", human_bytes(sizes[i])),
            palette.fg,
        );
        let len =
            (sizes[i] as f64 / largest as f64 * f64::from(bar)).ceil() as usize;
        text(buf, area.right() - bar, y, bar, &"━".repeat(len), color);
    }
}

fn paint_tile(app: &App, buf: &mut Buffer, tile: &Tile, name: &str) {
    let palette = app.palette;
    let rect = tile.rect;
    let selected = tile.index == Some(app.selected);
    let hovered = tile.index.is_some() && tile.index == app.pointer.hover;
    let hue = palette.colors[tile.index.map_or(7, |_| labels::slot(name))].0;
    let (strength, tones) = if selected {
        (68, [42, 55, 33, 49, 38, 59, 45])
    } else if hovered {
        (38, [27, 43, 21, 34, 25, 40, 30])
    } else {
        (18, [10, 26, 15, 32, 12, 23, 17])
    };
    let surface = palette.tint(hue, strength);
    fill(buf, rect, surface);
    let pad = u16::from(rect.width > 9) + 1;
    let room = rect.width.saturating_sub(pad + 1);
    if room < 3 {
        return;
    }
    let color = palette.ink(surface, if selected { palette.bg } else { hue });
    let detail =
        palette.ink(surface, if selected { palette.bg } else { palette.fg });
    let y = rect.y + u16::from(rect.height >= 4);
    let marker = if selected && room >= 9 { 2 } else { 0 };
    if marker > 0 {
        text(buf, rect.x + pad, y, 1, "◆", color);
    }
    text(buf, rect.x + pad + marker, y, room - marker, name, color);
    let size = human_bytes(tile.bytes);
    let share = format!("{:.1}%", tile.share);
    let inline = usize::from(room) >= size.len() + share.len() + 3;
    if rect.height >= 2 && usize::from(room) >= size.len() {
        text(buf, rect.x + pad, y + 1, room, &size, detail);
        if inline {
            let len = share.len() as u16;
            text(buf, rect.right() - pad - len, y + 1, len, &share, detail);
        }
    }
    for (rank, (child, label)) in tile.children.iter().enumerate() {
        let shade = palette.tint(hue, tones[rank % tones.len()]);
        fill(buf, *child, shade);
        if child.width >= 6 {
            let inset = 1 + u16::from(child.width >= 13);
            text(
                buf,
                child.x + inset,
                child.y + u16::from(child.height >= 3),
                child.width - inset - 1,
                label,
                palette.ink(shade, palette.fg),
            );
        }
    }
    if tile.children.is_empty()
        && !inline
        && rect.height >= 6
        && usize::from(room) >= share.len()
    {
        text(buf, rect.x + pad, rect.bottom() - 2, room, &share, color);
    }
}
