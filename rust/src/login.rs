//! Login screen (TUI) for the only two supported providers:
//!
//! * **YouTube Music** — pick the browser yt-dlp reads cookies from
//!   (`--cookies-from-browser`), or a Netscape `cookies.txt` file.
//!   Bulker itself never stores cookies; yt-dlp reads them at download time.
//! * **Apple Music** — a form over the existing wrapper-v2 JSON login
//!   (`wrapper::login_with_credentials` / `submit_challenge_code`, the same
//!   code behind `bulker-rs wrapper auth`): Apple ID, hidden password, then
//!   the 6-digit 2FA code when wrapper-v2 returns a challenge. AAC works via
//!   normal gamdl auth; ALAC additionally needs this wrapper session.
//!
//! Navigation is single-key on Unix terminals (via `stty` raw mode, restored
//! on every exit path) and line-based elsewhere. Text fields are edited with
//! the normal cooked prompts, so the Apple password stays hidden via
//! `util::read_secret`. Panels follow the bordered style of `tui.rs`.

use crate::config::{self, Config, BROWSERS};
use crate::tui::{self, Palette};
use crate::util;
use crate::wrapper;
use crate::youtube;
use std::io::{IsTerminal, Read, Write};
use std::path::Path;

const GREEN: (u8, u8, u8) = (72, 199, 142);
const RED: (u8, u8, u8) = (255, 90, 90);
// Field indexes are shared with the ratatui app (`app.rs`).
pub(crate) const YT_SOURCE: usize = 0;
pub(crate) const YT_BROWSER: usize = 1;
pub(crate) const YT_PROFILE: usize = 2;
pub(crate) const YT_FILE: usize = 3;
pub(crate) const YT_ACTION: usize = 4;
pub(crate) const YT_FIELDS: usize = 5;
pub(crate) const AP_ID: usize = 0;
pub(crate) const AP_PASSWORD: usize = 1;
pub(crate) const AP_CODE: usize = 2;
pub(crate) const AP_ACTION: usize = 3;
pub(crate) const AP_FIELDS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Youtube,
    Apple,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Choice,
    Text,
    Secret,
    Action,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Effect {
    None,
    Edit,
    Activate,
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    None,
    Next,
    Prev,
    Cycle(i32),
    Activate,
    Switch(i32),
    Refresh,
    StartWrapper,
    Backspace,
    Quit,
}

#[derive(Clone, Debug)]
pub struct LoginState {
    // pub(crate): the ratatui app drives the same state/handlers.
    pub(crate) tab: Tab,
    pub(crate) yt_source_file: bool,
    pub(crate) yt_browser_idx: usize,
    pub(crate) yt_profile: String,
    pub(crate) yt_file: String,
    pub(crate) yt_field: usize,
    pub(crate) apple_id: String,
    pub(crate) apple_password: String,
    pub(crate) apple_code: String,
    pub(crate) apple_field: usize,
    pub(crate) challenge_id: Option<String>,
    pub(crate) message: String,
    pub(crate) message_err: bool,
}

impl LoginState {
    pub fn new(cfg: &Config, tab: Tab) -> Self {
        let (name, profile) = match cfg.browser.split_once(':') {
            Some((n, p)) => (n.to_string(), p.to_string()),
            None => (cfg.browser.clone(), String::new()),
        };
        let yt_browser_idx = BROWSERS
            .iter()
            .position(|b| name.eq_ignore_ascii_case(b))
            .unwrap_or(0);
        Self {
            tab,
            yt_source_file: cfg.browser.trim().is_empty()
                && cfg
                    .youtube_cookies_file
                    .as_deref()
                    .is_some_and(|f| !f.trim().is_empty()),
            yt_browser_idx,
            yt_profile: profile,
            yt_file: cfg
                .youtube_cookies_file
                .clone()
                .filter(|f| !f.trim().is_empty())
                .unwrap_or_else(|| "~/cookies.txt".to_string()),
            yt_field: YT_SOURCE,
            apple_id: String::new(),
            apple_password: String::new(),
            apple_code: String::new(),
            apple_field: AP_ID,
            challenge_id: None,
            message: String::new(),
            message_err: false,
        }
    }

    fn set_message(&mut self, msg: impl Into<String>, err: bool) {
        self.message = msg.into();
        self.message_err = err;
    }

    fn yt_enabled(&self, field: usize) -> bool {
        match field {
            YT_BROWSER | YT_PROFILE => !self.yt_source_file,
            YT_FILE => self.yt_source_file,
            _ => true,
        }
    }

    fn ap_enabled(&self, field: usize) -> bool {
        field != AP_CODE || self.challenge_id.is_some()
    }

    fn focused_kind(&self) -> Kind {
        match self.tab {
            Tab::Youtube => match self.yt_field {
                YT_SOURCE | YT_BROWSER => Kind::Choice,
                YT_ACTION => Kind::Action,
                _ => Kind::Text,
            },
            Tab::Apple => match self.apple_field {
                AP_PASSWORD => Kind::Secret,
                AP_ACTION => Kind::Action,
                _ => Kind::Text,
            },
        }
    }

    fn move_field(&mut self, dir: i32) {
        match self.tab {
            Tab::Youtube => {
                let mut f = self.yt_field;
                for _ in 0..YT_FIELDS {
                    f = (f as i32 + dir).rem_euclid(YT_FIELDS as i32) as usize;
                    if self.yt_enabled(f) {
                        break;
                    }
                }
                self.yt_field = f;
            }
            Tab::Apple => {
                let mut f = self.apple_field;
                for _ in 0..AP_FIELDS {
                    f = (f as i32 + dir).rem_euclid(AP_FIELDS as i32) as usize;
                    if self.ap_enabled(f) {
                        break;
                    }
                }
                self.apple_field = f;
            }
        }
    }

    /// `<-`/`->`, space and `h`/`l` on a choice field.
    fn cycle(&mut self, dir: i32) {
        match self.tab {
            Tab::Youtube if !self.yt_source_file && self.yt_field == YT_BROWSER => {
                let n = BROWSERS.len() as i32;
                self.yt_browser_idx = (self.yt_browser_idx as i32 + dir).rem_euclid(n) as usize;
            }
            Tab::Youtube if self.yt_field == YT_SOURCE => {
                self.yt_source_file = !self.yt_source_file;
                if !self.yt_enabled(self.yt_field) {
                    self.yt_field = YT_ACTION;
                }
            }
            _ => {}
        }
    }

    fn switch_tab(&mut self, to: Tab) {
        self.tab = to;
    }

    fn focused_text(&mut self) -> Option<&mut String> {
        match self.tab {
            Tab::Youtube => match self.yt_field {
                YT_PROFILE => Some(&mut self.yt_profile),
                YT_FILE => Some(&mut self.yt_file),
                _ => None,
            },
            Tab::Apple => match self.apple_field {
                AP_ID => Some(&mut self.apple_id),
                AP_PASSWORD => Some(&mut self.apple_password),
                AP_CODE => Some(&mut self.apple_code),
                _ => None,
            },
        }
    }

    /// Write the YouTube choices into the config (browser wins by being the
    /// only source set; `youtube::auth_args` prefers it anyway).
    pub fn apply_youtube(&self, cfg: &mut Config) {
        if self.yt_source_file {
            cfg.browser.clear();
            cfg.youtube_cookies_file = Some(
                config::expand_path(&self.yt_file)
                    .to_string_lossy()
                    .into_owned(),
            );
        } else {
            let name = BROWSERS[self.yt_browser_idx];
            cfg.browser = if self.yt_profile.trim().is_empty() {
                name.to_string()
            } else {
                format!("{name}:{}", self.yt_profile.trim())
            };
            cfg.youtube_cookies_file = None;
        }
    }

    pub fn apply_login_outcome(&mut self, outcome: Result<wrapper::LoginOutcome, String>) {
        match outcome {
            Ok(wrapper::LoginOutcome::Authenticated) => {
                self.challenge_id = None;
                self.apple_password.clear();
                self.apple_code.clear();
                self.apple_field = AP_ACTION;
                self.set_message(
                    "[PASS] Apple session: authenticated — gamdl can use wrapper-v2 for ALAC.",
                    false,
                );
            }
            Ok(wrapper::LoginOutcome::Challenge(id)) => {
                self.challenge_id = Some(id);
                self.apple_password.clear();
                self.apple_field = AP_CODE;
                self.set_message(
                    "Apple sent a 2FA challenge — enter the 6-digit code from your device.",
                    false,
                );
            }
            Err(e) => self.set_message(format!("Login failed: {e}"), true),
        }
    }

    pub fn apply_challenge_outcome(&mut self, outcome: Result<wrapper::ChallengeOutcome, String>) {
        match outcome {
            Ok(wrapper::ChallengeOutcome::Authenticated) => {
                self.challenge_id = None;
                self.apple_code.clear();
                self.apple_field = AP_ACTION;
                self.set_message(
                    "[PASS] Apple session: authenticated — gamdl can use wrapper-v2 for ALAC.",
                    false,
                );
            }
            Ok(wrapper::ChallengeOutcome::NextChallenge(id)) => {
                self.challenge_id = Some(id);
                self.apple_code.clear();
                self.set_message("Apple asked for another 2FA code.", false);
            }
            Ok(wrapper::ChallengeOutcome::Retry(m)) => self.set_message(m, true),
            Err(e) => {
                // wrapper-v2 cleared the challenge (expired, failed, or worker
                // stopped). Return to the login form so a fresh code can start.
                self.challenge_id = None;
                self.apple_code.clear();
                self.apple_field = AP_PASSWORD;
                self.set_message(
                    format!(
                        "Login failed: {e} — enter your password and press Login for a new code."
                    ),
                    true,
                );
            }
        }
    }

    fn dispatch(&mut self, action: Action) -> Effect {
        match action {
            Action::Quit => return Effect::Quit,
            Action::Next => self.move_field(1),
            Action::Prev => self.move_field(-1),
            Action::Cycle(d) => self.cycle(d),
            Action::Switch(d) => {
                let to = if d < 0 { Tab::Youtube } else { Tab::Apple };
                self.switch_tab(to);
            }
            Action::Backspace => {
                if let Some(s) = self.focused_text() {
                    s.pop();
                }
            }
            Action::Activate => match self.focused_kind() {
                Kind::Text | Kind::Secret => return Effect::Edit,
                Kind::Choice => self.cycle(1),
                Kind::Action => return Effect::Activate,
            },
            // Refresh / StartWrapper are handled by the run loop before
            // dispatch, so they never activate the focused field here.
            Action::Refresh | Action::StartWrapper | Action::None => {}
        }
        Effect::None
    }
}

/// Live provider status shown in the panels.
#[derive(Clone, Debug)]
pub struct Status {
    pub yt_dlp: bool,
    pub gamdl: bool,
    pub gamdl_configured: bool,
    pub wrapper_url: String,
    pub wrapper_up: bool,
    pub apple_session: Option<String>,
    pub apple_pending: bool,
}

pub fn refresh_status(cfg: &Config) -> Status {
    let url = wrapper::endpoint_url(cfg);
    let up = wrapper::tcp_up(&url);
    let pending = up && wrapper::pending_challenge_id(&url).is_some();
    Status {
        yt_dlp: util::which("yt-dlp"),
        gamdl: util::which("gamdl"),
        gamdl_configured: wrapper::gamdl_token_or_wrapper_configured(),
        apple_session: if up && !pending {
            wrapper::session_state(&url)
        } else {
            None
        },
        wrapper_url: url,
        wrapper_up: up,
        apple_pending: pending,
    }
}

// ---------------------------------------------------------------- rendering

#[derive(Clone)]
struct Span {
    text: String,
    rgb: Option<(u8, u8, u8)>,
    bold: bool,
}

fn sp(text: impl Into<String>, rgb: Option<(u8, u8, u8)>) -> Span {
    Span {
        text: text.into(),
        rgb,
        bold: false,
    }
}
fn spb(text: impl Into<String>, rgb: (u8, u8, u8)) -> Span {
    Span {
        text: text.into(),
        rgb: Some(rgb),
        bold: true,
    }
}
fn plain_len(spans: &[Span]) -> usize {
    spans.iter().map(|s| s.text.chars().count()).sum()
}
fn paint_span(s: &Span) -> String {
    match s.rgb {
        Some(rgb) => {
            let t = tui::paint(&s.text, rgb);
            if s.bold {
                tui::bold(&t)
            } else {
                t
            }
        }
        None => s.text.clone(),
    }
}
fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else if max <= 1 {
        "…".to_string()
    } else {
        let cut: String = s.chars().take(max - 1).collect();
        format!("{cut}…")
    }
}

fn panel(title: &str, rows: Vec<Vec<Span>>, width: usize, pal: &Palette) -> String {
    let border = pal.accent2;
    let head_plain = format!("╭─ {title} ");
    let dashes = width.saturating_sub(head_plain.chars().count() + 1);
    let mut out = String::new();
    out.push_str(&tui::paint(
        &format!("{head_plain}{}╮", "─".repeat(dashes)),
        border,
    ));
    out.push('\n');
    for row in rows {
        let inner = width.saturating_sub(4);
        let pad = inner.saturating_sub(plain_len(&row));
        out.push_str(&tui::paint("│", border));
        out.push(' ');
        for s in &row {
            out.push_str(&paint_span(s));
        }
        out.push_str(&" ".repeat(pad));
        out.push(' ');
        out.push_str(&tui::paint("│", border));
        out.push('\n');
    }
    out.push_str(&tui::paint(
        &format!("╰{}╯", "─".repeat(width.saturating_sub(2))),
        border,
    ));
    out.push('\n');
    out
}

fn row_label(label: &str, focused: bool, pal: &Palette) -> Vec<Span> {
    let marker = if focused { "▶" } else { " " };
    let rgb = if focused { pal.accent } else { pal.dim };
    vec![
        sp(format!("{marker} "), Some(rgb)),
        spb(
            format!("{label:<10}"),
            if focused { pal.accent2 } else { pal.dim },
        ),
    ]
}

fn dot(ok: bool, pal: &Palette) -> Span {
    if ok {
        sp("●", Some(GREEN))
    } else {
        sp("○", Some(pal.dim))
    }
}

fn field_row(
    _state: &LoginState,
    focused: bool,
    width: usize,
    pal: &Palette,
    label: &str,
    mut value: Vec<Span>,
) -> Vec<Span> {
    let mut row = row_label(label, focused, pal);
    let avail = width.saturating_sub(4 + plain_len(&row) + 1);
    // Shrink the last span if the value would overflow the panel.
    if plain_len(&value) > avail && !value.is_empty() {
        let other_len = plain_len(&value[..value.len() - 1]);
        let last = value.last_mut().expect("non-empty");
        last.text = truncate(&last.text, avail.saturating_sub(other_len));
    }
    row.append(&mut value);
    row
}

pub fn render(
    state: &LoginState,
    cfg: &Config,
    status: &Status,
    pal: &Palette,
    width: usize,
) -> String {
    let mut out = String::new();
    // Header / tabs panel.
    let yt_on = state.tab == Tab::Youtube;
    let tabs = vec![vec![
        if yt_on {
            spb("◆ YouTube Music", pal.accent)
        } else {
            sp("○ YouTube Music", Some(pal.dim))
        },
        sp("   ", None),
        if yt_on {
            sp("○ Apple Music", Some(pal.dim))
        } else {
            spb("◆ Apple Music", pal.accent)
        },
    ]];
    out.push_str(&panel("Bulker — Login", tabs, width, pal));

    match state.tab {
        Tab::Youtube => out.push_str(&panel(
            "YouTube Music — cookies",
            youtube_rows(state, cfg, status, width, pal),
            width,
            pal,
        )),
        Tab::Apple => out.push_str(&panel(
            "Apple Music — wrapper-v2 + gamdl",
            apple_rows(state, cfg, status, width, pal),
            width,
            pal,
        )),
    }

    // Session / message panel.
    let mut rows: Vec<Vec<Span>> = Vec::new();
    if !state.message.is_empty() {
        let rgb = if state.message_err { RED } else { GREEN };
        rows.push(vec![spb(
            truncate(&state.message, width.saturating_sub(6)),
            rgb,
        )]);
    } else {
        rows.push(vec![
            dot(status.yt_dlp, pal),
            sp(
                format!(" yt-dlp{}   ", if status.yt_dlp { "" } else { " missing" }),
                Some(pal.dim),
            ),
            dot(status.gamdl, pal),
            sp(
                format!(" gamdl{}", if status.gamdl { "" } else { " missing" }),
                Some(pal.dim),
            ),
        ]);
    }
    out.push_str(&panel("Session", rows, width, pal));

    let footer = match state.tab {
        Tab::Youtube => "h/l tabs · j/k fields · ←/→ choose · Enter edit/save · r refresh · q back",
        Tab::Apple => "h/l tabs · j/k fields · Enter edit/login · s start · r refresh · q back",
    };
    out.push_str(&tui::paint(
        &truncate(footer, width.saturating_sub(1)),
        pal.dim,
    ));
    out.push('\n');
    out
}

fn youtube_rows(
    state: &LoginState,
    cfg: &Config,
    _status: &Status,
    width: usize,
    pal: &Palette,
) -> Vec<Vec<Span>> {
    let dim = pal.dim;
    let choice = |on: bool, label: &str| {
        if on {
            spb(format!("◉ {label}"), pal.accent2)
        } else {
            sp(format!("○ {label}"), Some(dim))
        }
    };
    let na = |on: bool, text: String| {
        if on {
            sp(text, Some(pal.accent2))
        } else {
            sp(text, Some(dim))
        }
    };
    let profile = if state.yt_profile.trim().is_empty() {
        "(default profile)".to_string()
    } else {
        state.yt_profile.clone()
    };
    let configured = if !cfg.browser.trim().is_empty() {
        vec![
            dot(true, pal),
            sp(format!(" browser: {}", cfg.browser), Some(GREEN)),
        ]
    } else if cfg
        .youtube_cookies_file
        .as_deref()
        .is_some_and(|f| !f.trim().is_empty())
    {
        vec![
            dot(true, pal),
            sp(
                format!(
                    " cookies file: {}",
                    cfg.youtube_cookies_file.as_deref().unwrap()
                ),
                Some(GREEN),
            ),
        ]
    } else {
        vec![
            dot(false, pal),
            sp(
                " none configured — set one below, then Enter on Save",
                Some(dim),
            ),
        ]
    };
    let mut rows = vec![
        field_row(
            state,
            state.yt_field == YT_SOURCE,
            width,
            pal,
            "Source",
            vec![
                choice(!state.yt_source_file, "Browser cookies"),
                sp("  ", None),
                choice(state.yt_source_file, "cookies.txt file"),
            ],
        ),
        field_row(
            state,
            state.yt_field == YT_BROWSER,
            width,
            pal,
            "Browser",
            vec![na(
                !state.yt_source_file,
                format!("▶ {}", BROWSERS[state.yt_browser_idx]),
            )],
        ),
        field_row(
            state,
            state.yt_field == YT_PROFILE,
            width,
            pal,
            "Profile",
            vec![na(!state.yt_source_file, profile)],
        ),
        field_row(
            state,
            state.yt_field == YT_FILE,
            width,
            pal,
            "File",
            vec![na(state.yt_source_file, state.yt_file.clone())],
        ),
        field_row(
            state,
            state.yt_field == YT_ACTION,
            width,
            pal,
            "Action",
            vec![if state.yt_field == YT_ACTION {
                spb("[ Save & verify with yt-dlp ]", pal.accent)
            } else {
                sp("[ Save & verify with yt-dlp ]", Some(dim))
            }],
        ),
        configured,
        vec![sp(
            "Sign in at music.youtube.com in that browser; yt-dlp reads",
            Some(dim),
        )],
        vec![sp(
            "its cookies directly. Bulker stores no cookies.",
            Some(dim),
        )],
    ];
    if state.yt_source_file {
        rows.push(vec![sp(
            "Export a Netscape cookies.txt from your browser first.",
            Some(dim),
        )]);
    }
    rows
}

fn apple_rows(
    state: &LoginState,
    _cfg: &Config,
    status: &Status,
    width: usize,
    pal: &Palette,
) -> Vec<Vec<Span>> {
    let dim = pal.dim;
    let wrapper_row = if status.wrapper_up {
        vec![
            dot(true, pal),
            sp(format!(" {} reachable", status.wrapper_url), Some(GREEN)),
        ]
    } else {
        vec![
            dot(false, pal),
            sp(
                format!(" {} not reachable — press s to start", status.wrapper_url),
                Some(RED),
            ),
        ]
    };
    let session_row = if state.challenge_id.is_some() || status.apple_pending {
        vec![
            sp("◆", Some(pal.accent)),
            sp(" 2FA login pending — finish it here", Some(pal.accent2)),
        ]
    } else {
        match status.apple_session.as_deref() {
            Some("authenticated") => vec![dot(true, pal), sp(" authenticated", Some(GREEN))],
            Some(s) => vec![dot(false, pal), sp(format!(" {s}"), Some(dim))],
            None => vec![
                dot(false, pal),
                sp(" unknown (wrapper not answering)", Some(dim)),
            ],
        }
    };
    let gamdl_row = if !status.gamdl {
        vec![
            dot(false, pal),
            sp(
                " gamdl not installed (uv tool install 'gamdl[widevine]')",
                Some(dim),
            ),
        ]
    } else if status.gamdl_configured {
        vec![
            dot(true, pal),
            sp(" installed · auth/wrapper configured", Some(GREEN)),
        ]
    } else {
        vec![
            dot(false, pal),
            sp(" installed · not configured yet", Some(dim)),
        ]
    };
    let pw = if state.apple_password.is_empty() {
        sp("(empty)", Some(dim))
    } else {
        sp(
            "•".repeat(state.apple_password.chars().count()),
            Some(pal.accent2),
        )
    };
    let code_row = if state.challenge_id.is_some() {
        if state.apple_code.is_empty() {
            sp("(6 digits)", Some(dim))
        } else {
            sp(state.apple_code.clone(), Some(pal.accent2))
        }
    } else {
        sp("(appears after Login, when Apple asks)", Some(dim))
    };
    let action = if state.challenge_id.is_some() {
        "[ Submit 2FA code ]"
    } else {
        "[ Login via wrapper-v2 ]"
    };
    vec![
        field_row(state, false, width, pal, "Wrapper", wrapper_row),
        // session/gamdl rows align under the Wrapper value column (empty label)
        {
            let mut r = row_label("", false, pal);
            r.extend(session_row);
            r
        },
        {
            let mut r = row_label("", false, pal);
            r.extend(gamdl_row);
            r
        },
        field_row(
            state,
            state.apple_field == AP_ID,
            width,
            pal,
            "Apple ID",
            vec![if state.apple_id.is_empty() {
                sp("(empty — Enter to type)", Some(dim))
            } else {
                sp(state.apple_id.clone(), Some(pal.accent2))
            }],
        ),
        field_row(
            state,
            state.apple_field == AP_PASSWORD,
            width,
            pal,
            "Password",
            vec![pw],
        ),
        field_row(
            state,
            state.apple_field == AP_CODE,
            width,
            pal,
            "2FA code",
            vec![code_row],
        ),
        field_row(
            state,
            state.apple_field == AP_ACTION,
            width,
            pal,
            "Action",
            vec![if state.apple_field == AP_ACTION {
                spb(action, pal.accent)
            } else {
                sp(action, Some(dim))
            }],
        ),
        vec![sp(
            "Password goes only to loopback wrapper-v2; never saved.",
            Some(dim),
        )],
        vec![sp(
            "ALAC needs this session; AAC needs gamdl auth.",
            Some(dim),
        )],
    ]
}

// ---------------------------------------------------------------- effects IO

fn edit_focused(state: &mut LoginState) {
    // Cooked mode: empty input keeps the current value, "-" clears it.
    let apply = |current: &str, input: Option<String>, secret: bool| -> String {
        let _ = secret;
        match input {
            Some(v) if v == "-" => String::new(),
            Some(v) if !v.is_empty() => v,
            _ => current.to_string(),
        }
    };
    match state.tab {
        Tab::Youtube => match state.yt_field {
            YT_PROFILE => {
                let cur = state.yt_profile.clone();
                let v = apply(
                    &cur,
                    util::read_line(&format!(
                        "Browser profile [{}] (empty=keep, -=clear): ",
                        if cur.is_empty() { "default" } else { &cur }
                    )),
                    false,
                );
                state.yt_profile = v;
            }
            YT_FILE => {
                let cur = state.yt_file.clone();
                let v = apply(
                    &cur,
                    util::read_line(&format!("Cookies file [{cur}] (empty=keep, -=clear): ")),
                    false,
                );
                if !v.is_empty() {
                    state.yt_file = v;
                }
            }
            _ => {}
        },
        Tab::Apple => match state.apple_field {
            AP_ID => {
                let cur = state.apple_id.clone();
                state.apple_id = apply(
                    &cur,
                    util::read_line(&format!(
                        "Apple ID email [{}] (empty=keep, -=clear): ",
                        if cur.is_empty() { "empty" } else { &cur }
                    )),
                    false,
                )
                .trim()
                .to_string();
            }
            AP_PASSWORD => {
                let cur = state.apple_password.clone();
                state.apple_password = apply(
                    &cur,
                    util::read_secret("Apple ID password (hidden; empty=keep, -=clear): "),
                    true,
                );
            }
            AP_CODE => {
                let cur = state.apple_code.clone();
                let v = apply(
                    &cur,
                    util::read_line("6-digit 2FA code (empty=keep, -=clear): "),
                    false,
                );
                state.apple_code = v.chars().filter(|c| c.is_ascii_digit()).collect();
            }
            _ => {}
        },
    }
}

fn activate(state: &mut LoginState, cfg: &mut Config, path: &Path, status: &mut Status) {
    match state.tab {
        Tab::Youtube => {
            state.apply_youtube(cfg);
            match cfg.save(path) {
                Err(e) => state.set_message(format!("Saved failed: {e}"), true),
                Ok(()) => {
                    println!("Saved {}. Verifying with yt-dlp …", path.display());
                    match youtube::test_auth(cfg) {
                        Ok(title) => state.set_message(format!("[PASS] Saved & verified — yt-dlp sees: {title}"), false),
                        Err(e) => state.set_message(format!("Saved, but verify failed: {e} — check the browser is signed in to music.youtube.com."), true),
                    }
                }
            }
        }
        Tab::Apple => {
            let url = wrapper::endpoint_url(cfg);
            if let Some(challenge) = state.challenge_id.clone().or_else(|| {
                if status.apple_pending {
                    wrapper::pending_challenge_id(&url)
                } else {
                    None
                }
            }) {
                state.challenge_id = Some(challenge.clone());
                let code = state.apple_code.trim().to_string();
                if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
                    state.set_message("Enter exactly 6 digits for the 2FA code.", true);
                    return;
                }
                println!("Submitting 2FA code through wrapper-v2 …");
                let outcome = wrapper::submit_challenge_code(&url, &challenge, &code);
                drop(code);
                state.apply_challenge_outcome(outcome);
            } else {
                if state.apple_id.trim().is_empty() || state.apple_password.is_empty() {
                    state.set_message(
                        "Enter your Apple ID email and password first (Enter on each field).",
                        true,
                    );
                    return;
                }
                println!(
                    "Signing in through wrapper-v2 at {url} … (password is not saved by Bulker)"
                );
                let outcome = wrapper::login_with_credentials(
                    &url,
                    state.apple_id.trim(),
                    &state.apple_password,
                );
                state.apply_login_outcome(outcome);
            }
            *status = refresh_status(cfg);
        }
    }
}

fn start_wrapper(state: &mut LoginState, cfg: &Config, status: &mut Status) {
    let rc = wrapper::run(&["start".to_string()], cfg);
    *status = refresh_status(cfg);
    if rc == 0 && status.wrapper_up {
        state.set_message(
            format!("[PASS] wrapper-v2 reachable at {}", status.wrapper_url),
            false,
        );
    } else {
        state.set_message(
            "Wrapper start failed — check `bulker-rs wrapper logs`.",
            true,
        );
    }
}

// ---------------------------------------------------------------- terminal

fn raw_available() -> bool {
    #[cfg(unix)]
    {
        std::io::stdin().is_terminal() && util::which("stty")
    }
    #[cfg(not(unix))]
    {
        false
    }
}

struct TerminalMode {
    #[cfg(unix)]
    saved: Option<String>,
}

impl TerminalMode {
    fn enter() -> Self {
        #[cfg(unix)]
        {
            // NOTE: `.output()` alone gives the child a null stdin, on
            // which `stty -g` fails — inherit stdin so it sees the tty.
            let saved = std::process::Command::new("stty")
                .arg("-g")
                .stdin(std::process::Stdio::inherit())
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|s| !s.is_empty());
            if saved.is_some() {
                let _ = std::process::Command::new("stty")
                    .args(["-icanon", "-echo", "min", "1", "time", "0"])
                    .status();
            }
            Self { saved }
        }
        #[cfg(not(unix))]
        {
            Self {}
        }
    }
    fn restore(&mut self) {
        #[cfg(unix)]
        {
            if let Some(s) = self.saved.take() {
                let _ = std::process::Command::new("stty").arg(&s).status();
            }
        }
    }
}

impl Drop for TerminalMode {
    fn drop(&mut self) {
        self.restore();
    }
}

fn read_key_byte(input: &mut impl Read) -> Option<u8> {
    let mut b = [0u8; 1];
    input.read_exact(&mut b).ok().map(|()| b[0])
}

/// One keypress in raw mode -> Action. Arrow escape sequences are read inline.
fn read_action(state: &LoginState) -> Action {
    let mut stdin = std::io::stdin().lock();
    let Some(b) = read_key_byte(&mut stdin) else {
        return Action::Quit;
    };
    match b {
        3 => Action::Quit, // Ctrl-C
        b'\r' | b'\n' => Action::Activate,
        b'\t' => Action::Next,
        b'j' => Action::Next,
        b'k' => Action::Prev,
        b'h' | b'l' => {
            if state.focused_kind() == Kind::Choice {
                Action::Cycle(if b == b'h' { -1 } else { 1 })
            } else {
                Action::Switch(if b == b'h' { -1 } else { 1 })
            }
        }
        b'1' => Action::Switch(-1),
        b'2' => Action::Switch(1),
        b'q' | b'Q' => Action::Quit,
        b'r' | b'R' => Action::Refresh,
        b'e' | b'E' => Action::Activate,
        b's' | b'S' => Action::StartWrapper,
        b' ' => Action::Cycle(1),
        0x7f | 0x08 => Action::Backspace,
        0x1b => {
            // Escape sequence: ESC [ A/B/C/D
            let _ = read_key_byte(&mut stdin);
            match read_key_byte(&mut stdin) {
                Some(b'A') => Action::Prev,
                Some(b'B') => Action::Next,
                Some(b'C') => Action::Cycle(1),
                Some(b'D') => Action::Cycle(-1),
                _ => Action::Quit,
            }
        }
        _ => Action::None, // unmapped key: just redraw
    }
}

fn read_action_line(state: &LoginState) -> Action {
    match util::read_line("j/k field · ←/→ or space · Enter edit/confirm · h/l tab · r refresh · s start wrapper (Apple) · q back: ")
        .unwrap_or_default()
        .trim()
        .to_lowercase()
        .as_str()
    {
        "q" | "quit" | "" => Action::Quit,
        "j" | "down" | "tab" | "\t" => Action::Next,
        "k" | "up" => Action::Prev,
        "h" | "left" => {
            if state.focused_kind() == Kind::Choice { Action::Cycle(-1) } else { Action::Switch(-1) }
        }
        "l" | "right" | " " => {
            if state.focused_kind() == Kind::Choice { Action::Cycle(1) } else { Action::Switch(1) }
        }
        "1" => Action::Switch(-1),
        "2" => Action::Switch(1),
        "r" | "refresh" => Action::Refresh,
        "s" | "start" => Action::StartWrapper,
        "enter" | "e" | "edit" => Action::Activate,
        _ => Action::Next,
    }
}

fn term_width() -> usize {
    std::env::var("COLUMNS")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(76)
        .clamp(64, 100)
}

pub fn run(args: &[String], cfg: &mut Config, path: &Path) -> i32 {
    let tab = match args.first().map(String::as_str) {
        None | Some("") => Tab::Youtube,
        Some("youtube" | "yt" | "ytm") => Tab::Youtube,
        Some("apple" | "apple-music" | "gamdl") => Tab::Apple,
        Some("-h" | "--help" | "help") => {
            println!("usage: bulker-rs login [youtube|apple]");
            println!("  youtube  YouTube Music cookies: browser (yt-dlp --cookies-from-browser) or cookies.txt");
            println!("  apple    Apple Music: Apple ID + 2FA through wrapper-v2 for gamdl (ALAC)");
            return 0;
        }
        Some(other) => {
            eprintln!("unknown login target '{other}' (youtube|apple)");
            return 2;
        }
    };
    let theme = tui::theme_from_config(&cfg.theme, cfg.add_apple_codec());
    let pal = tui::palette(theme);
    let mut state = LoginState::new(cfg, tab);
    let mut status = refresh_status(cfg);
    if state.tab == Tab::Apple {
        let url = wrapper::endpoint_url(cfg);
        if let Some(id) = wrapper::pending_challenge_id(&url) {
            state.challenge_id = Some(id);
            state.apple_field = AP_CODE;
        }
    }

    if !std::io::stdin().is_terminal() {
        print!("{}", render(&state, cfg, &status, &pal, term_width()));
        println!("Interactive login needs a terminal. Without one:");
        println!("  YouTube: bulker-rs config set browser firefox   (or: bulker-rs setup)");
        println!("  Apple:   bulker-rs wrapper auth");
        return 1;
    }

    let raw = raw_available();
    let mut mode = TerminalMode::enter();
    let code = loop {
        if raw {
            print!("\x1b[2J\x1b[H");
        }
        print!("{}", render(&state, cfg, &status, &pal, term_width()));
        let _ = std::io::stdout().flush();
        let action = if raw {
            read_action(&state)
        } else {
            read_action_line(&state)
        };
        if action == Action::Refresh {
            status = refresh_status(cfg);
            if state.tab == Tab::Apple && state.challenge_id.is_none() && status.apple_pending {
                if let Some(id) = wrapper::pending_challenge_id(&status.wrapper_url) {
                    state.challenge_id = Some(id);
                    state.apple_field = AP_CODE;
                }
            }
            continue;
        }
        if action == Action::StartWrapper && state.tab == Tab::Apple {
            mode.restore();
            start_wrapper(&mut state, cfg, &mut status);
            mode = TerminalMode::enter();
            continue;
        }
        match state.dispatch(action) {
            Effect::Quit => break 0,
            Effect::None => {}
            Effect::Edit => {
                mode.restore();
                edit_focused(&mut state);
                mode = TerminalMode::enter();
            }
            Effect::Activate => {
                mode.restore();
                activate(&mut state, cfg, path, &mut status);
                mode = TerminalMode::enter();
            }
        }
    };
    mode.restore();
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> (LoginState, Config, Status) {
        let cfg = Config::default();
        let st = LoginState::new(&cfg, Tab::Youtube);
        let status = Status {
            yt_dlp: true,
            gamdl: true,
            gamdl_configured: false,
            wrapper_url: "http://127.0.0.1:8080".into(),
            wrapper_up: false,
            apple_session: Some("logged_out".into()),
            apple_pending: false,
        };
        (st, cfg, status)
    }

    #[test]
    fn youtube_apply_browser_with_profile_clears_file() {
        let (mut st, mut cfg, _) = state();
        st.yt_browser_idx = 1; // chrome
        st.yt_profile = "Default".into();
        cfg.youtube_cookies_file = Some("cookies.txt".into());
        st.apply_youtube(&mut cfg);
        assert_eq!(cfg.browser, "chrome:Default");
        assert_eq!(cfg.youtube_cookies_file, None);
    }

    #[test]
    fn youtube_apply_file_clears_browser() {
        let (mut st, mut cfg, _) = state();
        st.yt_source_file = true;
        st.yt_file = "~/cookies.txt".into();
        cfg.browser = "firefox".into();
        st.apply_youtube(&mut cfg);
        assert!(cfg.browser.is_empty());
        assert!(cfg
            .youtube_cookies_file
            .as_deref()
            .unwrap()
            .ends_with("cookies.txt"));
    }

    #[test]
    fn j_skips_irrelevant_fields() {
        let (mut st, _, _) = state(); // browser source: File is skipped
        st.dispatch(Action::Next); // Source -> Browser
        assert_eq!(st.yt_field, YT_BROWSER);
        st.dispatch(Action::Next);
        assert_eq!(st.yt_field, YT_PROFILE);
        st.dispatch(Action::Next);
        assert_eq!(st.yt_field, YT_ACTION);
        st.yt_source_file = true;
        st.yt_field = YT_SOURCE;
        st.dispatch(Action::Next);
        assert_eq!(st.yt_field, YT_FILE);
    }

    #[test]
    fn apple_j_skips_2fa_until_challenge() {
        let (mut st, _, _) = state();
        st.switch_tab(Tab::Apple);
        st.dispatch(Action::Next);
        assert_eq!(st.apple_field, AP_PASSWORD);
        st.dispatch(Action::Next);
        assert_eq!(st.apple_field, AP_ACTION);
        st.challenge_id = Some("1".into());
        st.apple_field = AP_PASSWORD;
        st.dispatch(Action::Next);
        assert_eq!(st.apple_field, AP_CODE);
    }

    #[test]
    fn h_cycles_choice_but_l_on_text_switches_tab() {
        let (mut st, _, _) = state();
        st.yt_field = YT_BROWSER;
        let before = st.yt_browser_idx;
        st.dispatch(Action::Cycle(1));
        assert_eq!(st.yt_browser_idx, (before + 1) % BROWSERS.len());
        st.yt_field = YT_PROFILE;
        st.dispatch(Action::Switch(1));
        assert_eq!(st.tab, Tab::Apple);
    }

    #[test]
    fn login_challenge_moves_focus_to_2fa_and_clears_password() {
        let (mut st, _, _) = state();
        st.switch_tab(Tab::Apple);
        st.apple_password = "secret".into();
        st.apply_login_outcome(Ok(wrapper::LoginOutcome::Challenge("9".into())));
        assert_eq!(st.challenge_id.as_deref(), Some("9"));
        assert_eq!(st.apple_field, AP_CODE);
        assert!(st.apple_password.is_empty());
        st.apply_challenge_outcome(Ok(wrapper::ChallengeOutcome::Authenticated));
        assert!(st.challenge_id.is_none());
        assert!(st.message.contains("authenticated"));
    }

    #[test]
    fn render_masks_password_and_shows_both_tabs() {
        let (mut st, cfg, status) = state();
        st.switch_tab(Tab::Apple);
        st.apple_password = "hunter2".into();
        st.apple_id = "me@icloud.com".into();
        let pal = tui::palette(tui::Theme::Apple);
        let text = render(&st, &cfg, &status, &pal, 76);
        assert!(text.contains("Apple ID"), "{text}");
        assert!(text.contains("me@icloud.com"), "{text}");
        assert!(text.contains("•••••••"), "{text}");
        assert!(
            !text.contains("hunter2"),
            "password leaked into render:\n{text}"
        );
        assert!(text.contains("YouTube Music") && text.contains("Apple Music"));
        for line in text.lines() {
            assert!(line.chars().count() <= 78, "panel overflow ({line})");
        }
    }

    #[test]
    fn render_youtube_shows_source_and_save_action() {
        let (st, cfg, status) = state();
        let pal = tui::palette(tui::Theme::Youtube);
        let text = render(&st, &cfg, &status, &pal, 76);
        assert!(text.contains("Browser cookies"), "{text}");
        assert!(text.contains("Save & verify"), "{text}");
        assert!(text.contains("q back"), "{text}");
    }
}
