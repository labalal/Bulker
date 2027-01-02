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
    pub bg: (u8, u8, u8),
    pub fg: (u8, u8, u8),
    pub accent: (u8, u8, u8),
    pub accent2: (u8, u8, u8),
    pub dim: (u8, u8, u8),
}

// Gruvbox dark base: #282828 bg, #ebdbb2 fg, #928374 gray.
const GB_BG: (u8, u8, u8) = (40, 40, 40);
const GB_FG: (u8, u8, u8) = (235, 219, 178);
const GB_DIM: (u8, u8, u8) = (146, 131, 116);
const GB_RED: (u8, u8, u8) = (251, 73, 52);
const GB_ORANGE: (u8, u8, u8) = (254, 128, 25);
const GB_YELLOW: (u8, u8, u8) = (250, 189, 47);
const GB_AQUA: (u8, u8, u8) = (142, 192, 124);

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
            name: "Gruvbox · Apple",
            bg: GB_BG,
            fg: GB_FG,
            // Gruvbox orange/yellow accent for Apple Music.
            accent: GB_ORANGE,
            accent2: GB_YELLOW,
            dim: GB_DIM,
        },
        Theme::Youtube => Palette {
            name: "Gruvbox · YouTube",
            bg: GB_BG,
            fg: GB_FG,
            // Gruvbox red/aqua accent for YouTube Music.
            accent: GB_RED,
            accent2: GB_AQUA,
            dim: GB_DIM,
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
    fn palettes_use_gruvbox_colors() {
        let apple = palette(Theme::Apple);
        assert_eq!(apple.bg, (40, 40, 40));
        assert_eq!(apple.fg, (235, 219, 178));
        assert_eq!(apple.accent, (254, 128, 25));
        let yt = palette(Theme::Youtube);
        assert_eq!(yt.accent, (251, 73, 52));
        assert_eq!(yt.accent2, (142, 192, 124));
    }
}
