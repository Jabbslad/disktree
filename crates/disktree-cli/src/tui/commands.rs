//! Command metadata and search, independent of input handling and rendering.

#[derive(Clone, Copy, Eq, PartialEq, Debug)]
pub(super) enum Command {
    Explorer,
    Mosaic,
    Table,
    Insights,
    Changes,
    Duplicates,
    Advisor,
    Settings,
    Help,
    Filter,
    Refresh,
    Theme,
    Hidden,
    Apparent,
    Sort,
    Back,
    Forward,
    Focus,
    Palette,
}

// This is also the tie-break order. Palette opens the picker and must
// never be an action inside it, even for an empty query.
const SEARCHABLE: [Command; 18] = [
    Command::Explorer,
    Command::Mosaic,
    Command::Table,
    Command::Insights,
    Command::Changes,
    Command::Duplicates,
    Command::Advisor,
    Command::Settings,
    Command::Help,
    Command::Filter,
    Command::Refresh,
    Command::Theme,
    Command::Hidden,
    Command::Apparent,
    Command::Sort,
    Command::Back,
    Command::Forward,
    Command::Focus,
];

impl Command {
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Explorer => "Explorer",
            Self::Mosaic => "Mosaic",
            Self::Table => "Table",
            Self::Insights => "Insights",
            Self::Changes => "Changes",
            Self::Duplicates => "Duplicates",
            Self::Advisor => "Advisor",
            Self::Settings => "Settings",
            Self::Help => "Help",
            Self::Filter => "Filter",
            Self::Refresh => "Refresh",
            Self::Theme => "Theme",
            Self::Hidden => "Hidden",
            Self::Apparent => "Apparent",
            Self::Sort => "Sort",
            Self::Back => "Back",
            Self::Forward => "Forward",
            Self::Focus => "Focus",
            Self::Palette => "Palette",
        }
    }

    pub(super) const fn shortcut(self) -> &'static str {
        match self {
            Self::Explorer => "F2",
            Self::Mosaic => "F3",
            Self::Table => "v",
            Self::Insights => "F4",
            Self::Changes => "F5",
            Self::Duplicates => "F6",
            Self::Advisor => "F7",
            Self::Settings => ",",
            Self::Help => "?",
            Self::Filter => "/",
            Self::Refresh => "r",
            Self::Theme => "t",
            Self::Hidden => "H",
            Self::Apparent => "a",
            Self::Sort => "s",
            Self::Back => "Alt+Left",
            Self::Forward => "Alt+Right",
            Self::Focus => "Tab",
            Self::Palette => "Ctrl+P",
        }
    }

    pub(super) const fn hint(self) -> &'static str {
        match self {
            Self::Explorer => "Browse files and folders by disk usage",
            Self::Mosaic => "View the treemap (f toggles fullscreen)",
            Self::Table => "View entries in a table",
            Self::Insights => "Explore disk usage by category",
            Self::Changes => "Compare disk usage with a saved snapshot",
            Self::Duplicates => "Review potential duplicate files",
            Self::Advisor => "Review cleanup suggestions for this folder",
            Self::Settings => "Adjust explorer preferences",
            Self::Help => "Show keyboard and mouse controls",
            Self::Filter => "Filter entries by name",
            Self::Refresh => {
                "Rescan selection or current folder; R for full root"
            }
            Self::Theme => "Switch the color theme",
            Self::Hidden => "Show or hide hidden entries",
            Self::Apparent => "Switch between allocated and apparent sizes",
            Self::Sort => "Change the sort order",
            Self::Back => "Return to the previous location",
            Self::Forward => "Go to the next location in history",
            Self::Focus => "Switch focus between panes",
            Self::Palette => "Find a command by name",
        }
    }

    const fn aliases(self) -> &'static [&'static str] {
        match self {
            Self::Explorer => &["browse"],
            Self::Mosaic => &["map", "treemap"],
            Self::Table => &["list"],
            Self::Changes => &["compare", "snapshot"],
            Self::Duplicates => &["dupes"],
            Self::Advisor => &["cleanup"],
            Self::Settings => &["preferences", "config"],
            Self::Help => &["shortcuts"],
            Self::Filter => &["find"],
            Self::Refresh => &["rescan"],
            Self::Theme => &["colors"],
            Self::Hidden => &["dotfiles"],
            Self::Apparent => &["allocated", "size"],
            Self::Sort => &["order"],
            Self::Focus => &["pane"],
            _ => &[],
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Rank {
    Exact,
    Prefix,
    Substring,
    Subsequence,
}

fn rank(term: &str, query: &str) -> Option<Rank> {
    if term == query {
        return Some(Rank::Exact);
    }
    if term.starts_with(query) {
        return Some(Rank::Prefix);
    }
    if term.contains(query) {
        return Some(Rank::Substring);
    }
    let mut remaining = term.chars();
    query
        .chars()
        .all(|wanted| remaining.any(|ch| ch == wanted))
        .then_some(Rank::Subsequence)
}

pub(super) fn search(query: &str) -> Vec<Command> {
    let query = query.trim().to_ascii_lowercase();
    if query.is_empty() {
        return SEARCHABLE.to_vec();
    }

    // Score each command once, even when several aliases match. Prefer
    // the visible label to an alias of equal strength, then catalog order.
    let mut matches = Vec::new();
    for command in SEARCHABLE {
        let label = command.label().to_ascii_lowercase();
        let terms = std::iter::once(label.as_str())
            .chain(command.aliases().iter().copied());
        let best = terms
            .enumerate()
            .filter_map(|(index, term)| {
                rank(term, &query).map(|score| (score, index != 0))
            })
            .min();
        if let Some(score) = best {
            matches.push((score, command));
        }
    }
    matches.sort_by_key(|&(score, _)| score);
    matches.into_iter().map(|(_, command)| command).collect()
}

#[cfg(test)]
mod tests {
    use super::{Command, search};

    #[test]
    fn catalog_has_stable_order_and_complete_metadata() {
        let bindings = [
            (Command::Explorer, "F2"),
            (Command::Mosaic, "F3"),
            (Command::Table, "v"),
            (Command::Insights, "F4"),
            (Command::Changes, "F5"),
            (Command::Duplicates, "F6"),
            (Command::Advisor, "F7"),
            (Command::Settings, ","),
            (Command::Help, "?"),
            (Command::Filter, "/"),
            (Command::Refresh, "r"),
            (Command::Theme, "t"),
            (Command::Hidden, "H"),
            (Command::Apparent, "a"),
            (Command::Sort, "s"),
            (Command::Back, "Alt+Left"),
            (Command::Forward, "Alt+Right"),
            (Command::Focus, "Tab"),
        ];
        let expected = bindings.map(|(command, _)| command);
        assert_eq!(search(""), expected);
        assert_eq!(search(" \t\n"), expected);
        for (command, key) in
            bindings.into_iter().chain([(Command::Palette, "Ctrl+P")])
        {
            assert_eq!(command.shortcut(), key);
            assert!(!command.label().trim().is_empty());
            assert!(!command.hint().trim().is_empty());
            if command != Command::Palette {
                assert_eq!(search(command.label()).first(), Some(&command));
            }
        }
        assert!(Command::Refresh.hint().contains("R for full root"));
    }

    #[test]
    fn subsequences_preserve_order_and_consume_each_character_once() {
        assert_eq!(search("  eXpLr  "), [Command::Explorer]);
        assert_eq!(search("hddn"), [Command::Hidden]);
        assert!(search("hdddn").is_empty());
        assert!(search("rlpxe").is_empty());
        assert!(search("no such command").is_empty());
    }

    #[test]
    fn aliases_are_searchable() {
        for (query, expected) in [
            ("map", Command::Mosaic),
            ("TreeMap", Command::Mosaic),
            ("preferences", Command::Settings),
            ("CONFIG", Command::Settings),
            ("dupes", Command::Duplicates),
        ] {
            assert_eq!(search(query).first(), Some(&expected));
        }
    }

    #[test]
    fn strong_matches_win_and_ties_keep_catalog_order() {
        // Filter, Forward and Focus all start with F; Refresh contains it.
        assert!(search("f").starts_with(&[
            Command::Filter,
            Command::Forward,
            Command::Focus,
        ]));
        // A visible prefix beats the earlier alias "snapshot".
        assert!(search("s").starts_with(&[Command::Settings, Command::Sort]));
        // The alias "order" starts with "or", which also occurs in Advisor.
        assert_eq!(search("or").first(), Some(&Command::Sort));
        // Contiguous "is" in Advisor beats the gapped match in Insights.
        assert_eq!(search("is").first(), Some(&Command::Advisor));
    }

    #[test]
    fn results_are_unique_and_never_include_the_picker() {
        for query in
            ["", " ", "m", "map", "du", "p", "Palette", "plt", "Ctrl+P"]
        {
            let results = search(query);
            assert!(!results.contains(&Command::Palette));
            for (index, command) in results.iter().enumerate() {
                assert!(!results[..index].contains(command));
            }
        }
    }
}
