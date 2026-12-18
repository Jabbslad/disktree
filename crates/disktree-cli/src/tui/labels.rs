use std::borrow::Cow;

use ratatui::style::Style;
use ratatui::text::Span;

pub(super) fn fit(name: &str, width: u16) -> Cow<'_, str> {
    if width == 0 {
        return Cow::Borrowed("");
    }
    let name = if name.contains(char::is_control) {
        Cow::Owned(name.replace(char::is_control, "�"))
    } else {
        Cow::Borrowed(name)
    };
    let width = usize::from(width);
    let cells = if name.is_ascii() {
        name.len()
    } else {
        // Match the renderer's per-grapheme accounting, even for ligatures.
        Span::raw(name.as_ref())
            .styled_graphemes(Style::default())
            .map(|g| Span::raw(g.symbol).width())
            .sum()
    };
    if cells <= width {
        return name;
    }
    if width == 1 {
        return Cow::Borrowed("…");
    }
    Cow::Owned(shorten(&name, cells, width - 1))
}

fn shorten(name: &str, mut remaining: usize, budget: usize) -> String {
    // Split the space evenly unless a complete extension needs more.
    let extension = name
        .rfind('.')
        .filter(|&i| i > 0 && i + 1 < name.len())
        .map_or(0, |i| Span::raw(&name[i..]).width());
    let tail = if extension <= budget {
        extension.max(budget / 2)
    } else {
        budget / 2
    };
    let mut head = 0;
    let mut used = 0;
    let mut start = 0;
    // Track both byte boundaries in one forward pass, without allocating
    // a table of graphemes. Give unused prefix cells to the suffix.
    for g in Span::raw(name).styled_graphemes(Style::default()) {
        if remaining <= budget - used {
            break;
        }
        let cells = Span::raw(g.symbol).width();
        if start == head && used + cells <= budget - tail {
            head += g.symbol.len();
            used += cells;
        }
        start += g.symbol.len();
        remaining -= cells;
    }
    format!("{}…{}", &name[..head], &name[start..])
}

pub(super) fn slot(name: &str) -> usize {
    // Fixed FNV-1a keeps colors stable across processes and architectures.
    // Only the synthetic Other tile owns slot 7.
    let hash = name.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    (hash % 7) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_names_stay_borrowed() {
        assert!(matches!(fit("東京", 4), Cow::Borrowed("東京")));
        assert!(matches!(fit("file", 5), Cow::Borrowed("file")));
    }

    #[test]
    fn controls_are_replaced_before_fitting() {
        assert_eq!(fit("a\n\t\x1b\u{85}b", 20), "a����b");
        assert_eq!(fit("\rlong\n", 3), "�…�");
    }

    #[test]
    fn narrow_labels_fit() {
        assert_eq!(fit("abc", 0), "");
        assert_eq!(fit("東", 1), "…");
        assert_eq!(fit("abc", 2), "a…");
        assert_eq!(fit("abcdefgh", 5), "ab…gh");
    }

    #[test]
    fn keeps_whole_graphemes() {
        assert_eq!(fit("東京大阪", 5), "東…阪");
        assert_eq!(fit("e\u{301}longz", 3), "e\u{301}…z");
        let name = "👩\u{200d}💻東京long.txt";
        for width in 0..20 {
            let label = fit(name, width);
            assert!(Span::raw(label).width() <= usize::from(width));
        }
    }

    #[test]
    fn reserves_room_for_the_last_extension() {
        assert_eq!(fit("report.final.xlsx", 8), "re….xlsx");
        assert_eq!(fit("report.txt", 5), "….txt");
        assert_eq!(fit("東京大阪.文", 6), "東….文");
    }

    #[test]
    fn slots_are_stable_and_exclude_other() {
        let names = ["", "Other", "abc", "東京", "file.zip"];
        let slots = names.map(slot);
        for (name, expected) in names.into_iter().zip(slots).rev() {
            assert_eq!(slot(name), expected);
            assert!(expected < 7);
        }
        assert!(slots.iter().any(|&value| value != slots[0]));
    }
}
