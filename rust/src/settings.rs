//! `bulker settings`: tabbed provider settings page.
//!
//! Separate tabs per service provider — Apple Music (gamdl + wrapper-v2),
//! YouTube (yt-dlp auth + Premium quality control), and General — because
//! the two providers have completely different auth, quality, and tooling.
//! Navigate with Tab (or Enter on an empty line) / `>` for the next tab,
//! `<` for the previous, or type `a` / `y` / `g` (or the tab name) to jump.
//! Type an item number to change it. Everything is saved to `.env` in the
//! Bulker base dir (the same file `config::init` loads) and applied to the
//! live process env, so changes take effect for the next download without
//! a restart. CLI flags (`--format`, `--apple-codec`, …) still win.

use crate::config;
use crate::music::{download_dir, read_line, APPLE_CODECS, FORMATS};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Apple,
    YouTube,
    General,
}

impl Tab {
    pub fn all() -> [Tab; 3] {
        [Tab::Apple, Tab::YouTube, Tab::General]
    }

    pub fn label(self) -> &'static str {
        match self {
            Tab::Apple => "Apple Music",
            Tab::YouTube => "YouTube",
            Tab::General => "General",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Tab::Apple => "a",
            Tab::YouTube => "y",
            Tab::General => "g",
        }
    }

    pub(crate) fn step(self, delta: isize) -> Tab {
        let all = Tab::all();
        let i = all.iter().position(|t| *t == self).unwrap_or(0) as isize;
        let n = all.len() as isize;
        all[((i + delta) % n + n) as usize % all.len()]
    }

    pub(crate) fn next(self) -> Tab {
        self.step(1)
    }

    pub(crate) fn prev(self) -> Tab {
        self.step(-1)
    }

    pub(crate) fn from_token(s: &str) -> Option<Tab> {
        match s.to_lowercase().as_str() {
            "a" | "apple" => Some(Tab::Apple),
            "y" | "youtube" | "yt" => Some(Tab::YouTube),
            "g" | "general" => Some(Tab::General),
            _ => None,
        }
    }
}

/// Tab-level input → tab to show. None = not a tab-switch token (the caller
/// handles item numbers, `w`, `q`, …). A bare Tab keypress arrives as an
/// empty line (the terminal/trim eats the tab char), hence "" = next tab.
pub fn tab_action(input: &str, current: Tab) -> Option<Tab> {
    let s = input.trim();
    match s {
        "" | "\t" | ">" | "]" | "tab" | "next" => Some(current.next()),
        "<" | "[" | "prev" | "previous" => Some(current.prev()),
        _ => Tab::from_token(s).or_else(|| {
            // "tab youtube" / "goto apple" style jumps.
            let last = s.split_whitespace().last().unwrap_or("");
            (s.split_whitespace().count() > 1)
                .then_some(last)
                .and_then(Tab::from_token)
        }),
    }
}

// --- settings model ----------------------------------------------------------

#[derive(Clone, Debug)]
pub(crate) enum Edit {
    /// (value, label) choices; the editor also offers 0 = unset/default.
    Choice(Vec<(String, String)>),
    /// Free-form value (paths, URLs). Empty input unsets.
    Text,
    /// Non-negative integer. Empty input unsets.
    Number,
}

#[derive(Clone, Debug)]
pub(crate) struct Item {
    pub(crate) label: &'static str,
    pub(crate) key: &'static str,
    pub(crate) edit: Edit,
    /// Shown when no value is saved, e.g. "(ask each time)".
    pub(crate) unset_label: &'static str,
}

fn choices(values: &[&str]) -> Edit {
    Edit::Choice(
        values
            .iter()
            .map(|v| (v.to_string(), v.to_string()))
            .collect(),
    )
}

fn apple_items() -> Vec<Item> {
    vec![
        Item {
            label: "Default codec",
            key: "APPLE_CODEC",
            edit: choices(APPLE_CODECS),
            unset_label: "(ask each time / gamdl default)",
        },
        Item {
            label: "Codec fallback priority",
            key: "APPLE_PRIORITY",
            edit: Edit::Choice(
                [
                    ("alac,aac", "alac,aac (lossless, AAC fallback)"),
                    ("alac-lossless,aac", "alac-lossless,aac"),
                    (
                        "alac-hires,alac-lossless,alac,aac",
                        "alac-hires,alac-lossless,alac,aac",
                    ),
                    ("aac", "aac"),
                    ("__custom__", "Custom… (type e.g. alac,aac)"),
                ]
                .iter()
                .map(|(v, l)| (v.to_string(), l.to_string()))
                .collect(),
            ),
            unset_label: "(single codec above / gamdl default)",
        },
        Item {
            label: "Segment concurrency",
            key: "APPLE_SEGMENTS",
            edit: Edit::Number,
            unset_label: "(gamdl default)",
        },
    ]
}

fn youtube_items() -> Vec<Item> {
    vec![
        Item {
            label: "Default format",
            key: "YOUTUBE_FORMAT",
            edit: Edit::Choice(
                FORMATS
                    .iter()
                    .map(|(v, l)| (v.to_string(), l.to_string()))
                    .collect(),
            ),
            unset_label: "(ask each time)",
        },
        Item {
            label: "Quality (Premium control)",
            key: "YOUTUBE_QUALITY",
            edit: Edit::Choice(
                [
                    (
                        "premium-only",
                        "premium-only — itag 774 256kbps Opus only, fail if unavailable",
                    ),
                    (
                        "premium-preferred",
                        "premium-preferred — 774 → best Opus → best audio",
                    ),
                    ("best", "best — yt-dlp's best-audio default"),
                ]
                .iter()
                .map(|(v, l)| (v.to_string(), l.to_string()))
                .collect(),
            ),
            unset_label: "(premium-preferred)",
        },
        Item {
            label: "Browser cookies (YouTube auth)",
            key: "YT_COOKIES_FROM_BROWSER",
            edit: choices(&[
                "firefox", "chrome", "chromium", "brave", "edge", "opera", "safari", "vivaldi",
            ]),
            unset_label: "(cookies.txt / PO plugin / none)",
        },
        Item {
            label: "PO-token plugin dir",
            key: "YTDLP_PLUGIN_DIR",
            edit: Edit::Text,
            unset_label: "(not set)",
        },
        Item {
            label: "Use aria2c by default",
            key: "ARIA2C_ENABLED",
            edit: choices(&["1", "0"]),
            unset_label: "(off; --aria2c turns it on)",
        },
        Item {
            label: "aria2c connections",
            key: "ARIA2C_CONNECTIONS",
            edit: Edit::Number,
            unset_label: "(16)",
        },
    ]
}

fn general_items() -> Vec<Item> {
    vec![
        Item {
            label: "Music downloads directory",
            key: "MUSIC_DOWNLOADS_DIR",
            edit: Edit::Text,
            unset_label: "(~/MusicDownloads)",
        },
        Item {
            label: "YouTube rate limit KiB/s",
            key: "RATE_LIMIT_KIBS",
            edit: Edit::Number,
            unset_label: "(0 = unlimited)",
        },
        Item {
            label: "wrapper-v2 endpoint URL",
            key: "WRAPPER_URL",
            edit: Edit::Text,
            unset_label: "(wrapper_url from ~/.gamdl/config.yml, else 127.0.0.1:8080)",
        },
        Item {
            label: "wrapper-v2 checkout dir",
            key: "WRAPPER_V2_DIR",
            edit: Edit::Text,
            unset_label: "(auto-discovered: ~/wrapper-v2 …)",
        },
    ]
}

pub(crate) fn items(tab: Tab) -> Vec<Item> {
    match tab {
        Tab::Apple => apple_items(),
        Tab::YouTube => youtube_items(),
        Tab::General => general_items(),
    }
}

pub(crate) fn current_value(item: &Item) -> Option<String> {
    config::env_setting(item.key)
}

pub(crate) fn display_value(item: &Item) -> String {
    match current_value(item) {
        Some(v) => {
            // Friendly labels for booleans / choice values.
            match (item.key, v.as_str()) {
                ("ARIA2C_ENABLED", "1" | "true" | "yes" | "on") => "on".into(),
                ("ARIA2C_ENABLED", _) => "off".into(),
                ("RATE_LIMIT_KIBS", "0") => "0 (unlimited)".into(),
                _ => v,
            }
        }
        None => item.unset_label.to_string(),
    }
}

// --- editors -----------------------------------------------------------------

/// Persist one setting; returns the human-readable confirmation line.
/// Shared by the line-based page and the dynamic TUI.
pub(crate) fn save_value(item_key: &str, value: Option<String>) -> Result<String, String> {
    let path = config::save_env_values(&[(item_key, value.as_deref())])?;
    Ok(match &value {
        Some(v) => format!(
            "saved {item_key}={v} → {} (applies to new downloads now)",
            path.display()
        ),
        None => format!("cleared {item_key} → {} (back to default)", path.display()),
    })
}

fn save(item: &Item, value: Option<String>) {
    match save_value(item.key, value) {
        Ok(msg) => println!("  {msg}"),
        Err(e) => eprintln!("  could not save {}: {e}", item.key),
    }
}

fn edit_choice(item: &Item, options: &[(String, String)]) {
    println!("{} — current: {}", item.label, display_value(item));
    println!("  0) unset / default");
    for (i, (v, l)) in options.iter().enumerate() {
        let mark = if current_value(item).as_deref() == Some(v.as_str()) {
            " *"
        } else {
            ""
        };
        println!(" {:>2}) {}{}", i + 1, l, mark);
    }
    let Some(input) = read_line("Choose number or value (Enter = cancel): ") else {
        return;
    };
    let input = input.trim();
    if input.is_empty() {
        return;
    }
    if input == "0" {
        save(item, None);
        return;
    }
    let picked: Option<String> = if let Ok(n) = input.parse::<usize>() {
        options.get(n.wrapping_sub(1)).map(|(v, _)| v.clone())
    } else {
        options
            .iter()
            .find(|(v, _)| v == input)
            .map(|(v, _)| v.clone())
    };
    match picked.as_deref() {
        Some("__custom__") => edit_priority_custom(item),
        Some(v) => save(item, Some(v.to_string())),
        None => println!("  '{input}' is not a listed choice — cancelled."),
    }
}

fn edit_priority_custom(item: &Item) {
    let Some(input) = read_line("Codec priority (comma list, e.g. alac,aac; Enter = cancel): ")
    else {
        return;
    };
    let v = input.trim();
    if v.is_empty() {
        return;
    }
    if v.split(',').all(|t| APPLE_CODECS.contains(&t.trim())) {
        save(item, Some(v.to_string()));
    } else {
        println!(
            "  unknown codec in '{v}' (one of {}) — cancelled.",
            APPLE_CODECS.join("|")
        );
    }
}

fn edit_item(item: &Item) {
    match &item.edit {
        Edit::Choice(options) => edit_choice(item, options),
        Edit::Text => {
            println!("{} — current: {}", item.label, display_value(item));
            match read_line("Value (Enter = clear/cancel): ") {
                Some(v) if !v.trim().is_empty() => save(item, Some(v.trim().to_string())),
                Some(_) => save(item, None),
                None => {}
            }
        }
        Edit::Number => {
            println!("{} — current: {}", item.label, display_value(item));
            match read_line("Number (Enter = clear/cancel): ") {
                Some(v) if !v.trim().is_empty() => {
                    if v.trim().parse::<u64>().is_ok() {
                        save(item, Some(v.trim().to_string()));
                    } else {
                        println!("  '{v}' is not a non-negative number — cancelled.");
                    }
                }
                Some(_) => save(item, None),
                None => {}
            }
        }
    }
}

// --- rendering ---------------------------------------------------------------

fn tab_bar(current: Tab) -> String {
    Tab::all()
        .iter()
        .map(|t| {
            if *t == current {
                format!("[▶ {}:{}]", t.key(), t.label())
            } else {
                format!("[ {}:{} ]", t.key(), t.label())
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn apple_info_lines() -> Vec<String> {
    let st = crate::wrapper::probe();
    let mut out = Vec::new();
    match &st.gamdl_version {
        Some(v) => out.push(format!(
            "gamdl: {v} ({})",
            if st.gamdl_auth_ok {
                "authenticated"
            } else {
                "installed, auth problem"
            }
        )),
        None => out.push(
            "gamdl: NOT installed — uv tool install \"gamdl[widevine]\" && gamdl auth".into(),
        ),
    }
    out.push(format!("wrapper-v2: {}", st.summary()));
    match &st.session_state {
        Some(s) if s == "logged_out" => {
            out.push("Apple session: logged_out — ⚠ ALAC fails with HTTP 502 until fixed".into());
            if let Some(hint) = st.session_fix_hint() {
                out.push(format!("fix: {hint}"));
            }
        }
        Some(s) => out.push(format!("Apple session: {s}")),
        None => out.push("Apple session: unknown (wrapper not answering GET /session)".into()),
    }
    out
}

fn apple_info() {
    for l in apple_info_lines() {
        println!("  {l}");
    }
    println!("  (w = wrapper controls: start/stop/logs/open)");
}

pub(crate) fn youtube_info_lines() -> Vec<String> {
    let args = crate::ytdlp::auth_args();
    let auth = if args.is_empty() {
        "none configured (free-tier / IP-limited requests)".to_string()
    } else {
        args.join(" ")
    };
    let mut out = vec![
        format!("effective yt-dlp auth args: {auth}"),
        format!(
            "quality mode: {} (premium = itag 774, 256kbps Opus — needs Premium auth above)",
            crate::ytdlp::youtube_quality_mode()
        ),
    ];
    if let Some(cfg) = config::try_config() {
        let cookies = std::path::Path::new(&cfg.cookies_file);
        out.push(format!(
            "cookies.txt: {} ({})",
            cfg.cookies_file,
            if cookies.exists() { "exists" } else { "absent" }
        ));
    }
    out
}

fn youtube_info() {
    for l in youtube_info_lines() {
        println!("  {l}");
    }
}

fn render(tab: Tab) {
    println!("\nSettings — saved to {}", config::dotenv_path().display());
    println!("{}\n", tab_bar(tab));
    match tab {
        Tab::Apple => apple_info(),
        Tab::YouTube => youtube_info(),
        Tab::General => println!("  downloads go to: {}", download_dir().display()),
    }
    println!();
    for (i, item) in items(tab).iter().enumerate() {
        println!(
            " {:>2}. {:<38} {}  [{:>22}]",
            i + 1,
            item.label,
            if current_value(item).is_some() {
                " "
            } else {
                "-"
            },
            display_value(item)
        );
    }
    println!("\nType a number to change it · Tab/Enter or '>' = next tab · '<' = previous · a/y/g = jump to tab · w = wrapper controls · r = refresh · q = back");
}

/// Entry point: dynamic TUI on a real terminal, line-based page otherwise
/// (pipes/scripts), so `printf … | bulker settings` keeps working.
pub fn run(tab0: Tab) -> i32 {
    use std::io::IsTerminal;
    if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
        crate::settings_tui::run_tui(tab0)
    } else {
        run_line(tab0)
    }
}

/// `bulker settings` — the line-based tabbed page loop (fallback UI).
pub fn run_line(tab0: Tab) -> i32 {
    let mut tab = tab0;
    loop {
        render(tab);
        let Some(input) = read_line("Choose: ") else {
            return 0; // EOF
        };
        let s = input.trim().to_lowercase();
        if matches!(s.as_str(), "q" | "0" | "back" | "quit" | "exit") {
            return 0;
        }
        if s == "w" {
            crate::wrapper::run_wrapper_menu();
            continue;
        }
        if matches!(s.as_str(), "r" | "refresh" | "s") {
            continue; // re-render (re-probes gamdl/wrapper)
        }
        if let Some(t) = tab_action(&input, tab) {
            tab = t;
            continue;
        }
        match s.parse::<usize>() {
            Ok(n) if (1..=items(tab).len()).contains(&n) => {
                let item = items(tab)[n - 1].clone();
                edit_item(&item);
            }
            _ => {
                println!("  '{input}' not understood — type a number, a/y/g, '>'/'<', 'w', or 'q'.")
            }
        }
    }
}

/// Non-interactive dump: `bulker settings show`.
pub fn print_all() {
    for tab in Tab::all() {
        println!("\n[{}] {}", tab.key(), tab.label());
        if tab == Tab::Apple {
            apple_info();
        } else if tab == Tab::YouTube {
            youtube_info();
        }
        for item in items(tab) {
            println!("  {:<38} = {}", item.label, display_value(&item));
        }
    }
    println!("\nsaved in {}", config::dotenv_path().display());
}

const USAGE: &str = "usage: bulker settings [--tab apple|youtube|general] | bulker settings show\n  \
    Tabbed settings page per provider (Apple Music / YouTube / General), saved to .env.\n  \
    In the page: Tab/Enter or '>' next tab, '<' previous, a/y/g jump, number = edit, w = wrapper controls, q = back.";

pub fn run_cli(args: &[String]) -> i32 {
    config::init();
    let mut tab = Tab::Apple;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "show" | "list" => {
                print_all();
                return 0;
            }
            "--tab" => {
                i += 1;
                match args.get(i).and_then(|v| Tab::from_token(v)) {
                    Some(t) => tab = t,
                    None => {
                        eprintln!("--tab needs apple|youtube|general\n{USAGE}");
                        return 2;
                    }
                }
            }
            "-h" | "--help" | "help" => {
                println!("{USAGE}");
                return 0;
            }
            other => {
                eprintln!("unknown settings argument '{other}'\n{USAGE}");
                return 2;
            }
        }
        i += 1;
    }
    run(tab)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_navigation() {
        assert_eq!(tab_action("a", Tab::YouTube), Some(Tab::Apple));
        assert_eq!(tab_action("youtube", Tab::Apple), Some(Tab::YouTube));
        assert_eq!(tab_action("g", Tab::Apple), Some(Tab::General));
        assert_eq!(tab_action("tab youtube", Tab::Apple), Some(Tab::YouTube));
        // Empty line = bare Tab keypress eaten by the terminal → next tab.
        assert_eq!(tab_action("", Tab::Apple), Some(Tab::YouTube));
        assert_eq!(tab_action(">", Tab::General), Some(Tab::Apple)); // wraps
        assert_eq!(tab_action("<", Tab::Apple), Some(Tab::General)); // wraps
        assert_eq!(tab_action("prev", Tab::YouTube), Some(Tab::Apple));
        // Not tab tokens: handled by the caller.
        assert_eq!(tab_action("w", Tab::Apple), None);
        assert_eq!(tab_action("2", Tab::Apple), None);
        assert_eq!(tab_action("q", Tab::Apple), None);
    }
}
