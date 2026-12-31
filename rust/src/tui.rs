//! Minimal terminal UI helpers: two small palettes and ANSI styling.
//! No external TUI library. Colors turn off when output is not a terminal,
//! when `NO_COLOR` is set, or when `TERM=dumb`.

use std::io::IsTerminal;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Apple,
    Youtube,
}

pub struct Palette {
    pub name: &'static str,
    pub accent: (u8, u8, u8),
    pub accent2: (u8, u8, u8),
    pub dim: (u8, u8, u8),
}

pub fn theme_from_config(value: &str, apple_active: bool) -> Theme {
    match value.trim().to_lowercase().as_str() {
        "apple" | "apple-music" | "applemusic" => Theme::Apple,
        "youtube" | "youtube-music" | "ytm" | "red" => Theme::Youtube,
        _ if apple_active => Theme::Apple,
        _ => Theme::Youtube,
    }
}

pub fn palette(theme: Theme) -> Palette {
    match theme {
        Theme::Apple => Palette {
            name: "Apple Music",
            // Apple Music pink/red, with a soft rose secondary.
            accent: (250, 45, 72),
            accent2: (255, 100, 130),
            dim: (142, 142, 147),
        },
        Theme::Youtube => Palette {
            name: "YouTube Music",
            // YouTube Music red, with a warm secondary.
            accent: (255, 0, 51),
            accent2: (255, 78, 106),
            dim: (142, 142, 147),
        },
    }
}

pub fn colors_enabled() -> bool {
    if std::env::var_os("NO_COLOR").is_some() {
        return false;
    }
    if std::env::var("TERM").is_ok_and(|t| t.eq_ignore_ascii_case("dumb")) {
        return false;
    }
    std::io::stdout().is_terminal()
}

fn fg(rgb: (u8, u8, u8)) -> String {
    format!("\x1b[38;2;{};{};{}m", rgb.0, rgb.1, rgb.2)
}

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";

pub fn paint(text: &str, rgb: (u8, u8, u8)) -> String {
    if colors_enabled() {
        format!("{}{}{}", fg(rgb), text, RESET)
    } else {
        text.to_string()
    }
}

pub fn bold(text: &str) -> String {
    if colors_enabled() {
        format!("{BOLD}{text}{RESET}")
    } else {
        text.to_string()
    }
}

/// Print the compact menu header with the active palette.
pub fn header(version: &str, p: &Palette, subtitle: &str) {
    let line = "──────────────────────────────────────────────";
    if colors_enabled() {
        println!();
        println!("{}", paint(&format!("╭{line}╮"), p.accent));
        println!(
            "{}  {}  {}",
            paint("│", p.accent),
            bold(&paint(&format!("Bulker {version}"), p.accent)),
            paint(&format!("{:<22}", subtitle), p.dim)
        );
        println!(
            "{}  {}",
            paint("│", p.accent),
            paint(&format!("{} palette", p.name), p.accent2)
        );
        println!("{}", paint(&format!("╰{line}╯"), p.accent));
    } else {
        println!();
        println!("=== Bulker {version} — {subtitle} ===");
        println!("    {} palette", p.name);
    }
}

/// Print one menu row. `key` is the number/letter, `label` the action.
pub fn item(key: &str, label: &str, hint: &str, p: &Palette) {
    if colors_enabled() {
        println!(
            "  {} {}  {}",
            paint(&format!("{key:>2}"), p.accent),
            paint(label, p.accent2),
            paint(hint, p.dim)
        );
    } else {
        println!("  {key:>2}) {label} — {hint}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_theme_from_config() {
        assert_eq!(theme_from_config("apple", false), Theme::Apple);
        assert_eq!(theme_from_config("youtube", true), Theme::Youtube);
        assert_eq!(theme_from_config("red", false), Theme::Youtube);
        assert_eq!(theme_from_config("auto", true), Theme::Apple);
        assert_eq!(theme_from_config("", false), Theme::Youtube);
    }

    #[test]
    fn palettes_have_brand_accents() {
        assert_eq!(palette(Theme::Apple).accent, (250, 45, 72));
        assert_eq!(palette(Theme::Youtube).accent, (255, 0, 51));
    }
}
