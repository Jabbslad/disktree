//! Keep painting and hit testing on the same set of complete labels.

use ratatui::{buffer::Buffer, layout::Rect};

use super::{
    commands::Command,
    explorer::{fill, text},
    theme::Theme,
};

const ITEMS: [(Command, &str, &str); 9] = [
    (Command::Explorer, "Explorer", "Explorer"),
    (Command::Mosaic, "Map", "Map"),
    (Command::Table, "Table", "Table"),
    (Command::Insights, "Insights", "Insights"),
    (Command::Changes, "Changes", "Changes"),
    (Command::Duplicates, "Duplicates", "Dups"),
    (Command::Advisor, "Advisor", "Advisor"),
    (Command::Settings, "Settings", "Prefs"),
    (Command::Palette, "Ctrl+P", "Ctrl+P"),
];

pub(super) fn draw(
    buf: &mut Buffer,
    width: u16,
    y: u16,
    palette: Theme,
    active: Command,
) -> Vec<(Rect, Command)> {
    let mut x = buf.area.left();
    let end = width.min(buf.area.right());
    if x >= end || y < buf.area.top() || y >= buf.area.bottom() {
        return Vec::new();
    }
    // A redraw after a resize must not leave stale, unclickable labels.
    for col in x..end {
        buf[(col, y)].reset();
    }
    let available = end - x;
    fill(buf, Rect::new(x, y, available, 1), palette.bg);

    // All labels are ASCII, so byte lengths are also terminal cell counts.
    let full = ITEMS.iter().map(|(_, label, _)| label.len()).sum::<usize>();
    let gaps = ITEMS.len() - 1;
    let compact = usize::from(available) < full + gaps;
    let gap = if usize::from(available) >= full + 3 * gaps {
        3
    } else {
        1
    };
    let items = ITEMS.map(|(command, long, short)| {
        let label = if compact { short } else { long };
        (
            command,
            label,
            u16::try_from(label.len()).unwrap_or(u16::MAX),
        )
    });

    // Reserve room in priority order, but always paint in navigation order.
    let mut visible = [false; ITEMS.len()];
    let mut used = 0;
    for wanted in [active, Command::Palette]
        .into_iter()
        .chain(items.map(|item| item.0))
    {
        let Some(i) = items.iter().position(|item| item.0 == wanted) else {
            continue;
        };
        let cost = items[i].2 + if used == 0 { 0 } else { gap };
        if !visible[i] && cost <= available - used {
            visible[i] = true;
            used += cost;
        }
    }

    let padded = available >= used + 4 && gap == 3;
    if padded {
        x += 2;
    }
    let mut hits = Vec::new();
    for ((command, label, len), show) in items.into_iter().zip(visible) {
        if !show {
            continue;
        }
        if !hits.is_empty() {
            x += gap;
        }
        if padded && command == Command::Settings {
            x += available - used - 4;
        }
        let area = Rect::new(x, y, len, 1);
        let ink = if command == active {
            let highlight = if padded {
                Rect::new(x - 1, y, len + 2, 1)
            } else {
                area
            };
            fill(buf, highlight, palette.mint);
            palette.ink(palette.mint, palette.bg)
        } else if command == Command::Palette {
            palette.mint
        } else {
            palette.fg
        };
        text(buf, x, y, len, label, ink);
        hits.push((area, command));
        x = area.right();
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(buf: &Buffer, area: Rect) -> String {
        (area.left()..area.right())
            .map(|x| buf[(x, area.y)].symbol())
            .collect()
    }

    #[test]
    fn wide_row_maps_every_label_and_highlights_only_the_active_tab() {
        let theme = Theme::mint();
        let mut buf = Buffer::empty(Rect::new(0, 0, 120, 3));
        let hits = draw(&mut buf, 120, 1, theme, Command::Mosaic);
        assert_eq!(hits.len(), 9);
        for ((area, command), (expected, name)) in hits.into_iter().zip([
            (Command::Explorer, "Explorer"),
            (Command::Mosaic, "Map"),
            (Command::Table, "Table"),
            (Command::Insights, "Insights"),
            (Command::Changes, "Changes"),
            (Command::Duplicates, "Duplicates"),
            (Command::Advisor, "Advisor"),
            (Command::Settings, "Settings"),
            (Command::Palette, "Ctrl+P"),
        ]) {
            assert_eq!(command, expected);
            assert_eq!(label(&buf, area), name);
            for x in area.left()..area.right() {
                let cell = &buf[(x, 1)];
                assert_eq!(cell.bg == theme.mint, command == Command::Mosaic);
                assert_ne!(cell.fg, cell.bg);
            }
        }
    }

    #[test]
    fn compact_row_keeps_active_and_palette_ahead_of_earlier_tabs() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 12, 1));
        let hits = draw(&mut buf, 12, 0, Theme::mint(), Command::Settings);
        assert_eq!(
            hits,
            [
                (Rect::new(0, 0, 5, 1), Command::Settings),
                (Rect::new(6, 0, 6, 1), Command::Palette),
            ]
        );
        assert_eq!(label(&buf, buf.area), "Prefs Ctrl+P");
    }

    #[test]
    fn hits_cover_only_visible_labels_inside_the_requested_row() {
        let bounds = Rect::new(2, 3, 100, 3);
        for width in (0..=103).chain([u16::MAX]) {
            let mut buf = Buffer::empty(bounds);
            let hits = draw(&mut buf, width, 4, Theme::mint(), Command::Filter);
            let mut end = bounds.left();
            for &(area, command) in &hits {
                assert_eq!((area.y, area.height), (4, 1));
                assert!(area.width > 0 && area.x >= end);
                end = area.right();
                assert!(end <= width.min(bounds.right()));
                let name = label(&buf, area);
                assert!(ITEMS.iter().any(|&(target, long, short)| {
                    target == command && (name == long || name == short)
                }));
            }
            for x in bounds.left()..bounds.right() {
                let covered =
                    hits.iter().any(|(r, _)| (r.x..r.right()).contains(&x));
                assert_eq!(buf[(x, 4)].symbol() != " ", covered);
                for y in [3, 5] {
                    assert_eq!(buf[(x, y)], ratatui::buffer::Cell::default());
                }
            }
        }
    }

    #[test]
    fn tiny_widths_and_invalid_rows_leave_no_targets() {
        let mut buf = Buffer::empty(Rect::new(0, 1, 80, 1));
        let blank = buf.clone();
        for (width, y) in [(0, 1), (80, 0), (80, 2), (80, u16::MAX)] {
            assert!(
                draw(&mut buf, width, y, Theme::mint(), Command::Explorer)
                    .is_empty()
            );
        }
        assert_eq!(buf, blank);
        for width in [1, 2] {
            assert!(
                draw(&mut buf, width, 1, Theme::mint(), Command::Explorer)
                    .is_empty()
            );
            assert!(label(&buf, buf.area).trim().is_empty());
        }
    }
}
