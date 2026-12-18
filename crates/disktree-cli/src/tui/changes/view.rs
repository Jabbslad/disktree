use super::super::{
    App, Frame, Rect,
    explorer::{fill, text},
    human_age, human_bytes, unix_now,
};

fn signed(delta: i128) -> String {
    let sign = match delta.signum() {
        1 => "+",
        -1 => "−",
        _ => "",
    };
    format!("{sign}{}", human_bytes(delta.unsigned_abs() as u64))
}
fn size(value: Option<u64>) -> String {
    value.map_or_else(|| "—".to_owned(), human_bytes)
}

pub(super) fn draw(app: &App, frame: &mut Frame<'_>) {
    let area = frame.area();
    let buf = frame.buffer_mut();
    let palette = app.palette;
    fill(buf, area, palette.bg);
    let (width, height) = (area.width, area.height);
    if width < 48 || height < 15 {
        if !area.is_empty() {
            text(
                buf,
                0,
                0,
                width,
                "History needs 48×15 · Esc back",
                palette.mint,
            );
        }
        return;
    }
    let panel = &app.changes;
    let room = width - 4;
    text(buf, 2, 0, 17, "◆ SPACE CHANGES", palette.mint);
    text(
        buf,
        20,
        0,
        width - 22,
        &app.current_path.display().to_string(),
        palette.fg,
    );
    let keys = if width >= 85 {
        "s save  R refresh  ← older  → newer  ↑↓ move  Enter open  Esc back"
    } else {
        "s save  R refresh  ←→ history  Esc back"
    };
    text(buf, 2, height - 1, room, keys, palette.mint);
    let note = if panel.message.is_empty() {
        "1 latest   2 ≥24h ago   3 ≥7d ago"
    } else {
        &panel.message
    };
    text(buf, 2, height - 3, room, note, palette.dim);
    let Some(current) = &panel.current else {
        return;
    };
    let metric = if app.options.apparent_size {
        "apparent"
    } else {
        "allocated"
    };
    let hidden = if app.options.include_hidden {
        "incl. hidden"
    } else {
        "excl. hidden"
    };
    let now = unix_now();
    let total = current.total();
    let scan = human_age(now.saturating_sub(current.scanned));
    text(
        buf,
        2,
        2,
        room,
        &format!(
            "{} {metric}  ·  {hidden}  ·  scanned {scan}",
            human_bytes(total)
        ),
        palette.fg,
    );
    let Some(old) = panel.records.get(panel.baseline) else {
        text(
            buf,
            2,
            5,
            room,
            "No saved snapshot for this view.",
            palette.fg,
        );
        text(
            buf,
            2,
            7,
            room,
            "Press s to save a local baseline.",
            palette.mint,
        );
        text(
            buf,
            2,
            8,
            room,
            "Later, refresh with R to compare.",
            palette.dim,
        );
        text(
            buf,
            2,
            10,
            room,
            "Folder names and sizes only · no file contents",
            palette.dim,
        );
        return;
    };
    let previous = old.total();
    let delta = i128::from(total) - i128::from(previous);
    let ink = |change: i128| match change.signum() {
        1 => palette.colors[2].0,
        -1 => palette.colors[0].0,
        _ => palette.dim,
    };
    let age = human_age(now.saturating_sub(old.saved));
    app.ui.arrows(2, 4, 18);
    text(
        buf,
        2,
        4,
        room,
        &format!(
            "‹ Snapshot {}/{} ›  ·  saved {age}  ·  {}",
            panel.baseline + 1,
            panel.records.len(),
            human_bytes(previous)
        ),
        palette.fg,
    );
    text(
        buf,
        2,
        5,
        room,
        &format!("Net {}   ·   {} changed", signed(delta), panel.rows.len()),
        ink(delta),
    );
    let wide = width >= 84;
    let radius = if width >= 100 {
        ((width - 76) / 3).min(24)
    } else {
        0
    };
    let label_width = width - if wide { 52 } else { 28 } - radius * 2;
    let axis = 4 + label_width + radius;
    let scale = panel
        .rows
        .first()
        .map_or(1, |row| row.delta().unsigned_abs().max(1));
    if radius > 0 {
        text(buf, axis - 7, 7, 15, "LESS   │   MORE", palette.dim);
    }
    text(buf, 4, 7, label_width, "FOLDER", palette.dim);
    if wide {
        text(buf, width - 47, 7, 11, "     BEFORE", palette.dim);
        text(buf, width - 35, 7, 11, "        NOW", palette.dim);
    }
    text(buf, width - 23, 7, 21, "     CHANGE    STATE", palette.dim);
    if panel.rows.is_empty() {
        text(
            buf,
            2,
            9,
            room,
            "No size changes since this snapshot.",
            palette.dim,
        );
    }
    let count = usize::from(height - 11);
    let first = panel
        .selected
        .saturating_sub(count / 2)
        .min(panel.rows.len().saturating_sub(count));
    for (i, row) in panel.rows.iter().enumerate().skip(first).take(count) {
        let y = 8 + (i - first) as u16;
        app.mouse_row(buf, Rect::new(2, y, room, 1), i);
        let active = panel.selected == i;
        if active {
            fill(buf, Rect::new(2, y, room, 1), palette.colors[0].1);
            text(buf, 2, y, 1, "›", palette.mint);
        }
        let label = if row.name.is_empty() {
            "[files here]"
        } else {
            &row.name
        };
        text(
            buf,
            4,
            y,
            label_width,
            label,
            if active { palette.mint } else { palette.fg },
        );
        if wide {
            text(
                buf,
                width - 47,
                y,
                11,
                &format!("{:>11}", size(row.before)),
                palette.dim,
            );
            text(
                buf,
                width - 35,
                y,
                11,
                &format!("{:>11}", size(row.after)),
                palette.fg,
            );
        }
        let change = row.delta();
        if radius > 0 {
            text(buf, axis, y, 1, "│", palette.dim);
            let length = (change.unsigned_abs() * u128::from(radius - 1))
                .div_ceil(scale) as u16;
            if length > 0 {
                let left = if change < 0 { axis - length } else { axis + 1 };
                text(
                    buf,
                    left,
                    y,
                    length,
                    &"━".repeat(usize::from(length)),
                    ink(change),
                );
            }
        }
        let state = if row.before.is_none() {
            "new"
        } else if row.after.is_none() {
            "gone"
        } else if change > 0 {
            "grew"
        } else {
            "shrank"
        };
        text(
            buf,
            width - 23,
            y,
            21,
            &format!("{:>11}   {state}", signed(change)),
            ink(change),
        );
    }
}
