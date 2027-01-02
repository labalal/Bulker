//! Cross-platform configuration for Bulker.
//!
//! One TOML file, no environment magic beyond optional overrides. On Linux
//! it lives in `$XDG_CONFIG_HOME/bulker/config.toml`; on Windows in
//! `%APPDATA%\Bulker\config.toml`. Secrets are never stored here: YouTube
//! cookies stay in the browser, and Apple auth stays in gamdl/wrapper-v2.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_FORMAT: &str = "opus";
pub const DEFAULT_APPLE_CODEC: &str = "aac";
pub const DEFAULT_WRAPPER_URL: &str = "http://127.0.0.1:8080";
pub const DEFAULT_PHONE_DIR: &str = "/storage/emulated/0/Music";
pub const BROWSERS: &[&str] = &[
    "firefox", "chrome", "chromium", "brave", "edge", "opera", "vivaldi", "safari",
];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Config {
    /// yt-dlp browser name, optionally with a profile: `firefox` or
    /// `chrome:Default`. Empty means use `youtube_cookies_file` if present.
    #[serde(default)]
    pub browser: String,
    #[serde(default = "default_format")]
    pub youtube_format: String,
    #[serde(default)]
    pub youtube_cookies_file: Option<String>,
    #[serde(default)]
    pub ytdlp_plugin_dir: Option<String>,
    #[serde(default = "default_apple_codec")]
    pub apple_codec: String,
    /// Ordered fallback list, e.g. `alac,aac`. Wins over `apple_codec`.
    #[serde(default)]
    pub apple_priority: Option<String>,
    /// Convert new Apple .m4a downloads to FLAC (lossless).
    #[serde(default)]
    pub apple_to_flac: bool,
    /// Terminal UI palette: `auto`, `apple`, or `youtube`.
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_wrapper_url")]
    pub wrapper_url: String,
    /// Directory that contains wrapper-v2's compose file.
    #[serde(default)]
    pub wrapper_dir: Option<String>,
    #[serde(default = "default_download_dir")]
    pub download_dir: String,
    #[serde(default)]
    pub adb_device: Option<String>,
    #[serde(default = "default_phone_dir")]
    pub phone_music_dir: String,
    /// Push new downloads to the adb phone automatically after a download.
    #[serde(default)]
    pub auto_push: bool,
    /// Allow re-downloads / duplicates: overwrite existing Apple/YouTube
    /// files and allow duplicate URLs in the queue.
    #[serde(default)]
    pub allow_duplicates: bool,
    /// Route yt-dlp downloads through aria2c when it is installed.
    #[serde(default)]
    pub use_aria2c: bool,
    /// Parallel connections/fragments. 16 is the tested default.
    #[serde(default = "default_aria2c_connections")]
    pub aria2c_connections: u32,
    /// Network cap in KiB/s. 0 means no explicit cap.
    #[serde(default)]
    pub rate_limit_kib: u64,
    /// yt-dlp `--sleep-requests` seconds (pacing to avoid bot detection).
    #[serde(default = "default_sleep_requests")]
    pub sleep_requests: f64,
    /// yt-dlp `--sleep-interval` seconds between playlist items.
    #[serde(default = "default_sleep_interval")]
    pub sleep_interval: f64,
    /// Retries per download on network errors before the queue pauses.
    #[serde(default = "default_retries")]
    pub retries: u32,
    /// Seconds yt-dlp waits between retries.
    #[serde(default = "default_retry_sleep")]
    pub retry_sleep: u32,
    /// Extra delay between queued URLs in milliseconds.
    #[serde(default = "default_request_delay_ms")]
    pub request_delay_ms: u64,
    /// Queue retry attempts after a network stop.
    #[serde(default = "default_queue_attempts")]
    pub queue_attempts: u32,
    /// Queue pause in seconds before each retry.
    #[serde(default = "default_queue_pause_secs")]
    pub queue_pause_secs: u64,
    /// Write local-only OpenTelemetry-style spans/metrics to telemetry.jsonl.
    /// Bulker never sends telemetry over the network.
    #[serde(default = "default_true")]
    pub telemetry: bool,
    /// Rotate telemetry.jsonl when it reaches this many bytes.
    #[serde(default = "default_telemetry_max_bytes")]
    pub telemetry_max_bytes: u64,
}

fn default_format() -> String {
    DEFAULT_FORMAT.into()
}
fn default_apple_codec() -> String {
    DEFAULT_APPLE_CODEC.into()
}
fn default_theme() -> String {
    "auto".into()
}
fn default_wrapper_url() -> String {
    DEFAULT_WRAPPER_URL.into()
}
fn default_phone_dir() -> String {
    DEFAULT_PHONE_DIR.into()
}
fn default_download_dir() -> String {
    download_dir_default().to_string_lossy().into_owned()
}
fn default_aria2c_connections() -> u32 {
    16
}
fn default_sleep_requests() -> f64 {
    1.0
}
fn default_sleep_interval() -> f64 {
    2.0
}
fn default_retries() -> u32 {
    10
}
fn default_retry_sleep() -> u32 {
    5
}
fn default_request_delay_ms() -> u64 {
    1500
}
fn default_queue_attempts() -> u32 {
    3
}
fn default_queue_pause_secs() -> u64 {
    30
}
fn default_true() -> bool {
    true
}
fn default_telemetry_max_bytes() -> u64 {
    5 * 1024 * 1024
}

impl Default for Config {
    fn default() -> Self {
        Self {
            browser: String::new(),
            youtube_format: default_format(),
            youtube_cookies_file: None,
            ytdlp_plugin_dir: None,
            apple_codec: default_apple_codec(),
            apple_priority: None,
            apple_to_flac: false,
            theme: default_theme(),
            wrapper_url: default_wrapper_url(),
            wrapper_dir: None,
            download_dir: default_download_dir(),
            adb_device: None,
            phone_music_dir: default_phone_dir(),
            auto_push: false,
            allow_duplicates: false,
            use_aria2c: false,
            aria2c_connections: default_aria2c_connections(),
            rate_limit_kib: 0,
            sleep_requests: default_sleep_requests(),
            sleep_interval: default_sleep_interval(),
            retries: default_retries(),
            retry_sleep: default_retry_sleep(),
            request_delay_ms: default_request_delay_ms(),
            queue_attempts: default_queue_attempts(),
            queue_pause_secs: default_queue_pause_secs(),
            telemetry: true,
            telemetry_max_bytes: default_telemetry_max_bytes(),
        }
    }
}

impl Config {
    /// Load the config file. Returns `(config, path, existed)`.
    pub fn load() -> (Self, PathBuf, bool) {
        let path = config_path();
        let existed = path.is_file();
        let cfg = match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str::<Config>(&text).unwrap_or_default(),
            Err(_) => Config::default(),
        };
        (cfg, path, existed)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create config dir {}: {e}", parent.display()))?;
        }
        let text =
            toml::to_string_pretty(self).map_err(|e| format!("cannot encode config: {e}"))?;
        std::fs::write(path, text)
            .map_err(|e| format!("cannot write config {}: {e}", path.display()))
    }

    pub fn download_dir(&self) -> PathBuf {
        expand_path(&self.download_dir)
    }

    pub fn add_apple_codec(&self) -> bool {
        self.apple_priority.is_some() || self.apple_codec.starts_with("alac")
    }
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .or_else(|| {
            let drive = std::env::var_os("HOMEDRIVE")?;
            let path = std::env::var_os("HOMEPATH")?;
            Some(PathBuf::from(drive).join(path))
        })
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Expand a leading `~`, `~/` or `~\` to the user's home folder.
/// Relative paths and absolute paths are kept as given.
pub fn expand_path(raw: &str) -> PathBuf {
    let text = raw.trim().trim_matches(['"', '\'']);
    if text.is_empty() {
        return PathBuf::new();
    }
    if text == "~" {
        return home_dir();
    }
    if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\")) {
        return home_dir().join(rest);
    }
    PathBuf::from(text)
}

pub fn download_dir_default() -> PathBuf {
    std::env::var_os("BULKER_DOWNLOAD_DIR")
        .map(|p| expand_path(&p.to_string_lossy()))
        .unwrap_or_else(|| home_dir().join("MusicDownloads"))
}

pub fn config_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("BULKER_CONFIG_DIR") {
        return PathBuf::from(dir).join("config.toml");
    }
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata).join("Bulker").join("config.toml");
        }
        return home_dir().join(".bulker").join("config.toml");
    }
    #[cfg(not(windows))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
            return PathBuf::from(xdg).join("bulker").join("config.toml");
        }
        home_dir()
            .join(".config")
            .join("bulker")
            .join("config.toml")
    }
}

pub fn gamdl_config_path() -> PathBuf {
    home_dir().join(".gamdl").join("config.yml")
}

/// Persistent queue: one URL per line, next to config.toml.
pub fn queue_path() -> PathBuf {
    if let Some(p) = std::env::var_os("BULKER_QUEUE_FILE") {
        return expand_path(&p.to_string_lossy());
    }
    config_dir().join("queue.txt")
}

/// Folder that holds config.toml, queue.txt and telemetry.jsonl.
pub fn config_dir() -> PathBuf {
    config_path()
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn telemetry_path() -> PathBuf {
    if let Some(p) = std::env::var_os("BULKER_TELEMETRY_FILE") {
        return expand_path(&p.to_string_lossy());
    }
    config_dir().join("telemetry.jsonl")
}

/// Browser token accepted by yt-dlp. `chrome:Default` and `firefox:default-release`
/// are valid; only the part before `:` has to be a known browser.
pub fn browser_valid(value: &str) -> bool {
    let name = value.split(':').next().unwrap_or("").trim().to_lowercase();
    !name.is_empty() && BROWSERS.contains(&name.as_str())
}

/// Value of a simple `key: value` line in a flat YAML file.
pub fn yaml_value(text: &str, keys: &[&str]) -> Option<String> {
    text.lines().find_map(|line| {
        let (k, v) = line.split_once(':')?;
        let key = k.trim().trim_matches(['"', '\'']).to_lowercase();
        let val = v.trim().trim_matches(['"', '\'']);
        (keys.contains(&key.as_str()) && !val.is_empty() && val != "null").then(|| val.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_names_accept_profile_suffix() {
        assert!(browser_valid("firefox"));
        assert!(browser_valid("chrome:Default"));
        assert!(!browser_valid("netscape"));
        assert!(!browser_valid(""));
    }

    #[test]
    fn yaml_reads_wrapper_url() {
        let y = "  media_user_token: abc\n  wrapper_url: \"http://127.0.0.1:8080\"\n";
        assert_eq!(
            yaml_value(y, &["wrapper_url"]).as_deref(),
            Some("http://127.0.0.1:8080")
        );
    }

    #[test]
    fn expands_tilde_paths() {
        let home = home_dir();
        assert_eq!(expand_path("~/Music"), home.join("Music"));
        assert_eq!(expand_path("~\\Music"), home.join("Music"));
        assert_eq!(expand_path("relative/dir"), PathBuf::from("relative/dir"));
        assert_eq!(expand_path("~"), home);
    }
}
