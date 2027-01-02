//! Ratatui TUI application (rewrite of the line menu in `main.rs`).
//!
//! Dependency combo follows cloudflare-speed-cli 1.1.1: ratatui 0.30 +
//! crossterm 0.29 + ratatui-textarea 0.9.5 (textarea 0.9 needs the ratatui
//! 0.30 split crates, so caligula's ratatui 0.26.3 and the ancient `tui`
//! 0.19 are not used; `is-terminal` is std `IsTerminal` now).
//!
//! Screens: menu, login (YouTube cookies / Apple wrapper-v2, reusing
//! `login::LoginState` + the wrapper JSON auth), download, queue, wrapper,
//! convert, and a `?` help overlay. Long-running print-based backends
//! (yt-dlp/gamdl via `engine`, doctor, setup, docker logs) run with the TUI
//! suspended — terminal restored, existing code prints as before, then the
//! TUI resumes. Non-TTY / `NO_COLOR` / `BULKER_TUI=0` falls back to the
//! line menu and the line login screen in `login.rs`.

use crate::config::{Config, BROWSERS};
use crate::engine::{self, DownloadOptions};
use crate::login::{
    self, LoginState, Tab, AP_ACTION, AP_CODE, AP_FIELDS, AP_ID, AP_PASSWORD, YT_ACTION,
    YT_BROWSER, YT_FIELDS, YT_FILE, YT_PROFILE, YT_SOURCE,
};
use crate::tui::{self, Palette};
use crate::{audio, push, queue, setup, util, wrapper, youtube};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::BorderType,
    widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap},
    Frame,
};
use ratatui_textarea::{CursorMove, TextArea};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

const GREEN: (u8, u8, u8) = (184, 187, 38);
const RED: (u8, u8, u8) = (251, 73, 52);
const YT_FORMATS: &[&str] = youtube::FORMATS;
/// Apple Music formats offered in the Download screen. Default AAC first,
/// then one Right key press selects ALAC Lossless.
const APPLE_FORMATS: &[&str] = &[
    "aac",
    "alac-lossless",
    "alac-hires",
    "alac",
    "aac-he",
    "aac-web",
    "aac-he-web",
    "atmos",
    "ac3",
    "aac-binaural",
    "aac-downmix",
    "aac-he-binaural",
    "aac-he-downmix",
];

fn apple_format_label(codec: &str) -> &'static str {
    match codec {
        "alac-lossless" => "ALAC Lossless",
        "alac-hires" => "ALAC Hi-Res Lossless",
        "alac" => "ALAC (auto)",
        "aac" => "AAC 256k",
        "aac-he" => "AAC HE",
        "aac-web" => "AAC Web",
        "aac-he-web" => "AAC HE Web",
        "atmos" => "Dolby Atmos",
        "ac3" => "AC-3",
        "aac-binaural" => "AAC Binaural",
        "aac-downmix" => "AAC Downmix",
        "aac-he-binaural" => "AAC HE Binaural",
        "aac-he-downmix" => "AAC HE Downmix",
        _ => "Apple codec",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Initial {
    Menu,
    Login(Tab),
    /// First run: open the in-TUI setup screen (Settings in setup mode).
    Setup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Menu,
    Login,
    Download,
    Queue,
    Wrapper,
    Convert,
    Settings,
    Provider,
}

// Settings screen: ported from `feature/provider-settings-tabs`
// (settings.rs — Apple/YouTube/General tabs), mapped to dev's TOML config
// keys via `setup::set_config` instead of the old branch's `.env` keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingTab {
    Apple,
    YouTube,
    General,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingKind {
    Choice,
    Bool,
    Text,
}

struct SettingField {
    key: &'static str,
    label: &'static str,
    kind: SettingKind,
}

const APPLE_SETTING_FIELDS: &[SettingField] = &[
    SettingField {
        key: "apple_codec",
        label: "Default codec",
        kind: SettingKind::Choice,
    },
    SettingField {
        key: "apple_priority",
        label: "Codec priority",
        kind: SettingKind::Text,
    },
    SettingField {
        key: "apple_to_flac",
        label: "ALAC to FLAC",
        kind: SettingKind::Bool,
    },
    SettingField {
        key: "wrapper_url",
        label: "wrapper-v2 URL",
        kind: SettingKind::Text,
    },
    SettingField {
        key: "wrapper_dir",
        label: "wrapper-v2 dir",
        kind: SettingKind::Text,
    },
];
const YOUTUBE_SETTING_FIELDS: &[SettingField] = &[
    SettingField {
        key: "browser",
        label: "Browser cookies",
        kind: SettingKind::Choice,
    },
    SettingField {
        key: "youtube_format",
        label: "Audio format",
        kind: SettingKind::Choice,
    },
    SettingField {
        key: "youtube_cookies_file",
        label: "cookies.txt",
        kind: SettingKind::Text,
    },
    SettingField {
        key: "ytdlp_plugin_dir",
        label: "yt-dlp plugins",
        kind: SettingKind::Text,
    },
];
const GENERAL_SETTING_FIELDS: &[SettingField] = &[
    SettingField {
        key: "download_dir",
        label: "Download dir",
        kind: SettingKind::Text,
    },
    SettingField {
        key: "theme",
        label: "Theme",
        kind: SettingKind::Choice,
    },
    SettingField {
        key: "use_aria2c",
        label: "Use aria2c",
        kind: SettingKind::Bool,
    },
    SettingField {
        key: "aria2c_connections",
        label: "aria2c conns",
        kind: SettingKind::Text,
    },
    SettingField {
        key: "adb_device",
        label: "adb device",
        kind: SettingKind::Text,
    },
    SettingField {
        key: "phone_music_dir",
        label: "Phone music dir",
        kind: SettingKind::Text,
    },
    SettingField {
        key: "auto_push",
        label: "Push to phone",
        kind: SettingKind::Bool,
    },
    SettingField {
        key: "allow_duplicates",
        label: "Re-download",
        kind: SettingKind::Bool,
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DlFocus {
    Urls,
    Apple,
    Youtube,
    Phone,
    Start,
}

#[derive(Debug)]
enum External {
    Download {
        urls: Vec<String>,
        format: String,
        apple_codec: String,
    },
    PushPhone,
    QueueRun,
    Convert(String),
    Doctor,
    WrapperStart,
    WrapperRestart,
    WrapperStop,
    WrapperLogs,
}

#[derive(Clone, Copy, Debug)]
enum Blocking {
    YtVerify,
    AppleAuth,
    CancelChallenge,
    CheckWritable,
}

#[derive(Debug)]
enum Flow {
    Continue,
    Quit,
    External(External),
}

const PROVIDER_ACTIONS: &[(&str, &str)] = &[
    (
        "Login YouTube Music",
        "choose browser cookies or cookies.txt and verify with yt-dlp",
    ),
    (
        "Login / re-login Apple Music",
        "Apple ID + 2FA through wrapper-v2 (restarts the login)",
    ),
    (
        "Enter pending 2FA code",
        "finish an Apple 2FA challenge that is already waiting",
    ),
    (
        "Cancel pending 2FA",
        "abort the waiting wrapper-v2 challenge",
    ),
    (
        "Check download folder writable",
        "test-write a probe file in download_dir",
    ),
    ("Verify YouTube login", "ask yt-dlp which account it sees"),
    ("Start wrapper-v2 (Docker)", "docker compose up -d"),
    ("Restart wrapper-v2 container", "docker compose restart"),
    (
        "Stop wrapper-v2",
        "docker compose stop (keeps the Apple session)",
    ),
    ("Wrapper logs", "last 100 lines of the wrapper-v2 container"),
    (
        "Open provider settings",
        "Apple / YouTube / General config tabs",
    ),
    ("Refresh status", "re-check wrapper, session and tools"),
];

const MENU: &[(&str, &str)] = &[
    ("Download music", "best source quality (yt-dlp / gamdl)"),
    ("Queue", "resume after network loss"),
    ("Convert", "lossless ALAC/M4A to FLAC"),
    ("Wrapper-v2", "Apple ALAC / Hi-Res Lossless"),
    ("Login", "YouTube cookies / Apple Music"),
    (
        "Providers & accounts",
        "connect, login, 2FA, Docker wrapper, checks",
    ),
    ("Settings", "provider & general config (config.toml)"),
    ("Doctor", "check tools and auth"),
    ("Setup", "guided setup"),
    ("Theme", "cycle terminal palette"),
    ("Quit", "leave Bulker"),
];

pub struct App {
    cfg: Config,
    path: PathBuf,
    screen: Screen,
    menu_idx: usize,
    // Login
    login: LoginState,
    status: login::Status,
    yt_profile_area: TextArea<'static>,
    yt_file_area: TextArea<'static>,
    apple_id_area: TextArea<'static>,
    apple_pw_area: TextArea<'static>,
    apple_code_area: TextArea<'static>,
    // Download
    download_area: TextArea<'static>,
    download_focus: DlFocus,
    dl_format_idx: usize,
    dl_apple_idx: usize,
    dl_phone_edit: Option<TextArea<'static>>,
    // Queue
    queue_items: Vec<String>,
    queue_idx: usize,
    queue_add_area: TextArea<'static>,
    queue_add_focus: bool,
    // Convert
    convert_area: TextArea<'static>,
    // Settings
    settings_tab: SettingTab,
    settings_idx: usize,
    settings_edit_area: Option<TextArea<'static>>,
    /// True while the first-run setup is open; config saves on finish only.
    onboarding: bool,
    // Provider & account screen
    provider_idx: usize,
    provider_writable: Option<bool>,
    help: bool,
    pending: Option<Blocking>,
    message: String,
    message_err: bool,
}

fn make_area(content: &str, placeholder: &str) -> TextArea<'static> {
    let mut area = TextArea::new(vec![content.to_string()]);
    area.set_placeholder_text(placeholder);
    area.set_cursor_line_style(Style::default());
    area.move_cursor(CursorMove::End);
    area
}

fn area_line(area: &TextArea) -> String {
    area.lines().first().cloned().unwrap_or_default()
}

impl App {
    pub fn new(cfg: Config, path: PathBuf, initial: Initial) -> Self {
        let tab = match initial {
            Initial::Menu | Initial::Setup => Tab::Youtube,
            Initial::Login(t) => t,
        };
        let state = LoginState::new(&cfg, tab);
        let status = login::refresh_status(&cfg);
        let onboarding = matches!(initial, Initial::Setup);
        let mut app = Self {
            screen: match initial {
                Initial::Menu => Screen::Menu,
                Initial::Login(_) => Screen::Login,
                Initial::Setup => Screen::Settings,
            },
            menu_idx: 0,
            yt_profile_area: make_area(&state.yt_profile, "(default profile)"),
            yt_file_area: make_area(&state.yt_file, "~/cookies.txt"),
            apple_id_area: make_area("", "you@icloud.com"),
            apple_pw_area: make_area("", "Apple ID password"),
            apple_code_area: make_area("", "6-digit code"),
            download_area: {
                let mut a = TextArea::default();
                a.set_placeholder_text("Paste URL(s), one per line");
                a.set_cursor_line_style(Style::default());
                a
            },
            download_focus: DlFocus::Urls,
            dl_phone_edit: None,
            dl_format_idx: YT_FORMATS
                .iter()
                .position(|f| *f == cfg.youtube_format)
                .unwrap_or(0),
            dl_apple_idx: APPLE_FORMATS
                .iter()
                .position(|f| *f == cfg.apple_codec)
                .unwrap_or(0),
            queue_items: Vec::new(),
            queue_idx: 0,
            queue_add_focus: false,
            queue_add_area: make_area("", "https://… (Enter adds)"),
            convert_area: make_area("", "~/MusicDownloads/apple/song.m4a"),
            settings_tab: if onboarding {
                SettingTab::General
            } else {
                SettingTab::Apple
            },
            settings_idx: 0,
            settings_edit_area: None,
            onboarding,
            provider_idx: 0,
            provider_writable: None,
            help: false,
            pending: None,
            message: String::new(),
            message_err: false,
            login: state,
            status,
            cfg,
            path,
        };
        if app.login.tab == Tab::Apple {
            app.sync_pending_challenge();
        }
        app
    }

    fn palette(&self) -> Palette {
        tui::palette(tui::theme_from_config(
            &self.cfg.theme,
            self.cfg.add_apple_codec(),
        ))
    }

    fn set_msg(&mut self, msg: impl Into<String>, err: bool) {
        self.message = msg.into();
        self.message_err = err;
    }

    fn refresh(&mut self) {
        self.status = login::refresh_status(&self.cfg);
    }

    fn sync_pending_challenge(&mut self) {
        if self.login.challenge_id.is_none() && self.status.apple_pending {
            if let Some(id) = wrapper::pending_challenge_id(&self.status.wrapper_url) {
                self.login.challenge_id = Some(id);
                self.login.apple_field = AP_CODE;
            }
        }
    }

    fn goto_menu(&mut self) {
        self.screen = Screen::Menu;
        self.refresh();
    }

    // ------------------------------------------------------------- keys

    fn handle_key(&mut self, key: KeyEvent) -> Flow {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return Flow::Quit;
        }
        if self.help {
            if matches!(
                key.code,
                KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q')
            ) {
                self.help = false;
            }
            return Flow::Continue;
        }
        if key.code == KeyCode::Char('?') && !self.typing() {
            self.help = true;
            return Flow::Continue;
        }
        match self.screen {
            Screen::Menu => self.on_menu_key(key),
            Screen::Login => self.on_login_key(key),
            Screen::Download => self.on_download_key(key),
            Screen::Queue => self.on_queue_key(key),
            Screen::Wrapper => self.on_wrapper_key(key),
            Screen::Convert => self.on_convert_key(key),
            Screen::Settings => self.on_settings_key(key),
            Screen::Provider => self.on_provider_key(key),
        }
    }

    /// True when printable keys go into a text field (so `?`/nav differ).
    fn typing(&self) -> bool {
        match self.screen {
            Screen::Login => matches!(self.login_kind(), Kind::Text | Kind::Secret),
            Screen::Download => {
                self.download_focus == DlFocus::Urls || self.dl_phone_edit.is_some()
            }
            Screen::Queue => self.queue_add_focus,
            Screen::Convert => true,
            Screen::Settings => self.settings_edit_area.is_some(),
            _ => false,
        }
    }

    fn on_menu_key(&mut self, key: KeyEvent) -> Flow {
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => self.menu_idx = (self.menu_idx + 1) % MENU.len(),
            KeyCode::Up | KeyCode::Char('k') => {
                self.menu_idx = (self.menu_idx + MENU.len() - 1) % MENU.len()
            }
            KeyCode::Char('q') => return Flow::Quit,
            KeyCode::Enter => {
                return match self.menu_idx {
                    0 => {
                        self.screen = Screen::Download;
                        Flow::Continue
                    }
                    1 => {
                        self.queue_items = queue::items();
                        self.queue_idx = 0;
                        self.queue_add_focus = false;
                        self.screen = Screen::Queue;
                        Flow::Continue
                    }
                    2 => {
                        self.screen = Screen::Convert;
                        Flow::Continue
                    }
                    3 => {
                        self.refresh();
                        self.screen = Screen::Wrapper;
                        Flow::Continue
                    }
                    4 => {
                        self.refresh();
                        self.sync_pending_challenge();
                        self.screen = Screen::Login;
                        Flow::Continue
                    }
                    5 => {
                        self.refresh();
                        self.sync_pending_challenge();
                        self.provider_idx = 0;
                        self.screen = Screen::Provider;
                        Flow::Continue
                    }
                    6 => {
                        self.onboarding = false;
                        self.screen = Screen::Settings;
                        Flow::Continue
                    }
                    7 => Flow::External(External::Doctor),
                    8 => {
                        // Guided setup runs inside the TUI (Settings in setup mode).
                        self.onboarding = true;
                        self.settings_tab = SettingTab::General;
                        self.settings_idx = 0;
                        self.settings_edit_area = None;
                        self.screen = Screen::Settings;
                        Flow::Continue
                    }
                    9 => {
                        self.cycle_theme();
                        Flow::Continue
                    }
                    _ => Flow::Quit,
                };
            }
            _ => {}
        }
        Flow::Continue
    }

    fn cycle_theme(&mut self) {
        let next = match self.cfg.theme.as_str() {
            "apple" => "youtube",
            "youtube" => "auto",
            _ => "apple",
        };
        self.cfg.theme = next.to_string();
        match self.cfg.save(&self.path) {
            Ok(()) => self.set_msg(format!("Theme set to {next}."), false),
            Err(e) => self.set_msg(format!("Could not save theme: {e}"), true),
        }
    }

    // ---- login ----

    fn login_kind(&self) -> Kind {
        match self.login.tab {
            Tab::Youtube => match self.login.yt_field {
                YT_SOURCE | YT_BROWSER => Kind::Choice,
                YT_ACTION => Kind::Action,
                _ => Kind::Text,
            },
            Tab::Apple => match self.login.apple_field {
                AP_PASSWORD => Kind::Secret,
                AP_ACTION => Kind::Action,
                _ => Kind::Text,
            },
        }
    }

    fn login_enabled(&self, field: usize) -> bool {
        match self.login.tab {
            Tab::Youtube => match field {
                YT_BROWSER | YT_PROFILE => !self.login.yt_source_file,
                YT_FILE => self.login.yt_source_file,
                _ => true,
            },
            Tab::Apple => field != AP_CODE || self.login.challenge_id.is_some(),
        }
    }

    fn login_move(&mut self, dir: i32) {
        match self.login.tab {
            Tab::Youtube => {
                let mut f = self.login.yt_field;
                for _ in 0..YT_FIELDS {
                    f = (f as i32 + dir).rem_euclid(YT_FIELDS as i32) as usize;
                    if self.login_enabled(f) {
                        break;
                    }
                }
                self.login.yt_field = f;
            }
            Tab::Apple => {
                let mut f = self.login.apple_field;
                for _ in 0..AP_FIELDS {
                    f = (f as i32 + dir).rem_euclid(AP_FIELDS as i32) as usize;
                    if self.login_enabled(f) {
                        break;
                    }
                }
                self.login.apple_field = f;
            }
        }
    }

    fn login_cycle(&mut self, dir: i32) {
        match self.login.tab {
            Tab::Youtube if !self.login.yt_source_file && self.login.yt_field == YT_BROWSER => {
                let n = BROWSERS.len() as i32;
                self.login.yt_browser_idx =
                    (self.login.yt_browser_idx as i32 + dir).rem_euclid(n) as usize;
            }
            Tab::Youtube if self.login.yt_field == YT_SOURCE => {
                self.login.yt_source_file = !self.login.yt_source_file;
            }
            _ => {}
        }
    }

    fn login_sync_from_areas(&mut self) {
        self.login.yt_profile = area_line(&self.yt_profile_area);
        self.login.yt_file = area_line(&self.yt_file_area);
        self.login.apple_id = area_line(&self.apple_id_area);
        self.login.apple_password = area_line(&self.apple_pw_area);
        self.login.apple_code = area_line(&self.apple_code_area)
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect();
    }

    fn on_login_key(&mut self, key: KeyEvent) -> Flow {
        let kind = self.login_kind();
        // Focus movement works everywhere (single-line fields).
        match key.code {
            KeyCode::Tab | KeyCode::Down => {
                self.login_move(1);
                return Flow::Continue;
            }
            KeyCode::BackTab | KeyCode::Up => {
                self.login_move(-1);
                return Flow::Continue;
            }
            KeyCode::Esc => {
                self.goto_menu();
                return Flow::Continue;
            }
            _ => {}
        }
        if kind != Kind::Text && kind != Kind::Secret {
            match key.code {
                KeyCode::Char('j') => {
                    self.login_move(1);
                    return Flow::Continue;
                }
                KeyCode::Char('k') => {
                    self.login_move(-1);
                    return Flow::Continue;
                }
                KeyCode::Char('q') => {
                    self.goto_menu();
                    return Flow::Continue;
                }
                KeyCode::Char('1') => {
                    self.login.tab = Tab::Youtube;
                    return Flow::Continue;
                }
                KeyCode::Char('2') => {
                    self.login.tab = Tab::Apple;
                    self.sync_pending_challenge();
                    return Flow::Continue;
                }
                KeyCode::Char('h') if kind == Kind::Choice => {
                    self.login_cycle(-1);
                    return Flow::Continue;
                }
                KeyCode::Char('l') if kind == Kind::Choice => {
                    self.login_cycle(1);
                    return Flow::Continue;
                }
                KeyCode::Char('r') => {
                    self.refresh();
                    return Flow::Continue;
                }
                KeyCode::Left if kind == Kind::Choice => {
                    self.login_cycle(-1);
                    return Flow::Continue;
                }
                KeyCode::Right if kind == Kind::Choice => {
                    self.login_cycle(1);
                    return Flow::Continue;
                }
                KeyCode::Char(' ') if kind == Kind::Choice => {
                    self.login_cycle(1);
                    return Flow::Continue;
                }
                _ => {}
            }
            if key.code != KeyCode::Enter {
                return Flow::Continue;
            }
        }
        // Enter: edit-fields advance, choices cycle, action executes.
        if key.code == KeyCode::Enter {
            match kind {
                Kind::Text | Kind::Secret => {
                    self.login_move(1);
                    return Flow::Continue;
                }
                Kind::Choice => {
                    self.login_cycle(1);
                    return Flow::Continue;
                }
                Kind::Action => {
                    self.login_sync_from_areas();
                    match self.login.tab {
                        Tab::Youtube => {
                            self.set_msg("Verifying with yt-dlp …", false);
                            self.pending = Some(Blocking::YtVerify);
                        }
                        Tab::Apple => {
                            self.set_msg("Signing in through wrapper-v2 …", false);
                            self.pending = Some(Blocking::AppleAuth);
                        }
                    }
                    return Flow::Continue;
                }
            }
        }
        // Text editing into the focused textarea.
        let area = match self.login.tab {
            Tab::Youtube if self.login.yt_field == YT_PROFILE => Some(&mut self.yt_profile_area),
            Tab::Youtube if self.login.yt_field == YT_FILE => Some(&mut self.yt_file_area),
            Tab::Apple if self.login.apple_field == AP_ID => Some(&mut self.apple_id_area),
            Tab::Apple if self.login.apple_field == AP_PASSWORD => Some(&mut self.apple_pw_area),
            Tab::Apple if self.login.apple_field == AP_CODE => Some(&mut self.apple_code_area),
            _ => None,
        };
        if let Some(area) = area {
            area.input(key);
            self.login_sync_from_areas();
        }
        Flow::Continue
    }

    fn execute_blocking(&mut self, action: Blocking) {
        match action {
            Blocking::YtVerify => {
                self.login.apply_youtube(&mut self.cfg);
                match self.cfg.save(&self.path) {
                    Err(e) => self.set_msg(format!("Save failed: {e}"), true),
                    Ok(()) => match youtube::test_auth(&self.cfg) {
                        Ok(title) => self.set_msg(
                            format!("[PASS] Saved & verified — yt-dlp sees: {title}"), false),
                        Err(e) => self.set_msg(format!(
                            "Saved, but verify failed: {e} — check the browser is signed in to music.youtube.com."), true),
                    },
                }
            }
            Blocking::CancelChallenge => {
                let url = wrapper::endpoint_url(&self.cfg);
                let id = self
                    .login
                    .challenge_id
                    .clone()
                    .or_else(|| wrapper::pending_challenge_id(&url));
                match id {
                    Some(id) => {
                        wrapper::cancel_challenge(&url, &id);
                        self.login.challenge_id = None;
                        self.login.apple_code.clear();
                        self.login.apple_field = AP_PASSWORD;
                        self.apple_code_area = make_area("", "6-digit code");
                        self.set_msg(
                            "Cancelled the pending Apple 2FA challenge. Enter your password and press Login for a new code.",
                            false,
                        );
                    }
                    None => self.set_msg("No 2FA challenge is pending.", true),
                }
                self.refresh();
            }
            Blocking::CheckWritable => {
                let dir = self.cfg.download_dir();
                match check_writable(&dir) {
                    Ok(()) => {
                        self.provider_writable = Some(true);
                        self.set_msg(
                            format!("Download folder is writable: {}", dir.display()),
                            false,
                        );
                    }
                    Err(e) => {
                        self.provider_writable = Some(false);
                        self.set_msg(format!("Download folder is NOT writable: {e}"), true);
                    }
                }
            }
            Blocking::AppleAuth => {
                let url = wrapper::endpoint_url(&self.cfg);
                if let Some(challenge) = self.login.challenge_id.clone() {
                    let code = self.login.apple_code.trim().to_string();
                    if code.is_empty() {
                        // Empty code cancels the pending challenge and returns
                        // to the login form so Apple can send a fresh code.
                        wrapper::cancel_challenge(&url, &challenge);
                        self.login.challenge_id = None;
                        self.login.apple_code.clear();
                        self.login.apple_field = AP_PASSWORD;
                        self.apple_code_area = make_area("", "6-digit code");
                        self.set_msg(
                            "Cancelled the pending Apple 2FA challenge. Enter your password and press Login for a new code.",
                            false,
                        );
                        self.refresh();
                        return;
                    }
                    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
                        self.set_msg("Enter exactly 6 digits for the 2FA code.", true);
                        return;
                    }
                    let outcome = wrapper::submit_challenge_code(&url, &challenge, &code);
                    self.login.apply_challenge_outcome(outcome);
                    self.apple_code_area = make_area("", "6-digit code");
                } else {
                    if self.login.apple_id.trim().is_empty() || self.login.apple_password.is_empty()
                    {
                        self.set_msg("Enter your Apple ID email and password first.", true);
                        return;
                    }
                    let outcome = wrapper::login_with_credentials(
                        &url,
                        self.login.apple_id.trim(),
                        &self.login.apple_password,
                    );
                    self.login.apply_login_outcome(outcome);
                    // Password field must not retain the secret after a try.
                    self.apple_pw_area = make_area("", "Apple ID password");
                    self.apple_code_area = make_area("", "6-digit code");
                }
                self.set_msg(self.login.message.clone(), self.login.message_err);
                self.refresh();
                self.sync_pending_challenge();
            }
        }
    }

    // ---- providers & accounts ----

    fn open_login(&mut self, tab: Tab) -> Flow {
        self.refresh();
        self.login.tab = tab;
        if tab == Tab::Apple {
            self.sync_pending_challenge();
        }
        self.screen = Screen::Login;
        Flow::Continue
    }

    fn provider_action(&mut self, idx: usize) -> Flow {
        match idx {
            0 => self.open_login(Tab::Youtube),
            1 => {
                // Login button for Apple: restart the login flow (keeps a pending challenge).
                self.open_login(Tab::Apple)
            }
            2 => {
                self.refresh();
                self.sync_pending_challenge();
                if self.login.challenge_id.is_some() || self.status.apple_pending {
                    self.login.tab = Tab::Apple;
                    self.login.apple_field = AP_CODE;
                    self.screen = Screen::Login;
                    self.set_msg(
                        "Enter the 6-digit 2FA code, then press Enter on Action.",
                        false,
                    );
                } else {
                    self.set_msg(
                        "No Apple 2FA challenge is pending. Start a new Apple login first.",
                        true,
                    );
                }
                Flow::Continue
            }
            3 => {
                self.refresh();
                if self.status.apple_pending || self.login.challenge_id.is_some() {
                    self.set_msg("Cancelling the pending 2FA challenge …", false);
                    self.pending = Some(Blocking::CancelChallenge);
                } else {
                    self.set_msg("No 2FA challenge is pending.", true);
                }
                Flow::Continue
            }
            4 => {
                self.set_msg("Checking download folder …", false);
                self.pending = Some(Blocking::CheckWritable);
                Flow::Continue
            }
            5 => {
                self.login = LoginState::new(&self.cfg, Tab::Youtube);
                self.set_msg("Verifying YouTube login with yt-dlp …", false);
                self.pending = Some(Blocking::YtVerify);
                Flow::Continue
            }
            6 => Flow::External(External::WrapperStart),
            7 => Flow::External(External::WrapperRestart),
            8 => Flow::External(External::WrapperStop),
            9 => Flow::External(External::WrapperLogs),
            10 => {
                self.screen = Screen::Settings;
                Flow::Continue
            }
            11 => {
                self.refresh();
                self.sync_pending_challenge();
                self.set_msg("Provider status refreshed.", false);
                Flow::Continue
            }
            _ => Flow::Continue,
        }
    }

    fn on_provider_key(&mut self, key: KeyEvent) -> Flow {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => self.goto_menu(),
            KeyCode::Down | KeyCode::Char('j') => {
                self.provider_idx = (self.provider_idx + 1) % PROVIDER_ACTIONS.len();
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.provider_idx =
                    (self.provider_idx + PROVIDER_ACTIONS.len() - 1) % PROVIDER_ACTIONS.len();
            }
            KeyCode::Enter => return self.provider_action(self.provider_idx),
            KeyCode::Char('1') => return self.provider_action(0),
            KeyCode::Char('2') => return self.provider_action(1),
            KeyCode::Char('3') => return self.provider_action(2),
            KeyCode::Char('c') => return self.provider_action(4),
            KeyCode::Char('v') => return self.provider_action(5),
            KeyCode::Char('w') => return self.provider_action(6),
            KeyCode::Char('x') => return self.provider_action(8),
            KeyCode::Char('l') => return self.provider_action(9),
            KeyCode::Char('r') => return self.provider_action(11),
            _ => {}
        }
        Flow::Continue
    }

    // ---- download ----

    fn on_download_key(&mut self, key: KeyEvent) -> Flow {
        // Phone folder editor on the Download screen.
        if self.dl_phone_edit.is_some() {
            match key.code {
                KeyCode::Esc => {
                    self.dl_phone_edit = None;
                    return Flow::Continue;
                }
                KeyCode::Enter => {
                    let value = self
                        .dl_phone_edit
                        .as_ref()
                        .map(area_line)
                        .unwrap_or_default();
                    self.dl_phone_edit = None;
                    self.apply_setting("phone_music_dir", value.trim());
                    return Flow::Continue;
                }
                _ => {
                    if let Some(area) = self.dl_phone_edit.as_mut() {
                        area.input(key);
                    }
                    return Flow::Continue;
                }
            }
        }
        let start = key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('s');
        match key.code {
            KeyCode::Esc => {
                self.goto_menu();
                return Flow::Continue;
            }
            KeyCode::Char('p') if self.download_focus != DlFocus::Urls => {
                return Flow::External(External::PushPhone);
            }
            KeyCode::Char('r') if self.download_focus != DlFocus::Urls => {
                let next = !self.cfg.allow_duplicates;
                self.apply_setting("allow_duplicates", if next { "true" } else { "false" });
                return Flow::Continue;
            }
            KeyCode::Tab | KeyCode::BackTab => {
                self.download_focus = match (self.download_focus, key.code) {
                    (DlFocus::Urls, KeyCode::Tab) => DlFocus::Apple,
                    (DlFocus::Apple, KeyCode::Tab) => DlFocus::Youtube,
                    (DlFocus::Youtube, KeyCode::Tab) => DlFocus::Phone,
                    (DlFocus::Phone, KeyCode::Tab) => DlFocus::Start,
                    (DlFocus::Start, KeyCode::Tab) => DlFocus::Urls,
                    (DlFocus::Urls, _) => DlFocus::Start,
                    (DlFocus::Apple, _) => DlFocus::Urls,
                    (DlFocus::Youtube, _) => DlFocus::Apple,
                    (DlFocus::Phone, _) => DlFocus::Youtube,
                    (DlFocus::Start, _) => DlFocus::Phone,
                };
                return Flow::Continue;
            }
            _ => {}
        }
        if start || (self.download_focus == DlFocus::Start && key.code == KeyCode::Enter) {
            let urls: Vec<String> = self
                .download_area
                .lines()
                .iter()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect();
            if urls.is_empty() {
                self.set_msg("Paste at least one URL first.", true);
                return Flow::Continue;
            }
            return Flow::External(External::Download {
                urls,
                format: YT_FORMATS[self.dl_format_idx].to_string(),
                apple_codec: APPLE_FORMATS[self.dl_apple_idx].to_string(),
            });
        }
        match self.download_focus {
            DlFocus::Urls => {
                self.download_area.input(key);
            }
            DlFocus::Apple => match key.code {
                KeyCode::Left | KeyCode::Char('h') => {
                    let n = APPLE_FORMATS.len() as i32;
                    self.dl_apple_idx = (self.dl_apple_idx as i32 - 1).rem_euclid(n) as usize;
                    self.save_apple_format();
                }
                KeyCode::Right | KeyCode::Char('l') | KeyCode::Char(' ') => {
                    self.dl_apple_idx = (self.dl_apple_idx + 1) % APPLE_FORMATS.len();
                    self.save_apple_format();
                }
                _ => {}
            },
            DlFocus::Youtube => match key.code {
                KeyCode::Left | KeyCode::Char('h') => {
                    let n = YT_FORMATS.len() as i32;
                    self.dl_format_idx = (self.dl_format_idx as i32 - 1).rem_euclid(n) as usize;
                    self.save_youtube_format();
                }
                KeyCode::Right | KeyCode::Char('l') | KeyCode::Char(' ') => {
                    self.dl_format_idx = (self.dl_format_idx + 1) % YT_FORMATS.len();
                    self.save_youtube_format();
                }
                _ => {}
            },
            DlFocus::Phone => match key.code {
                KeyCode::Left
                | KeyCode::Char('h')
                | KeyCode::Right
                | KeyCode::Char('l')
                | KeyCode::Char(' ') => {
                    let next = !self.cfg.auto_push;
                    self.apply_setting("auto_push", if next { "true" } else { "false" });
                }
                KeyCode::Enter => {
                    self.dl_phone_edit = Some(make_area(
                        &self.cfg.phone_music_dir,
                        "/storage/emulated/0/Music",
                    ));
                }
                _ => {}
            },
            DlFocus::Start => {}
        }
        Flow::Continue
    }

    /// Apple codec chosen on the Download screen. Clears codec priority so
    /// the chosen codec (for example ALAC Lossless) really applies, and saves it.
    fn save_apple_format(&mut self) {
        let codec = APPLE_FORMATS[self.dl_apple_idx].to_string();
        self.cfg.apple_codec = codec.clone();
        self.cfg.apple_priority = None;
        // Choosing ALAC on the Download screen keeps the original ALAC file;
        // it does not transcode to FLAC.
        if codec.starts_with("alac") {
            self.cfg.apple_to_flac = false;
        }
        match self.cfg.save(&self.path) {
            Ok(()) => self.set_msg(
                format!(
                    "Apple Music format: {}{}",
                    apple_format_label(&codec),
                    if codec.starts_with("alac") && !self.cfg.apple_to_flac {
                        " (ALAC kept, no FLAC)"
                    } else {
                        ""
                    }
                ),
                false,
            ),
            Err(e) => self.set_msg(format!("Could not save config: {e}"), true),
        }
    }

    fn save_youtube_format(&mut self) {
        let fmt = YT_FORMATS[self.dl_format_idx].to_string();
        self.cfg.youtube_format = fmt.clone();
        match self.cfg.save(&self.path) {
            Ok(()) => self.set_msg(format!("YouTube Music format: {fmt}"), false),
            Err(e) => self.set_msg(format!("Could not save config: {e}"), true),
        }
    }

    // ---- queue ----

    fn reload_queue(&mut self) {
        self.queue_items = queue::items();
        if self.queue_idx >= self.queue_items.len() && !self.queue_items.is_empty() {
            self.queue_idx = self.queue_items.len() - 1;
        }
    }

    fn on_queue_key(&mut self, key: KeyEvent) -> Flow {
        if self.queue_add_focus {
            match key.code {
                KeyCode::Esc => {
                    self.queue_add_focus = false;
                    return Flow::Continue;
                }
                KeyCode::Enter => {
                    let url = area_line(&self.queue_add_area);
                    let label = queue::label(&url);
                    match queue::add_urls(std::slice::from_ref(&url), self.cfg.allow_duplicates) {
                        Ok((added, skipped)) => {
                            if added > 0 {
                                self.set_msg(
                                    format!(
                                        "Pasted — resolving and showing song in queue: {label}"
                                    ),
                                    false,
                                );
                            } else if skipped > 0 && !self.cfg.allow_duplicates {
                                self.set_msg(
                                    format!(
                                        "Already in queue: {label}. Press r on Download to allow re-download / duplicates."
                                    ),
                                    true,
                                );
                            } else {
                                self.set_msg(
                                    format!("Queue: {added} added, {skipped} skipped."),
                                    true,
                                );
                            }
                            self.queue_add_area = make_area("", "https://… (Enter adds)");
                        }
                        Err(e) => self.set_msg(format!("Queue add failed: {e}"), true),
                    }
                    self.reload_queue();
                    self.queue_add_focus = false;
                    return Flow::Continue;
                }
                _ => {
                    self.queue_add_area.input(key);
                    return Flow::Continue;
                }
            }
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => self.goto_menu(),
            KeyCode::Down | KeyCode::Char('j') => {
                if !self.queue_items.is_empty() {
                    self.queue_idx = (self.queue_idx + 1) % self.queue_items.len();
                }
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if !self.queue_items.is_empty() {
                    self.queue_idx =
                        (self.queue_idx + self.queue_items.len() - 1) % self.queue_items.len();
                }
            }
            KeyCode::Char('a') => self.queue_add_focus = true,
            KeyCode::Char('d') => match queue::remove_at(self.queue_idx) {
                Ok(true) => {
                    self.set_msg("Removed selected queue item.", false);
                    self.reload_queue();
                }
                Ok(false) => self.set_msg("Queue is empty / nothing selected.", true),
                Err(e) => self.set_msg(format!("Remove failed: {e}"), true),
            },
            KeyCode::Char('c') => match queue::clear_all() {
                Ok(()) => {
                    self.set_msg("Queue cleared.", false);
                    self.reload_queue();
                }
                Err(e) => self.set_msg(format!("Clear failed: {e}"), true),
            },
            KeyCode::Char('r') => return Flow::External(External::QueueRun),
            _ => {}
        }
        Flow::Continue
    }

    // ---- wrapper / convert ----

    fn on_wrapper_key(&mut self, key: KeyEvent) -> Flow {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => self.goto_menu(),
            KeyCode::Char('s') => return Flow::External(External::WrapperStart),
            KeyCode::Char('x') => return Flow::External(External::WrapperStop),
            KeyCode::Char('l') => return Flow::External(External::WrapperLogs),
            KeyCode::Char('r') => {
                self.refresh();
                self.set_msg("Wrapper status refreshed.", false);
            }
            KeyCode::Char('a') => {
                self.login.tab = Tab::Apple;
                self.sync_pending_challenge();
                self.screen = Screen::Login;
            }
            _ => {}
        }
        Flow::Continue
    }

    fn on_convert_key(&mut self, key: KeyEvent) -> Flow {
        match key.code {
            KeyCode::Esc => {
                self.goto_menu();
                Flow::Continue
            }
            KeyCode::Enter => {
                let p = area_line(&self.convert_area).trim().to_string();
                if p.is_empty() {
                    self.set_msg("Enter a file or folder path first.", true);
                    Flow::Continue
                } else {
                    Flow::External(External::Convert(p))
                }
            }
            _ => {
                self.convert_area.input(key);
                Flow::Continue
            }
        }
    }

    // ---- settings (ported from feature/provider-settings-tabs) ----

    fn setting_fields(tab: SettingTab) -> &'static [SettingField] {
        match tab {
            SettingTab::Apple => APPLE_SETTING_FIELDS,
            SettingTab::YouTube => YOUTUBE_SETTING_FIELDS,
            SettingTab::General => GENERAL_SETTING_FIELDS,
        }
    }

    fn setting_value(&self, key: &str) -> String {
        let opt = |o: &Option<String>| o.clone().unwrap_or_default();
        match key {
            "browser" => self.cfg.browser.clone(),
            "youtube_format" => self.cfg.youtube_format.clone(),
            "youtube_cookies_file" => opt(&self.cfg.youtube_cookies_file),
            "ytdlp_plugin_dir" => opt(&self.cfg.ytdlp_plugin_dir),
            "apple_codec" => self.cfg.apple_codec.clone(),
            "apple_priority" => opt(&self.cfg.apple_priority),
            "apple_to_flac" => self.cfg.apple_to_flac.to_string(),
            "wrapper_url" => self.cfg.wrapper_url.clone(),
            "wrapper_dir" => opt(&self.cfg.wrapper_dir),
            "download_dir" => self.cfg.download_dir.clone(),
            "theme" => self.cfg.theme.clone(),
            "use_aria2c" => self.cfg.use_aria2c.to_string(),
            "aria2c_connections" => self.cfg.aria2c_connections.to_string(),
            "adb_device" => opt(&self.cfg.adb_device),
            "phone_music_dir" => self.cfg.phone_music_dir.clone(),
            "auto_push" => self.cfg.auto_push.to_string(),
            "allow_duplicates" => self.cfg.allow_duplicates.to_string(),
            _ => String::new(),
        }
    }

    fn setting_choices(key: &str) -> Vec<String> {
        match key {
            "browser" => {
                let mut v = vec![String::new()];
                v.extend(BROWSERS.iter().map(|b| b.to_string()));
                v
            }
            "apple_codec" => crate::apple::CODECS.iter().map(|s| s.to_string()).collect(),
            "youtube_format" => YT_FORMATS.iter().map(|s| s.to_string()).collect(),
            "theme" => ["auto", "apple", "youtube"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            _ => Vec::new(),
        }
    }

    fn apply_setting(&mut self, key: &str, value: &str) {
        match setup::set_config(&mut self.cfg, key, value) {
            Ok(()) if self.onboarding => self.set_msg(
                format!(
                    "Set {key} = {} (saved when you finish setup)",
                    if value.is_empty() { "(unset)" } else { value }
                ),
                false,
            ),
            Ok(()) => match self.cfg.save(&self.path) {
                Ok(()) => self.set_msg(
                    format!(
                        "Saved {key} = {}",
                        if value.is_empty() { "(unset)" } else { value }
                    ),
                    false,
                ),
                Err(e) => self.set_msg(format!("Could not save config: {e}"), true),
            },
            Err(e) => self.set_msg(format!("{key}: {e}"), true),
        }
    }

    /// Leave setup mode, save config.toml, and open the menu. The saved file
    /// makes later sessions skip first-run setup.
    fn finish_onboarding(&mut self) {
        match self.cfg.save(&self.path) {
            Ok(()) => {
                self.onboarding = false;
                self.refresh();
                self.screen = Screen::Menu;
                self.set_msg(
                    "Setup saved to config.toml. Use Login or Providers & accounts to sign in.",
                    false,
                );
            }
            Err(e) => self.set_msg(format!("Could not save config: {e}"), true),
        }
    }

    fn setting_cycle(&mut self, dir: i32) {
        let fields = Self::setting_fields(self.settings_tab);
        let Some(field) = fields.get(self.settings_idx) else {
            return;
        };
        let (key, kind) = (field.key, field.kind);
        match kind {
            SettingKind::Bool => {
                let cur = self.setting_value(key) == "true";
                self.apply_setting(key, if cur { "false" } else { "true" });
            }
            SettingKind::Choice => {
                let opts = Self::setting_choices(key);
                if opts.is_empty() {
                    return;
                }
                let cur = self.setting_value(key);
                let idx = opts.iter().position(|o| o == &cur).unwrap_or(0) as i32;
                let next = (idx + dir).rem_euclid(opts.len() as i32) as usize;
                self.apply_setting(key, &opts[next].clone());
            }
            SettingKind::Text => {}
        }
    }

    fn on_settings_key(&mut self, key: KeyEvent) -> Flow {
        if self.settings_edit_area.is_some() {
            match key.code {
                KeyCode::Esc => self.settings_edit_area = None,
                KeyCode::Enter => {
                    let area = self.settings_edit_area.take().expect("editing");
                    let value = area_line(&area);
                    let fields = Self::setting_fields(self.settings_tab);
                    if let Some(f) = fields.get(self.settings_idx) {
                        self.apply_setting(f.key, value.trim());
                    }
                }
                _ => {
                    if let Some(area) = self.settings_edit_area.as_mut() {
                        area.input(key);
                    }
                }
            }
            return Flow::Continue;
        }
        let fields = Self::setting_fields(self.settings_tab);
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                if self.onboarding {
                    self.finish_onboarding();
                } else {
                    self.goto_menu();
                }
            }
            KeyCode::Tab | KeyCode::Char('>') => {
                self.settings_tab = match self.settings_tab {
                    SettingTab::Apple => SettingTab::YouTube,
                    SettingTab::YouTube => SettingTab::General,
                    SettingTab::General => SettingTab::Apple,
                };
                self.settings_idx = 0;
            }
            KeyCode::Char('a') => {
                self.settings_tab = SettingTab::Apple;
                self.settings_idx = 0;
            }
            KeyCode::Char('y') => {
                self.settings_tab = SettingTab::YouTube;
                self.settings_idx = 0;
            }
            KeyCode::Char('g') => {
                self.settings_tab = SettingTab::General;
                self.settings_idx = 0;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.settings_idx = (self.settings_idx + 1) % fields.len();
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.settings_idx = (self.settings_idx + fields.len() - 1) % fields.len();
            }
            KeyCode::Left | KeyCode::Char('h') => self.setting_cycle(-1),
            KeyCode::Right | KeyCode::Char('l') | KeyCode::Char(' ') => self.setting_cycle(1),
            KeyCode::Enter => match fields.get(self.settings_idx).map(|f| f.kind) {
                Some(SettingKind::Text) => {
                    let f = &fields[self.settings_idx];
                    let cur = self.setting_value(f.key);
                    self.settings_edit_area =
                        Some(make_area(&cur, "value (empty clears optional settings)"));
                }
                Some(_) => self.setting_cycle(1),
                None => {}
            },
            _ => {}
        }
        Flow::Continue
    }

    // ------------------------------------------------------------- render

    fn block(&self, title: &str) -> Block<'static> {
        let pal = self.palette();
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .title(title.to_string())
            .border_style(Style::default().fg(rgb(pal.accent2)))
    }

    fn draw(&mut self, frame: &mut Frame) {
        let pal = self.palette();
        let area = frame.area();
        // Gruvbox dark background and warm foreground for the whole screen.
        frame.render_widget(
            Block::default().style(Style::default().bg(rgb(pal.bg)).fg(rgb(pal.fg))),
            area,
        );
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(0), Constraint::Length(1)])
            .split(area);
        match self.screen {
            Screen::Menu => self.draw_menu(frame, chunks[0], &pal),
            Screen::Login => self.draw_login(frame, chunks[0], &pal),
            Screen::Download => self.draw_download(frame, chunks[0], &pal),
            Screen::Queue => self.draw_queue(frame, chunks[0], &pal),
            Screen::Wrapper => self.draw_wrapper(frame, chunks[0], &pal),
            Screen::Convert => self.draw_convert(frame, chunks[0]),
            Screen::Settings => self.draw_settings(frame, chunks[0], &pal),
            Screen::Provider => self.draw_provider(frame, chunks[0], &pal),
        }
        let footer = match self.screen {
            Screen::Menu => "↑/↓ or j/k select · Enter open · ? help · q quit",
            Screen::Login => "Tab/↑↓ field · ←→/Space choose · Enter confirm · 1/2 tabs · r refresh · ? help · Esc back",
            Screen::Download => "Tab focus (URLs → Apple → YouTube → Phone → Start) · ←→ format/auto push · r re-download/duplicates · Enter edit phone dir · p push now · Ctrl+S start",
            Screen::Queue => "j/k select · a add · d remove · c clear · r run · Esc back",
            Screen::Wrapper => "s start · x stop · l logs · a login · r refresh · Esc back",
            Screen::Convert => "Enter convert · Esc back",
            Screen::Settings => "j/k field · ←→/Space change · Enter edit/cycle · Tab or a/y/g tabs · ? help · Esc back",
            Screen::Provider => "j/k move · Enter run · 1 yt login · 2 apple login · 3 2FA code · c check folder · r refresh · Esc back",
        };
        frame.render_widget(
            Paragraph::new(footer).style(Style::default().fg(rgb(pal.dim))),
            chunks[1],
        );
        if self.help {
            self.draw_help(frame, area, &pal);
        }
    }

    fn draw_menu(&mut self, frame: &mut Frame, area: Rect, pal: &Palette) {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(42), Constraint::Percentage(58)])
            .split(area);
        let items: Vec<ListItem> = MENU
            .iter()
            .map(|(label, _)| {
                let extra = if *label == "Theme" {
                    format!("  ({})", self.palette().name)
                } else {
                    String::new()
                };
                ListItem::new(Line::from(vec![
                    Span::styled(label.to_string(), Style::default().fg(rgb(pal.accent2))),
                    Span::raw(extra),
                ]))
            })
            .collect();
        let list = List::new(items)
            .block(self.block(&format!("Bulker {} — music downloader", crate::VERSION)))
            .highlight_style(
                Style::default()
                    .fg(rgb(pal.accent))
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("▶ ");
        let mut state = ListState::default();
        state.select(Some(self.menu_idx));
        frame.render_stateful_widget(list, cols[0], &mut state);

        let yt = if !self.cfg.browser.trim().is_empty() {
            format!("browser: {}", self.cfg.browser)
        } else if let Some(f) = self.cfg.youtube_cookies_file.as_deref() {
            format!("cookies file: {f}")
        } else {
            "none configured — open Login".to_string()
        };
        let wrapper_line = if self.status.wrapper_up {
            match self.status.apple_session.as_deref() {
                Some(s) => format!("reachable · session: {s}"),
                None => "reachable · session: 2FA pending".to_string(),
            }
        } else {
            "not reachable (only needed for Apple ALAC)".to_string()
        };
        let lines = vec![
            Line::from(Span::styled(
                MENU[self.menu_idx].0,
                Style::default()
                    .fg(rgb(pal.accent))
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from(MENU[self.menu_idx].1),
            Line::from(""),
            Line::from(Span::styled(
                format!("Palette   {}", pal.name),
                Style::default().fg(rgb(pal.dim)),
            )),
            Line::from(Span::styled(
                format!("YouTube   {yt}"),
                Style::default().fg(rgb(pal.dim)),
            )),
            Line::from(Span::styled(
                format!("Wrapper   {} — {wrapper_line}", self.status.wrapper_url),
                Style::default().fg(rgb(pal.dim)),
            )),
            Line::from(Span::styled(
                format!("Downloads {}", self.cfg.download_dir),
                Style::default().fg(rgb(pal.dim)),
            )),
            Line::from(""),
            self.message_line(pal),
        ];
        frame.render_widget(
            Paragraph::new(lines)
                .block(self.block("Details"))
                .wrap(Wrap { trim: true }),
            cols[1],
        );
    }

    fn message_line(&self, pal: &Palette) -> Line<'static> {
        if self.message.is_empty() {
            Line::from(Span::styled(
                "Press ? for help.",
                Style::default().fg(rgb(pal.dim)),
            ))
        } else {
            let color = if self.message_err { RED } else { GREEN };
            Line::from(Span::styled(
                self.message.clone(),
                Style::default().fg(rgb(color)),
            ))
        }
    }

    fn draw_login(&mut self, frame: &mut Frame, area: Rect, pal: &Palette) {
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3),
                Constraint::Min(0),
                Constraint::Length(3),
            ])
            .split(area);
        let yt_on = self.login.tab == Tab::Youtube;
        let tab_line = Line::from(vec![
            Span::styled(
                if yt_on {
                    "◆ YouTube Music"
                } else {
                    "○ YouTube Music"
                },
                if yt_on {
                    focus_style(pal)
                } else {
                    dim_style(pal)
                },
            ),
            Span::raw("   "),
            Span::styled(
                if yt_on {
                    "○ Apple Music"
                } else {
                    "◆ Apple Music"
                },
                if yt_on {
                    dim_style(pal)
                } else {
                    focus_style(pal)
                },
            ),
        ]);
        frame.render_widget(
            Paragraph::new(tab_line).block(self.block("Bulker — Login")),
            rows[0],
        );
        if yt_on {
            self.draw_login_youtube(frame, rows[1], pal);
        } else {
            self.draw_login_apple(frame, rows[1], pal);
        }
        frame.render_widget(
            Paragraph::new(self.message_line(pal)).block(self.block("Session")),
            rows[2],
        );
    }

    fn field_label(&self, label: &str, focused: bool, pal: &Palette) -> Line<'static> {
        Line::from(vec![
            Span::styled(
                if focused { "▶ " } else { "  " },
                Style::default().fg(rgb(if focused { pal.accent } else { pal.dim })),
            ),
            Span::styled(
                format!("{label:<10}"),
                if focused {
                    focus_style(pal)
                } else {
                    dim_style(pal)
                },
            ),
        ])
    }

    fn draw_login_youtube(&mut self, frame: &mut Frame, area: Rect, pal: &Palette) {
        let block = self.block("YouTube Music — cookies");
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(2),
                Constraint::Min(0),
            ])
            .split(inner);
        let mk = |app: &App, field: usize| app.login_enabled(field);
        let choice_span = |on: bool, label: &str| {
            Span::styled(
                format!("{} {label}", if on { "◉" } else { "○" }),
                if on { focus_style(pal) } else { dim_style(pal) },
            )
        };
        let mut src = self.field_label("Source", self.login.yt_field == YT_SOURCE, pal);
        src.spans
            .push(choice_span(!self.login.yt_source_file, "Browser cookies"));
        src.spans.push(Span::raw("  "));
        src.spans
            .push(choice_span(self.login.yt_source_file, "cookies.txt file"));
        frame.render_widget(Paragraph::new(src), rows[0]);

        let mut br = self.field_label("Browser", self.login.yt_field == YT_BROWSER, pal);
        let bstyle = if mk(self, YT_BROWSER) {
            focus_style(pal)
        } else {
            dim_style(pal)
        };
        br.spans.push(Span::styled(
            format!("▶ {}", BROWSERS[self.login.yt_browser_idx]),
            bstyle,
        ));
        frame.render_widget(Paragraph::new(br), rows[1]);

        frame.render_widget(
            Paragraph::new(self.field_label("Profile", self.login.yt_field == YT_PROFILE, pal)),
            Rect {
                width: 12,
                ..rows[2]
            },
        );
        frame.render_widget(
            &self.yt_profile_area,
            Rect {
                x: rows[2].x + 12,
                width: rows[2].width.saturating_sub(12),
                ..rows[2]
            },
        );
        frame.render_widget(
            Paragraph::new(self.field_label("File", self.login.yt_field == YT_FILE, pal)),
            Rect {
                width: 12,
                ..rows[3]
            },
        );
        frame.render_widget(
            &self.yt_file_area,
            Rect {
                x: rows[3].x + 12,
                width: rows[3].width.saturating_sub(12),
                ..rows[3]
            },
        );

        let mut act = self.field_label("Action", self.login.yt_field == YT_ACTION, pal);
        act.spans.push(Span::styled(
            "[ Save & verify with yt-dlp ]",
            if self.login.yt_field == YT_ACTION {
                focus_style(pal)
            } else {
                dim_style(pal)
            },
        ));
        frame.render_widget(Paragraph::new(act), rows[4]);

        let configured = if !self.cfg.browser.trim().is_empty() {
            Line::from(vec![
                Span::styled("● ", Style::default().fg(rgb(GREEN))),
                Span::styled(
                    format!("browser: {}", self.cfg.browser),
                    Style::default().fg(rgb(GREEN)),
                ),
            ])
        } else if self
            .cfg
            .youtube_cookies_file
            .as_deref()
            .is_some_and(|f| !f.trim().is_empty())
        {
            Line::from(vec![
                Span::styled("● ", Style::default().fg(rgb(GREEN))),
                Span::styled(
                    format!(
                        "cookies file: {}",
                        self.cfg.youtube_cookies_file.as_deref().unwrap()
                    ),
                    Style::default().fg(rgb(GREEN)),
                ),
            ])
        } else {
            Line::from(vec![
                Span::styled("○ ", Style::default().fg(rgb(pal.dim))),
                Span::styled(
                    "none configured — set one above, then Save",
                    Style::default().fg(rgb(pal.dim)),
                ),
            ])
        };
        frame.render_widget(Paragraph::new(configured), rows[5]);
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(Span::styled("Sign in at music.youtube.com in that browser; yt-dlp reads its cookies directly. Bulker stores no cookies.", Style::default().fg(rgb(pal.dim)))),
                Line::from(Span::styled("Export a Netscape cookies.txt from your browser if using the file source.", Style::default().fg(rgb(pal.dim)))),
            ]).wrap(Wrap { trim: true }),
            rows[6],
        );
    }

    fn status_span(&self, ok: bool, text: String, pal: &Palette) -> Line<'static> {
        Line::from(vec![
            Span::styled(
                if ok { "● " } else { "○ " },
                Style::default().fg(rgb(if ok { GREEN } else { pal.dim })),
            ),
            Span::styled(
                text,
                if ok {
                    Style::default().fg(rgb(GREEN))
                } else {
                    dim_style(pal)
                },
            ),
        ])
    }

    fn draw_login_apple(&mut self, frame: &mut Frame, area: Rect, pal: &Palette) {
        let block = self.block("Apple Music — wrapper-v2 + gamdl");
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(2),
            ])
            .split(inner);
        let mut w = self.field_label("Wrapper", false, pal);
        w.spans.extend(
            self.status_span(
                self.status.wrapper_up,
                if self.status.wrapper_up {
                    format!("{} reachable", self.status.wrapper_url)
                } else {
                    format!(
                        "{} not reachable — s in Wrapper screen starts it",
                        self.status.wrapper_url
                    )
                },
                pal,
            )
            .spans,
        );
        frame.render_widget(Paragraph::new(w), rows[0]);
        let mut s = self.field_label("Session", false, pal);
        let (ok, text) = if self.login.challenge_id.is_some() || self.status.apple_pending {
            (false, "2FA login pending — finish it here".to_string())
        } else {
            match self.status.apple_session.as_deref() {
                Some("authenticated") => (true, "authenticated".to_string()),
                Some(other) => (false, other.to_string()),
                None => (false, "unknown (wrapper not answering)".to_string()),
            }
        };
        s.spans.extend(self.status_span(ok, text, pal).spans);
        frame.render_widget(Paragraph::new(s), rows[1]);
        let mut g = self.field_label("gamdl", false, pal);
        let (ok, text) = if !self.status.gamdl {
            (
                false,
                "not installed (uv tool install 'gamdl[widevine]')".to_string(),
            )
        } else if self.status.gamdl_configured {
            (true, "installed · auth/wrapper configured".to_string())
        } else {
            (false, "installed · not configured yet".to_string())
        };
        g.spans.extend(self.status_span(ok, text, pal).spans);
        frame.render_widget(Paragraph::new(g), rows[2]);

        frame.render_widget(
            Paragraph::new(self.field_label("Apple ID", self.login.apple_field == AP_ID, pal)),
            Rect {
                width: 12,
                ..rows[3]
            },
        );
        frame.render_widget(
            &self.apple_id_area,
            Rect {
                x: rows[3].x + 12,
                width: rows[3].width.saturating_sub(12),
                ..rows[3]
            },
        );

        let mut pw = self.field_label("Password", self.login.apple_field == AP_PASSWORD, pal);
        pw.spans.push(if self.login.apple_password.is_empty() {
            Span::styled("(empty)", dim_style(pal))
        } else {
            Span::styled(
                "•".repeat(self.login.apple_password.chars().count()),
                focus_style(pal),
            )
        });
        frame.render_widget(Paragraph::new(pw), rows[4]);

        frame.render_widget(
            Paragraph::new(self.field_label("2FA code", self.login.apple_field == AP_CODE, pal)),
            Rect {
                width: 12,
                ..rows[5]
            },
        );
        if self.login.challenge_id.is_some() {
            frame.render_widget(
                &self.apple_code_area,
                Rect {
                    x: rows[5].x + 12,
                    width: rows[5].width.saturating_sub(12),
                    ..rows[5]
                },
            );
        } else {
            frame.render_widget(
                Paragraph::new(Span::styled(
                    "(appears after Login, when Apple asks)",
                    dim_style(pal),
                )),
                Rect {
                    x: rows[5].x + 12,
                    width: rows[5].width.saturating_sub(12),
                    ..rows[5]
                },
            );
        }

        let mut act = self.field_label("Action", self.login.apple_field == AP_ACTION, pal);
        act.spans.push(Span::styled(
            if self.login.challenge_id.is_some() {
                "[ Submit 2FA code ]"
            } else {
                "[ Login via wrapper-v2 ]"
            },
            if self.login.apple_field == AP_ACTION {
                focus_style(pal)
            } else {
                dim_style(pal)
            },
        ));
        frame.render_widget(Paragraph::new(act), rows[6]);
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(Span::styled("Password goes only to loopback wrapper-v2; never saved. Start it from the Wrapper screen (s).", Style::default().fg(rgb(pal.dim)))),
                Line::from(Span::styled("ALAC needs this session; AAC needs gamdl auth. Empty 2FA code + Enter cancels the old challenge and starts a new login.", Style::default().fg(rgb(pal.dim)))),
            ]).wrap(Wrap { trim: true }),
            rows[7],
        );
    }

    fn draw_download(&mut self, frame: &mut Frame, area: Rect, pal: &Palette) {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(62), Constraint::Percentage(38)])
            .split(area);
        let title = if self.download_focus == DlFocus::Urls {
            "URLs (one per line) ▶"
        } else {
            "URLs (one per line)"
        };
        let block = self.block(title);
        let inner = block.inner(cols[0]);
        frame.render_widget(block, cols[0]);
        frame.render_widget(&self.download_area, inner);

        // Apple-style grouped cards on the right: one clear section per provider.
        let right = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(4),
                Constraint::Length(4),
                Constraint::Length(4),
                Constraint::Length(8),
                Constraint::Min(0),
            ])
            .split(cols[1]);

        let apple_codec = APPLE_FORMATS[self.dl_apple_idx];
        let apple_focus = self.download_focus == DlFocus::Apple;
        let mut apple = self.field_label("Format", apple_focus, pal);
        apple.spans.push(Span::styled(
            format!("◀ {} ▶", apple_format_label(apple_codec)),
            if apple_focus {
                focus_style(pal)
            } else {
                Style::default().fg(rgb(pal.accent2))
            },
        ));
        let apple_hint = if apple_codec.starts_with("alac") {
            if self.cfg.apple_to_flac {
                "ALAC -> FLAC · needs wrapper-v2"
            } else {
                "ALAC kept as ALAC · wrapper-v2"
            }
        } else {
            "Apple Music link · gamdl"
        };
        frame.render_widget(
            Paragraph::new(vec![
                apple,
                Line::from(Span::styled(apple_hint, dim_style(pal))),
            ])
            .block(self.block("Apple Music")),
            right[0],
        );

        let yt_focus = self.download_focus == DlFocus::Youtube;
        let mut yt = self.field_label("Format", yt_focus, pal);
        yt.spans.push(Span::styled(
            format!("◀ {} ▶", YT_FORMATS[self.dl_format_idx]),
            if yt_focus {
                focus_style(pal)
            } else {
                Style::default().fg(rgb(pal.accent2))
            },
        ));
        frame.render_widget(
            Paragraph::new(vec![
                yt,
                Line::from(Span::styled(
                    "Other links · music.youtube.com",
                    dim_style(pal),
                )),
            ])
            .block(self.block("YouTube Music")),
            right[1],
        );

        let phone_focus = self.download_focus == DlFocus::Phone;
        let mut auto = self.field_label("Auto push", phone_focus, pal);
        auto.spans.push(Span::styled(
            if self.cfg.auto_push {
                "◀ on ▶"
            } else {
                "◀ off ▶"
            },
            if phone_focus {
                focus_style(pal)
            } else if self.cfg.auto_push {
                Style::default().fg(rgb(pal.accent2))
            } else {
                dim_style(pal)
            },
        ));
        let mut dir_line = Line::from(vec![
            Span::raw("  "),
            Span::styled(
                format!("{:<10}", "Phone dir"),
                if phone_focus {
                    focus_style(pal)
                } else {
                    dim_style(pal)
                },
            ),
        ]);
        dir_line.spans.push(Span::styled(
            self.cfg.phone_music_dir.clone(),
            if phone_focus {
                focus_style(pal)
            } else {
                Style::default().fg(rgb(pal.accent2))
            },
        ));
        if phone_focus {
            dir_line
                .spans
                .push(Span::styled("  Enter edit · p push", dim_style(pal)));
        }
        let phone_block = if self.dl_phone_edit.is_some() {
            self.block("Phone music dir — Enter save · Esc cancel")
        } else {
            self.block("Phone (adb)")
        };
        if let Some(edit) = self.dl_phone_edit.as_mut() {
            let inner = phone_block.inner(right[2]);
            frame.render_widget(phone_block, right[2]);
            frame.render_widget(&*edit, inner);
        } else {
            frame.render_widget(
                Paragraph::new(vec![auto, dir_line])
                    .block(phone_block)
                    .wrap(Wrap { trim: true }),
                right[2],
            );
        }

        let start_focus = self.download_focus == DlFocus::Start;
        let mut start = self.field_label("Action", start_focus, pal);
        start.spans.push(Span::styled(
            "[ Start download ]",
            if start_focus {
                focus_style(pal)
            } else {
                dim_style(pal)
            },
        ));
        let device = self
            .cfg
            .adb_device
            .as_deref()
            .filter(|d| !d.is_empty())
            .unwrap_or("auto");
        frame.render_widget(
            Paragraph::new(vec![
                start,
                Line::from(Span::styled(
                    format!("Save to: {}", self.cfg.download_dir),
                    dim_style(pal),
                )),
                Line::from(Span::styled(
                    format!(
                        "Phone: {} · adb {device} -> {}",
                        if self.cfg.auto_push {
                            "auto push on"
                        } else {
                            "auto push off"
                        },
                        self.cfg.phone_music_dir
                    ),
                    dim_style(pal),
                )),
                Line::from(Span::styled(
                    format!(
                        "Re-download / duplicates: {} (r) — {}",
                        if self.cfg.allow_duplicates {
                            "on"
                        } else {
                            "off"
                        },
                        if self.cfg.allow_duplicates {
                            "overwrite existing files, queue allows duplicates"
                        } else {
                            "skip already downloaded files"
                        }
                    ),
                    if self.cfg.allow_duplicates {
                        Style::default().fg(rgb(pal.accent2))
                    } else {
                        dim_style(pal)
                    },
                )),
                self.message_line(pal),
            ])
            .block(self.block("Download"))
            .wrap(Wrap { trim: true }),
            right[3],
        );

        let details = vec![
            Line::from(Span::styled(
                "Apple Music and YouTube Music use separate formats and downloaders.",
                dim_style(pal),
            )),
            Line::from(Span::styled(
                format!("Apple: {}", apple_format_label(apple_codec)),
                Style::default().fg(rgb(pal.accent)),
            )),
            Line::from(Span::styled(
                format!("YouTube: {}", YT_FORMATS[self.dl_format_idx]),
                Style::default().fg(rgb(pal.accent)),
            )),
            Line::from(Span::styled(
                format!(
                    "Phone: {} · fast adb sync -> {}",
                    if self.cfg.auto_push {
                        "auto push after download"
                    } else {
                        "manual push (p)"
                    },
                    self.cfg.phone_music_dir
                ),
                Style::default().fg(rgb(pal.accent)),
            )),
        ];
        frame.render_widget(
            Paragraph::new(details)
                .block(self.block("Current selection"))
                .wrap(Wrap { trim: true }),
            right[4],
        );
    }

    fn draw_queue(&mut self, frame: &mut Frame, area: Rect, pal: &Palette) {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(62), Constraint::Percentage(38)])
            .split(area);
        let items: Vec<ListItem> = if self.queue_items.is_empty() {
            vec![ListItem::new(Span::styled(
                "Queue is empty — press a to add a URL",
                dim_style(pal),
            ))]
        } else {
            self.queue_items
                .iter()
                .enumerate()
                .map(|(i, u)| {
                    ListItem::new(vec![
                        Line::from(Span::styled(
                            format!("{}. {}", i + 1, queue::label(u)),
                            Style::default().fg(rgb(pal.accent2)),
                        )),
                        Line::from(Span::styled(
                            format!("   {u}"),
                            Style::default().fg(rgb(pal.dim)),
                        )),
                    ])
                })
                .collect()
        };
        let list = List::new(items)
            .block(self.block(&format!("Queue ({})", self.queue_items.len())))
            .highlight_style(
                Style::default()
                    .fg(rgb(pal.accent))
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("▶ ");
        let mut state = ListState::default();
        if !self.queue_items.is_empty() {
            state.select(Some(self.queue_idx));
        }
        frame.render_stateful_widget(list, cols[0], &mut state);

        let right = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(5), Constraint::Min(0)])
            .split(cols[1]);
        let title = if self.queue_add_focus {
            "Add URL ▶"
        } else {
            "Add URL (a)"
        };
        let block = self.block(title);
        let inner = block.inner(right[0]);
        frame.render_widget(block, right[0]);
        frame.render_widget(&self.queue_add_area, inner);
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(Span::styled(
                    "a add URL · Enter queues it and shows the song label. Duplicates are skipped unless Re-download (r on Download) is on.",
                    Style::default().fg(rgb(pal.dim)),
                )),
                Line::from(Span::styled(
                    "r runs the queue (TUI suspends while downloading). Failed items stay queued.",
                    Style::default().fg(rgb(pal.dim)),
                )),
                Line::from(""),
                self.message_line(pal),
            ])
            .block(self.block("Queue run"))
            .wrap(Wrap { trim: true }),
            right[1],
        );
    }

    fn draw_wrapper(&mut self, frame: &mut Frame, area: Rect, pal: &Palette) {
        let (ok, session) = if self.login.challenge_id.is_some() || self.status.apple_pending {
            (false, "2FA login pending — finish in Login (a)".to_string())
        } else {
            match self.status.apple_session.as_deref() {
                Some("authenticated") => (true, "authenticated".to_string()),
                Some(s) => (false, s.to_string()),
                None => (false, "unknown".to_string()),
            }
        };
        let lines = vec![
            Line::from(""),
            {
                let mut l = self.field_label("Endpoint", false, pal);
                l.spans.extend(
                    self.status_span(self.status.wrapper_up, self.status.wrapper_url.clone(), pal)
                        .spans,
                );
                l
            },
            {
                let mut l = self.field_label("Session", false, pal);
                l.spans.extend(self.status_span(ok, session, pal).spans);
                l
            },
            Line::from(Span::styled(
                if self.status.gamdl {
                    "gamdl installed"
                } else {
                    "gamdl not installed"
                },
                Style::default().fg(rgb(pal.dim)),
            )),
            Line::from(Span::styled(
                "s start · x stop (keeps session volume) · l logs · a login · r refresh",
                Style::default().fg(rgb(pal.dim)),
            )),
            Line::from(""),
            self.message_line(pal),
        ];
        frame.render_widget(
            Paragraph::new(lines)
                .block(self.block("wrapper-v2 — Apple ALAC"))
                .wrap(Wrap { trim: true }),
            area,
        );
    }

    fn draw_convert(&mut self, frame: &mut Frame, area: Rect) {
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(5), Constraint::Min(0)])
            .split(area);
        let block = self.block("Convert lossless ALAC/M4A to FLAC");
        let inner = block.inner(rows[0]);
        frame.render_widget(block, rows[0]);
        frame.render_widget(&self.convert_area, inner);
        frame.render_widget(
            Paragraph::new(vec![
                Line::from("Lossy files are refused; ALAC is converted losslessly."),
                Line::from(Span::styled(
                    "Enter converts (TUI suspends while ffmpeg runs) · Esc back",
                    Style::default().fg(rgb(self.palette().dim)),
                )),
                Line::from(""),
                self.message_line(&self.palette()),
            ])
            .block(self.block("Convert"))
            .wrap(Wrap { trim: true }),
            rows[1],
        );
    }

    fn draw_settings(&mut self, frame: &mut Frame, area: Rect, pal: &Palette) {
        let editing = self.settings_edit_area.is_some();
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3),
                Constraint::Min(0),
                Constraint::Length(if editing { 5 } else { 0 }),
            ])
            .split(area);
        let tab_span = |active: bool, label: &str| {
            Span::styled(
                format!("{} {label}", if active { "◆" } else { "○" }),
                if active {
                    focus_style(pal)
                } else {
                    dim_style(pal)
                },
            )
        };
        let tabs = Line::from(vec![
            tab_span(self.settings_tab == SettingTab::Apple, "Apple Music (a)"),
            Span::raw("   "),
            tab_span(self.settings_tab == SettingTab::YouTube, "YouTube (y)"),
            Span::raw("   "),
            tab_span(self.settings_tab == SettingTab::General, "General (g)"),
        ]);
        let head = if self.onboarding {
            format!(
                "Bulker {} — first-run setup (Esc saves and opens the menu)",
                crate::VERSION
            )
        } else {
            "Bulker — Settings".to_string()
        };
        frame.render_widget(Paragraph::new(tabs).block(self.block(&head)), chunks[0]);

        let fields = Self::setting_fields(self.settings_tab);
        let mut lines: Vec<Line> = Vec::new();
        for (i, f) in fields.iter().enumerate() {
            let focused = i == self.settings_idx;
            let value = self.setting_value(f.key);
            let mut line = self.field_label("", focused, pal);
            line.spans[1] = Span::styled(
                format!("{:<18}", f.label),
                if focused {
                    focus_style(pal)
                } else {
                    dim_style(pal)
                },
            );
            let (vtext, vstyle) = match (f.kind, value.is_empty()) {
                (_, true) => ("(unset)".to_string(), dim_style(pal)),
                (SettingKind::Bool, _) if value == "true" => ("on".to_string(), focus_style(pal)),
                (SettingKind::Bool, _) => ("off".to_string(), dim_style(pal)),
                _ => (value.clone(), Style::default().fg(rgb(pal.accent2))),
            };
            line.spans.push(Span::styled(vtext, vstyle));
            if focused {
                line.spans.push(Span::styled("  ←/→", dim_style(pal)));
            }
            lines.push(line);
        }
        lines.push(Line::from(""));
        if self.onboarding {
            lines.push(Line::from(Span::styled(
                "First-run setup: set options in the tabs (a / y / g). Your answers are saved when you press Esc or q, and later sessions skip this screen.",
                Style::default().fg(rgb(pal.accent2)),
            )));
        } else {
            lines.push(Line::from(Span::styled(
                "Saved to config.toml immediately. CLI flags still win per-run.",
                dim_style(pal),
            )));
        }
        lines.push(self.message_line(pal));
        let title = format!(
            "{} settings",
            match self.settings_tab {
                SettingTab::Apple => "Apple Music",
                SettingTab::YouTube => "YouTube",
                SettingTab::General => "General",
            }
        );
        frame.render_widget(
            Paragraph::new(lines)
                .block(self.block(&title))
                .wrap(Wrap { trim: true }),
            chunks[1],
        );

        if editing {
            let label = fields.get(self.settings_idx).map(|f| f.label).unwrap_or("");
            let block = self.block(&format!("Editing {label} — Enter save · Esc cancel"));
            let inner = block.inner(chunks[2]);
            frame.render_widget(block, chunks[2]);
            if let Some(edit) = self.settings_edit_area.as_ref() {
                let ed: &TextArea = edit;
                frame.render_widget(ed, inner);
            }
        }
    }

    fn draw_provider(&mut self, frame: &mut Frame, area: Rect, pal: &Palette) {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
            .split(area);
        let items: Vec<ListItem> = PROVIDER_ACTIONS
            .iter()
            .enumerate()
            .map(|(i, (label, _))| {
                let mut spans = vec![Span::styled(
                    format!("{label:<30}"),
                    if i == self.provider_idx {
                        focus_style(pal)
                    } else {
                        Style::default().fg(rgb(pal.accent2))
                    },
                )];
                if i == self.provider_idx {
                    spans.push(Span::styled("  Enter", dim_style(pal)));
                }
                ListItem::new(Line::from(spans))
            })
            .collect();
        let list = List::new(items)
            .block(self.block("Providers & accounts — actions"))
            .highlight_style(
                Style::default()
                    .fg(rgb(pal.accent))
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("▶ ");
        let mut state = ListState::default();
        state.select(Some(self.provider_idx));
        frame.render_stateful_widget(list, cols[0], &mut state);

        let apple = if !self.status.wrapper_up {
            (false, "wrapper-v2 not reachable".to_string())
        } else if self.login.challenge_id.is_some() || self.status.apple_pending {
            (false, "2FA login pending — enter the code".to_string())
        } else {
            match self.status.apple_session.as_deref() {
                Some("authenticated") => (true, "authenticated".to_string()),
                Some(s) => (false, s.to_string()),
                None => (false, "unknown (no /session reply)".to_string()),
            }
        };
        let (yt_ok, yt) = if !self.cfg.browser.trim().is_empty() {
            (true, format!("browser cookies: {}", self.cfg.browser))
        } else if self
            .cfg
            .youtube_cookies_file
            .as_deref()
            .is_some_and(|f| !f.trim().is_empty())
        {
            (
                true,
                format!(
                    "cookies.txt: {}",
                    self.cfg.youtube_cookies_file.as_deref().unwrap_or("")
                ),
            )
        } else {
            (false, "not configured — login to set cookies".to_string())
        };
        let (wr_ok, wr) = match self.provider_writable {
            Some(true) => (true, format!("{} (writable)", self.cfg.download_dir)),
            Some(false) => (false, format!("{} (NOT writable)", self.cfg.download_dir)),
            None => (
                false,
                format!("{} (not checked — c)", self.cfg.download_dir),
            ),
        };
        let tool = |ok: bool| if ok { "yes" } else { "no" };
        let desc = PROVIDER_ACTIONS
            .get(self.provider_idx)
            .map(|a| a.1)
            .unwrap_or("");
        let mut apple_line = self.field_label("Apple", false, pal);
        apple_line
            .spans
            .extend(self.status_span(apple.0, apple.1, pal).spans);
        let mut yt_line = self.field_label("YouTube", false, pal);
        yt_line.spans.extend(self.status_span(yt_ok, yt, pal).spans);
        let mut wr_line = self.field_label("Folder", false, pal);
        wr_line.spans.extend(self.status_span(wr_ok, wr, pal).spans);
        let lines = vec![
            Line::from(Span::styled(
                desc,
                Style::default().fg(rgb(pal.accent)).add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            apple_line,
            Line::from(Span::styled(
                format!("      {}", self.status.wrapper_url),
                dim_style(pal),
            )),
            yt_line,
            wr_line,
            Line::from(Span::styled(
                format!(
                    "      yt-dlp {} · gamdl {} · docker {}",
                    tool(self.status.yt_dlp),
                    tool(self.status.gamdl),
                    tool(util::which("docker"))
                ),
                dim_style(pal),
            )),
            Line::from(""),
            Line::from(Span::styled(
                "2FA codes are checked by wrapper-v2 when you submit them. The Apple login button restarts the login flow.",
                dim_style(pal),
            )),
            Line::from(""),
            self.message_line(pal),
        ];
        frame.render_widget(
            Paragraph::new(lines)
                .block(self.block("Provider status"))
                .wrap(Wrap { trim: true }),
            cols[1],
        );
    }

    fn draw_help(&mut self, frame: &mut Frame, area: Rect, pal: &Palette) {
        let w = (area.width * 3 / 4)
            .max(30)
            .min(area.width.saturating_sub(4));
        let h = (area.height * 3 / 4)
            .max(10)
            .min(area.height.saturating_sub(2));
        let x = area.x + (area.width.saturating_sub(w)) / 2;
        let y = area.y + (area.height.saturating_sub(h)) / 2;
        let rect = Rect {
            x,
            y,
            width: w,
            height: h,
        };
        frame.render_widget(Clear, rect);
        let lines = vec![
            Line::from(Span::styled("Bulker — keys (?)", Style::default().fg(rgb(pal.accent)).add_modifier(Modifier::BOLD))),
            Line::from(""),
            Line::from("Global:  ? help · Esc back/close · Ctrl+C quit · Tab field"),
            Line::from("Menu:    ↑/↓ or j/k · Enter open"),
            Line::from("Login:   Tab/↑↓ field · ←→/Space choose · Enter confirm"),
            Line::from("         1 YouTube / 2 Apple · r refresh"),
            Line::from("         YouTube: browser cookies (yt-dlp) or cookies.txt"),
            Line::from("         Apple: wrapper-v2 Apple ID + password + 6-digit 2FA"),
            Line::from("Download: Tab field · ←→ format/auto push · r re-download · Enter edit dir · p push · Ctrl+S start"),
            Line::from("Queue:   a add (shows song) · d remove · c clear · r run"),
            Line::from("Wrapper: s start · x stop · l logs · a apple login"),
            Line::from("Providers: Enter run · 1/2 login · 3 2FA code · c folder check · r refresh"),
            Line::from("Settings: j/k field · ←→ cycle/toggle · Enter edit · a/y/g tabs"),
            Line::from("Convert: Enter runs ffmpeg conversion"),
            Line::from(""),
            Line::from(Span::styled("CLI equivalents still work: bulker-rs music|queue|wrapper|doctor|login --line", Style::default().fg(rgb(pal.dim)))),
            Line::from(Span::styled("BULKER_TUI=0 or NO_COLOR or non-TTY falls back to the line menu.", Style::default().fg(rgb(pal.dim)))),
        ];
        frame.render_widget(
            Paragraph::new(lines)
                .block(self.block("Help"))
                .wrap(Wrap { trim: true }),
            rect,
        );
    }
}

/// Test that the download folder exists and accepts a write+delete probe.
fn check_writable(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let probe = dir.join(".bulker-write-test");
    std::fs::write(&probe, b"ok").map_err(|e| format!("{e}"))?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

fn rgb(c: (u8, u8, u8)) -> Color {
    Color::Rgb(c.0, c.1, c.2)
}
fn focus_style(pal: &Palette) -> Style {
    Style::default()
        .fg(rgb(pal.accent2))
        .add_modifier(Modifier::BOLD)
}
fn dim_style(pal: &Palette) -> Style {
    Style::default().fg(rgb(pal.dim))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Choice,
    Text,
    Secret,
    Action,
}

/// Run the TUI. Returns the (possibly updated) config and exit code.
pub fn run(cfg: Config, path: PathBuf, initial: Initial) -> Result<(Config, i32), String> {
    let mut app = App::new(cfg, path, initial);
    let mut terminal = ratatui::init();
    let mut code = 0;
    loop {
        if let Err(e) = terminal.draw(|f| app.draw(f)) {
            code = 1;
            app.set_msg(format!("TUI draw failed: {e}"), true);
            break;
        }
        if let Some(blocking) = app.pending.take() {
            app.execute_blocking(blocking);
            continue;
        }
        let key = match event::read() {
            Ok(Event::Key(k)) if k.kind == KeyEventKind::Press => k,
            Ok(_) => continue,
            Err(_) => {
                code = 1;
                break;
            }
        };
        match app.handle_key(key) {
            Flow::Continue => {}
            Flow::Quit => break,
            Flow::External(act) => {
                ratatui::restore();
                let msg = execute_external(&mut app, act);
                println!("\n{msg}");
                println!("Press Enter to return to the Bulker TUI…");
                let _ = util::read_line("");
                terminal = ratatui::init();
            }
        }
    }
    ratatui::restore();
    Ok((app.cfg, code))
}

fn execute_external(app: &mut App, act: External) -> String {
    let code = match &act {
        External::Download {
            urls,
            format,
            apple_codec,
        } => {
            let opts = DownloadOptions {
                format: Some(format.clone()),
                apple_codec: Some(apple_codec.clone()),
                ..Default::default()
            };
            let base = app.cfg.download_dir();
            let before = if app.cfg.auto_push {
                util::collect_audio(&base)
            } else {
                Vec::new()
            };
            let ok = engine::download_all(urls, &app.cfg, &opts);
            if ok && app.cfg.auto_push {
                let new_files: Vec<_> = util::collect_audio(&base)
                    .into_iter()
                    .filter(|p| !before.contains(p))
                    .collect();
                if new_files.is_empty() {
                    println!("No new audio files to push to phone.");
                } else if let Err(e) =
                    push::push_files(&new_files, &base, &app.cfg.phone_music_dir, &app.cfg, None)
                {
                    eprintln!("Phone push error: {e}");
                }
            }
            if ok {
                0
            } else {
                1
            }
        }
        External::PushPhone => {
            let base = app.cfg.download_dir();
            let files = util::collect_audio(&base);
            if files.is_empty() {
                println!("No audio files in {}", base.display());
                0
            } else {
                match push::push_files(&files, &base, &app.cfg.phone_music_dir, &app.cfg, None) {
                    Ok(()) => 0,
                    Err(e) => {
                        eprintln!("{e}");
                        1
                    }
                }
            }
        }
        External::QueueRun => queue::run(&["run".to_string()], &app.cfg),
        External::Convert(p) => audio::run_convert(std::slice::from_ref(p)),
        External::Doctor => setup::run_doctor(&app.cfg, false),
        External::WrapperStart => wrapper::run(&["start".to_string()], &app.cfg),
        External::WrapperRestart => wrapper::run(&["restart".to_string()], &app.cfg),
        External::WrapperStop => wrapper::run(&["stop".to_string()], &app.cfg),
        External::WrapperLogs => wrapper::run(&["logs".to_string()], &app.cfg),
    };
    match act {
        External::WrapperStart
        | External::WrapperRestart
        | External::WrapperStop
        | External::WrapperLogs => app.refresh(),
        _ => {}
    }
    if matches!(act, External::QueueRun) {
        app.reload_queue();
    }
    format!("Done (exit {code}).")
}

/// True when the ratatui app should be used (TTY, not forced off).
pub fn tui_enabled() -> bool {
    if std::env::var_os("BULKER_TUI").is_some_and(|v| v == "0") {
        return false;
    }
    if std::env::var_os("NO_COLOR").is_some() {
        return false;
    }
    if std::env::var("TERM").is_ok_and(|t| t.eq_ignore_ascii_case("dumb")) {
        return false;
    }
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;

    fn test_app() -> App {
        let cfg = Config::default();
        App::new(
            cfg,
            PathBuf::from("/tmp/bulker-app-test.toml"),
            Initial::Menu,
        )
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn menu_navigation_wraps_and_opens_login() {
        let mut app = test_app();
        app.handle_key(key(KeyCode::Up)); // wraps to last (Quit)
        assert_eq!(app.menu_idx, MENU.len() - 1);
        app.menu_idx = 4; // Login
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(app.screen, Screen::Login);
    }

    #[test]
    fn help_toggles_with_question_mark() {
        let mut app = test_app();
        app.handle_key(key(KeyCode::Char('?')));
        assert!(app.help);
        app.handle_key(key(KeyCode::Esc));
        assert!(!app.help);
    }

    #[test]
    fn login_tab_switch_and_field_skip() {
        let mut app = test_app();
        app.screen = Screen::Login;
        app.handle_key(key(KeyCode::Char('2')));
        assert_eq!(app.login.tab, Tab::Apple);
        // Source->Browser->Profile->Action skips the file field (browser source)
        app.login.tab = Tab::Youtube;
        app.login.yt_field = YT_SOURCE;
        app.login_move(1);
        assert_eq!(app.login.yt_field, YT_BROWSER);
        app.login_move(1);
        assert_eq!(app.login.yt_field, YT_PROFILE);
        app.login_move(1);
        assert_eq!(app.login.yt_field, YT_ACTION);
    }

    #[test]
    fn settings_cycle_and_tabs() {
        let mut app = test_app();
        app.screen = Screen::Settings;
        assert_eq!(app.cfg.apple_codec, "aac");
        app.setting_cycle(1);
        assert_eq!(app.cfg.apple_codec, "aac-he");
        app.handle_key(key(KeyCode::Char('y')));
        assert_eq!(app.settings_tab, SettingTab::YouTube);
        app.handle_key(key(KeyCode::Char('g')));
        assert_eq!(app.settings_tab, SettingTab::General);
    }

    #[test]
    fn provider_actions_open_login_and_2fa() {
        let mut app = test_app();
        app.screen = Screen::Provider;
        app.provider_idx = 0;
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(app.screen, Screen::Login);
        assert_eq!(app.login.tab, Tab::Youtube);
        app.screen = Screen::Provider;
        app.handle_key(key(KeyCode::Char('2')));
        assert_eq!(app.screen, Screen::Login);
        assert_eq!(app.login.tab, Tab::Apple);
    }

    #[test]
    fn writable_check_detects_writable_and_bad_path() {
        let dir = std::env::temp_dir().join(format!("bulker-writable-test-{}", std::process::id()));
        assert!(check_writable(&dir).is_ok());
        assert!(!dir.join(".bulker-write-test").exists());
        let bad = dir.join("file-not-dir");
        std::fs::write(&bad, b"x").unwrap();
        assert!(check_writable(&bad).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn renders_menu_and_login_with_test_backend() {
        use ratatui::backend::TestBackend;
        let mut app = test_app();
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| app.draw(f)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("Download music"), "{text}");
        assert!(text.contains("Login"), "{text}");

        app.screen = Screen::Login;
        app.login.tab = Tab::Apple;
        terminal.draw(|f| app.draw(f)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("wrapper-v2"), "{text}");
        assert!(text.contains("Apple ID"), "{text}");

        app.screen = Screen::Provider;
        terminal.draw(|f| app.draw(f)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("Providers & accounts"), "{text}");
        assert!(text.contains("Login YouTube Music"), "{text}");
        assert!(text.contains("Restart wrapper-v2"), "{text}");
    }
}
