use super::super::{
    explorer::{fill, text},
    human_bytes,
};
use super::{App, DAY, TABS, TYPES};
use disktree_scanner::Metric;
use ratatui::{Frame, layout::Rect};

pub(super) fn draw(app: &App, frame: &mut Frame<'_>) {
    let area = frame.area();
    let buf = frame.buffer_mut();
    let p = app.palette;
    fill(buf, area, p.bg);
    let (width, height) = (area.width, area.height);
    if width < 48 || height < 16 {
        if !area.is_empty() {
            text(buf, 0, 0, width, "Insights needs 48×16 · Esc back", p.mint);
        }
        return;
    }
    let panel = &app.insights;
    text(buf, 2, 0, 17, "◆ DISK INSIGHTS", p.mint);
    text(
        buf,
        20,
        0,
        width - 22,
        &app.current_path.display().to_string(),
        p.fg,
    );
    text(
        buf,
        2,
        height - 1,
        width - 4,
        if width < 72 {
            "←→ view  ↑↓ move  Enter show  Esc back"
        } else {
            "←→ view   ↑↓ move   Enter reveal   c advisor   d changes   Esc back"
        },
        p.mint,
    );
    let (Some(report), Some(tree)) = (&panel.report, &app.arena) else {
        text(buf, 2, 3, width - 4, "Waiting for a scan…", p.dim);
        return;
    };
    let metric = if report.metric == Metric::Bytes {
        "allocated"
    } else {
        "apparent"
    };
    let status = if panel.busy() {
        "Analysing…"
    } else if app.revalidating || !app.updating_paths.is_empty() {
        "Refreshing…"
    } else {
        "Whole folder"
    };
    let hidden = if report.hidden {
        "incl. hidden"
    } else {
        "excl. hidden"
    };
    let total = human_bytes(report.total);
    let summary = if width >= 84 {
        format!(
            "{total} {metric}  ·  {} files  ·  {status}  ·  {hidden}  ·  {} errors",
            report.files, report.errors
        )
    } else {
        format!("{total} {metric} · {status}")
    };
    text(buf, 2, 2, width - 4, &summary, p.fg);
    let mut groups: Vec<_> = report
        .groups
        .iter()
        .copied()
        .enumerate()
        .filter(|&(_, bytes)| bytes > 0)
        .collect();
    groups.sort_by_key(|&(_, bytes)| std::cmp::Reverse(bytes));
    let color =
        |index: usize| p.colors[[1, 4, 3, 5, 2, 6, 0, 7, 5, 7][index]].0;
    let mut cumulative = 0u64;
    let mut cursor = 2;
    fill(buf, Rect::new(2, 4, width - 4, 1), p.line);
    for &(index, bytes) in &groups {
        cumulative = cumulative.saturating_add(bytes);
        let next = 2
            + (u128::from(cumulative) * u128::from(width - 4)
                / u128::from(report.total.max(1))) as u16;
        if next > cursor {
            fill(buf, Rect::new(cursor, 4, next - cursor, 1), color(index));
        }
        cursor = next;
    }
    let split = width >= 96 && height >= 21;
    let left = if split { 39 } else { width - 4 };
    let count = if split {
        groups.len()
    } else {
        groups.len().min(usize::from((height - 14).min(10)))
    };
    let step = if split && height >= 33 { 2 } else { 1 };
    text(buf, 2, 6, left, "BY TYPE   ·   estimated from names", p.dim);
    for (row, &(index, bytes)) in groups.iter().take(count).enumerate() {
        let y = 7 + row as u16 * step;
        let pct = bytes as f64 / report.total as f64 * 100.;
        text(buf, 2, y, 1, "■", color(index));
        text(buf, 4, y, 14, TYPES[index], p.fg);
        text(buf, 18, y, 11, &format!("{:>11}", human_bytes(bytes)), p.fg);
        text(buf, 30, y, 8, &format!("{pct:>6.1}%"), color(index));
    }
    let summary_y = 8 + count as u16 * step;
    if split && summary_y + 5 < height - 4 {
        text(buf, 2, summary_y, left, "VIEWS   ·   totals overlap", p.dim);
        for (i, label) in TABS.iter().enumerate() {
            let y = summary_y + 1 + i as u16;
            let action = crate::tui::interface::Action::Key(
                crate::tui::KeyCode::Char(char::from(b'1' + i as u8)),
            );
            app.ui.hit(Rect::new(2, y, 35, 1), action);
            if app.ui.hovered(action) {
                fill(buf, Rect::new(2, y, 35, 1), p.line);
            }
            let ink = if i == panel.tab { p.mint } else { p.fg };
            if i == panel.tab {
                fill(buf, Rect::new(2, y, 35, 1), p.colors[0].1);
            }
            text(buf, 2, y, 21, &format!(" {}  {label}", i + 1), ink);
            text(
                buf,
                24,
                y,
                12,
                &format!("{:>12}", human_bytes(report.totals[i])),
                ink,
            );
        }
    }
    let x = if split { 43 } else { 2 };
    let top = if split { 6 } else { 8 + count as u16 };
    let room = width - x - 2;
    let list = &report.lists[panel.tab];
    app.ui
        .arrows(x, top, TABS[panel.tab].chars().count() as u16 + 4);
    let title = format!(
        "‹ {} ›  ·  {}",
        TABS[panel.tab],
        human_bytes(report.totals[panel.tab])
    );
    text(buf, x, top, room, &title, p.mint);
    if room >= 56 {
        text(
            buf,
            width - 23,
            top,
            21,
            if panel.tab == 3 {
                "    BY SIZE"
            } else {
                "    BY SIZE  MODIFIED"
            },
            p.dim,
        );
    }
    let available = usize::from(height.saturating_sub(top + 5)).max(1);
    let first = panel
        .row
        .saturating_sub(available / 2)
        .min(list.len().saturating_sub(available));
    if list.is_empty() {
        text(
            buf,
            x,
            top + 1,
            room,
            if panel.busy() {
                "Analysing…"
            } else {
                "No matching entries"
            },
            p.dim,
        );
    }
    for (i, item) in list.iter().enumerate().skip(first).take(available) {
        let y = top + 1 + (i - first) as u16;
        app.mouse_row(buf, Rect::new(x, y, room, 1), i);
        let selected = i == panel.row;
        if selected {
            fill(buf, Rect::new(x, y, room, 1), p.colors[0].1);
            text(buf, x, y, 1, "›", p.mint);
        }
        text(
            buf,
            x + 2,
            y,
            room - 24,
            tree.name(item.id),
            if selected { p.mint } else { p.fg },
        );
        text(
            buf,
            width - 23,
            y,
            11,
            &format!("{:>11}", human_bytes(item.bytes)),
            p.fg,
        );
        let age = item.age.map_or_else(
            || "—".to_owned(),
            |seconds| {
                if seconds < DAY {
                    "<1d".to_owned()
                } else {
                    format!("{}d", seconds / DAY)
                }
            },
        );
        text(buf, width - 11, y, 9, &format!("{age:>9}"), p.dim);
    }
    if let Some(item) = list.get(panel.row) {
        let path = tree.path_of(item.id);
        let rel = path.strip_prefix(&app.current_path).unwrap_or(&path);
        text(
            buf,
            2,
            height - 4,
            width - 4,
            &rel.display().to_string(),
            p.fg,
        );
    }
    let note = match panel.tab {
        3 => "Cache names only · not guaranteed reclaimable",
        2 => "Modified ≥180 days ago · not last access",
        1 => "Modified in 7 days · not net disk growth",
        _ => "Top 32 by size · read-only",
    };
    text(buf, 2, height - 2, width - 4, note, p.dim);
}
