//! Read Omarchy's applied palette, not the unmerged stock theme.
#![allow(
    clippy::unreadable_literal,
    reason = "Palette uses web RGB hex notation"
)]

use ratatui::style::Color;
use std::{collections::BTreeMap, env, fs, path::PathBuf};

#[derive(Clone, Copy, Debug)]
pub(super) struct Theme {
    pub(super) bg: Color,
    pub(super) fg: Color,
    pub(super) dim: Color,
    pub(super) line: Color,
    pub(super) mint: Color,
    pub(super) colors: [(Color, Color); 8],
}

impl Theme {
    pub(super) fn load() -> Self {
        let root = |key, default| {
            env::var_os(key)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .or_else(|| env::home_dir().map(|home| home.join(default)))
        };
        // Older Omarchy releases kept the applied theme under config.
        [
            root("XDG_STATE_HOME", ".local/state"),
            root("XDG_CONFIG_HOME", ".config"),
        ]
        .into_iter()
        .flatten()
        .find_map(|dir| {
            let path = dir.join("omarchy/current/theme/colors.toml");
            fs::read_to_string(path).ok()
        })
        .and_then(|text| Self::parse(&text))
        .unwrap_or_else(Self::mint)
    }

    pub(super) fn mint() -> Self {
        Self {
            bg: Color::from_u32(0x101b1c),
            fg: Color::from_u32(0xe0f0eb),
            dim: Color::from_u32(0x94aca7),
            line: Color::from_u32(0x2c4140),
            mint: Color::from_u32(0x62e2be),
            colors: [
                (0x62e2be, 0x21413a),
                (0x87bbef, 0x293d4d),
                (0xf4c778, 0x443f30),
                (0xbfadf9, 0x38354b),
                (0xef9784, 0x483432),
                (0x6acbd7, 0x244245),
                (0xbbd788, 0x374331),
                (0x91aaae, 0x29393d),
            ]
            .map(|(ink, fill)| (Color::from_u32(ink), Color::from_u32(fill))),
        }
    }

    /// Keep a family of tiles on the same hue, including on light themes.
    pub(super) fn tint(self, hue: Color, strength: u16) -> Color {
        if let (Color::Rgb(r, g, b), Color::Rgb(red, green, blue)) =
            (self.bg, hue)
        {
            color(mix([r, g, b], [red, green, blue], strength.min(100)))
        } else {
            hue
        }
    }

    pub(super) fn ink(self, fill: Color, preferred: Color) -> Color {
        if let Color::Rgb(r, g, b) = fill {
            for choice in [preferred, self.fg, self.bg] {
                if let Color::Rgb(red, green, blue) = choice
                    && contrasts([r, g, b], [red, green, blue])
                {
                    return choice;
                }
            }
            // Mid-tone fills can sit too close to both theme endpoints.
            if contrasts([r, g, b], [0, 0, 0]) {
                return Color::Black;
            }
            return Color::White;
        }
        preferred
    }

    fn parse(text: &str) -> Option<Self> {
        // Omarchy uses flat quoted strings. A '#' starts a comment only
        // outside the quotes; it also prefixes every RGB value.
        let mut palette = BTreeMap::new();
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = line.split_once('=')?;
            let key = key.trim();
            // Stock themes also carry non-color settings such as gradients.
            if key == "mode" || key.starts_with("hyprland_") {
                continue;
            }
            let value = value.trim_start();
            let quote = value.chars().next()?;
            if !matches!(quote, '\'' | '"') {
                return None;
            }
            let (hex, tail) = value.strip_prefix(quote)?.split_once(quote)?;
            let hex = hex.strip_prefix('#')?;
            if (!tail.trim().is_empty() && !tail.trim_start().starts_with('#'))
                || hex.len() != 6
                || !hex.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return None;
            }
            let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
            if palette.insert(key, [r, g, b]).is_some() {
                return None;
            }
        }
        let bg = *palette.get("background")?;
        let fg = *palette.get("foreground")?;
        let accent = *palette.get("accent")?;
        if !contrasts(fg, bg) || accent == bg {
            return None;
        }
        // Some light themes use a pastel accent unsuitable for text.
        let highlight = [accent, mix(accent, fg, 50), fg]
            .into_iter()
            .find(|&ink| contrasts(ink, bg))?;
        // The last slot is the neutral "Other" tile. Legacy themes use
        // terminal color numbers instead of named hues.
        let colors = [
            ("green", "color2"),
            ("blue", "color4"),
            ("yellow", "color3"),
            ("magenta", "color5"),
            ("red", "color1"),
            ("cyan", "color6"),
            ("orange", "color11"),
            ("foreground", "color7"),
        ]
        .map(|(name, legacy)| {
            let hue = *palette
                .get(name)
                .or_else(|| palette.get(legacy))
                .unwrap_or(&accent);
            // Tint toward the hue rather than assuming a dark theme.
            let fill = mix(bg, hue, 16);
            let ink = if contrasts(hue, fill) { hue } else { fg };
            let fill = if contrasts(ink, fill) { fill } else { bg };
            (color(ink), color(fill))
        });
        Some(Self {
            bg: color(bg),
            fg: color(fg),
            mint: color(highlight),
            dim: color(mix(bg, fg, 70)),
            line: color(mix(bg, fg, 20)),
            colors,
        })
    }
}

type Rgb = [u8; 3];

const fn color([red, green, blue]: Rgb) -> Color {
    Color::Rgb(red, green, blue)
}

fn mix(base: Rgb, tint: Rgb, percent: u16) -> Rgb {
    std::array::from_fn(|i| {
        ((u16::from(base[i]) * (100 - percent) + u16::from(tint[i]) * percent)
            / 100) as u8
    })
}

// WCAG 3:1 minimum contrast for graphical elements and highlighted tiles.
fn contrasts(a: Rgb, b: Rgb) -> bool {
    let luminance = |rgb: Rgb| {
        let [red, green, blue] = rgb.map(|channel| {
            let v = f64::from(channel) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        red.mul_add(0.2126, green.mul_add(0.7152, blue * 0.0722)) + 0.05
    };
    let (left, right) = (luminance(a), luminance(b));
    left.max(right) >= 3.0 * left.min(right)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIGHT: &str = "# sample\nmode = 'light'\nbackground = '#FFFFFF'\nforeground='#111111'\naccent = \"#0044aA\" # selection\n";

    #[test]
    fn named_and_legacy_colors_work_on_light_backgrounds() {
        let theme = Theme::parse(&format!(
            "{LIGHT}green='#006600'\ncolor4='#000099'\nred='#ffffff'\n\
             hyprland_active_border='rgba(798186ee) rgba(caccccee)'"
        ))
        .unwrap();
        assert_eq!(theme.bg, Color::Rgb(255, 255, 255));
        assert_eq!(theme.mint, Color::Rgb(0, 68, 170));
        assert_eq!(theme.colors[0].0, Color::Rgb(0, 102, 0));
        assert_eq!(theme.colors[1].0, Color::Rgb(0, 0, 153));
        assert_eq!(theme.colors[4].0, theme.fg);
        for (ink, fill) in theme.colors {
            assert_ne!(ink, fill);
        }
    }

    #[test]
    fn rejects_incomplete_malformed_and_invisible_palettes() {
        for invalid in ["", "background='#ffffff'", "bad line"] {
            assert!(Theme::parse(invalid).is_none());
        }
        for bad in [
            "'#abc'",
            "'#zzzzzz'",
            "'#é1234'",
            "'#123456",
            "'#123456' garbage",
        ] {
            assert!(Theme::parse(&format!("{LIGHT}green={bad}")).is_none());
        }
        assert!(Theme::parse(&LIGHT.replace("0044aA", "ffffff")).is_none());
        assert!(Theme::parse(&format!("{LIGHT}accent='#123456'")).is_none());
    }

    #[test]
    fn exact_explorer_fallback() {
        let theme = Theme::mint();
        assert_eq!(
            [theme.bg, theme.fg, theme.dim, theme.line, theme.mint],
            [0x101b1c, 0xe0f0eb, 0x94aca7, 0x2c4140, 0x62e2be]
                .map(Color::from_u32)
        );
        assert_eq!(
            theme.colors.map(|pair| pair.0),
            [
                0x62e2be, 0x87bbef, 0xf4c778, 0xbfadf9, 0xef9784, 0x6acbd7,
                0xbbd788, 0x91aaae
            ]
            .map(Color::from_u32)
        );
        assert_eq!(
            theme.colors.map(|pair| pair.1),
            [
                0x21413a, 0x293d4d, 0x443f30, 0x38354b, 0x483432, 0x244245,
                0x374331, 0x29393d
            ]
            .map(Color::from_u32)
        );
    }
}
