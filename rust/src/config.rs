use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

/// Tiny hand-rolled .env loader (project decided against dotenv crates to
/// keep the dependency list short). Lines of KEY=VALUE are pushed into the
/// process environment if not already set. Values may be quoted, comments
/// (#) allowed.
fn load_dotenv(path: &str) {
    if let Ok(content) = std::fs::read_to_string(path) {
        for line in content.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut split = line.splitn(2, '=');
            let (Some(key), Some(value)) = (split.next(), split.next()) else {
                continue;
            };
            let key = key.trim();
            let mut value = value.trim().to_string();
            if value.len() >= 2
                && ((value.starts_with('"') && value.ends_with('"'))
                    || (value.starts_with('\'') && value.ends_with('\'')))
            {
                value = value[1..value.len() - 1].to_string();
            }
            if std::env::var(key).is_err() {
                std::env::set_var(key, value);
            }
        }
    }
}

pub struct Config {
    pub cookies_file: String,
    /// Borrow cookies straight from a browser profile (yt-dlp
    /// --cookies-from-browser), so no manual cookies.txt export is needed.
    pub youtube_cookies_from_browser: Option<String>,
    /// Directory holding yt-dlp plugins such as the bgutil PO-token
    /// provider (the gamdl-style managed auth for YouTube).
    pub ytdlp_plugin_dir: Option<String>,
    pub archive_file: String,
    // legacy; rescued into songs_archive at startup
    pub temp_workspace_dir: String,
    pub songs_archive_dir: String,
    pub queue_db_path: String,
    pub log_file: String,
    pub plugins_dir: String,
    pub config_dir: String,
    pub host: String,
    pub port: u16,
    pub aria2c_connections: i64,
    pub concurrency_default: usize,
    pub concurrency_max: usize,
    pub search_result_limit: usize,
    pub auto_remove_delay_seconds: u64,
    pub history_limit: usize,
    pub download_retries: i64,
    pub socket_timeout: i64,
    pub auto_retry_attempts: usize,
    pub auto_retry_backoff_seconds: u64,
    pub default_rate_limit_kibs: i64,
    pub thumbnail_max_dimension: i64,
    /// wrapper-v2 checkout holding compose.yaml (for `bulker wrapper`).
    /// WRAPPER_V2_DIR, falling back to WRAPPER_DIR; None = auto-discover
    /// (~/wrapper-v2, ~/Projects/wrapper-v2, docker compose labels).
    pub wrapper_dir: Option<String>,
    /// Explicit wrapper-v2 endpoint override (WRAPPER_URL). None = take
    /// wrapper_url from ~/.gamdl/config.yml, else http://127.0.0.1:8080.
    pub wrapper_url: Option<String>,
    /// Provider defaults written by the tabbed settings page (`bulker
    /// settings`). All optional: unset = interactive prompt / gamdl or
    /// yt-dlp default. CLI flags always win over these.
    pub apple_codec: Option<String>,
    pub apple_priority: Option<String>,
    pub apple_segments: Option<u64>,
    pub youtube_format: Option<String>,
    /// premium-only | premium-preferred | best (see ytdlp::format_selector).
    pub youtube_quality: String,
    pub aria2c_enabled: bool,
}

fn getenv(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

fn getenv_num<T: std::str::FromStr>(key: &str, default: T) -> T {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn get_base_dir() -> PathBuf {
    if let Ok(base) = std::env::var("BULKER_BASE_PATH") {
        if !base.trim().is_empty() {
            return PathBuf::from(base);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join("Projects").join("Bulker");
    }
    PathBuf::from(".")
}

fn resolve_path(key: &str, default: &str, base: &Path) -> String {
    let value = getenv(key, default);
    let path = Path::new(&value);
    if path.is_absolute() {
        value
    } else {
        base.join(path).to_string_lossy().into_owned()
    }
}

static CONFIG: OnceLock<Config> = OnceLock::new();

pub fn config() -> &'static Config {
    CONFIG.get().expect("config initialized")
}

pub fn try_config() -> Option<&'static Config> {
    CONFIG.get()
}

fn getenv_opt(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.trim().is_empty())
}

pub fn init() {
    let base = get_base_dir();
    let dotenv_path = base.join(".env");
    load_dotenv(&dotenv_path.to_string_lossy());
    if let Err(e) = std::fs::create_dir_all(&base) {
        eprintln!(
            "warning: could not create Bulker base directory {}: {e}",
            base.display()
        );
    }

    let cookies_file = resolve_path("COOKIES_FILE", "cookies.txt", &base);
    let archive_file = resolve_path("ARCHIVE_FILE", "archive.txt", &base);
    
    let temp_workspace_dir = resolve_path("TEMP_WORKSPACE_DIR", "temp_workspace", &base);
    let songs_archive_dir = resolve_path("SONGS_ARCHIVE_DIR", "Songs_archive", &base);
    let queue_db_path = resolve_path("QUEUE_DB_PATH", "queue.db", &base);
    let log_file = resolve_path("LOG_FILE", "app.log", &base);
    let plugins_dir = resolve_path("PLUGINS_DIR", "plugins", &base);
    let config_dir = resolve_path("CONFIG_DIR", "config", &base);

    let _ = CONFIG.set(Config {
        cookies_file,
        youtube_cookies_from_browser: getenv_opt("YT_COOKIES_FROM_BROWSER"),
        ytdlp_plugin_dir: getenv_opt("YTDLP_PLUGIN_DIR"),
        archive_file,
        
        temp_workspace_dir,
        songs_archive_dir,
        queue_db_path,
        log_file,
        plugins_dir,
        config_dir,
        host: getenv("HOST", "127.0.0.1"),
        port: getenv_num("PORT", 8000),
        aria2c_connections: getenv_num("ARIA2C_CONNECTIONS", 16),
        concurrency_default: getenv_num("DEFAULT_CONCURRENCY", 3),
        concurrency_max: getenv_num("MAX_CONCURRENCY", 6),
        search_result_limit: getenv_num("SEARCH_RESULT_LIMIT", 8),
        auto_remove_delay_seconds: getenv_num("AUTO_REMOVE_DELAY_SECONDS", 3),
        history_limit: getenv_num("HISTORY_LIMIT", 200),
        download_retries: getenv_num("DOWNLOAD_RETRIES", 10),
        socket_timeout: getenv_num("SOCKET_TIMEOUT", 30),
        auto_retry_attempts: getenv_num("AUTO_RETRY_ATTEMPTS", 3),
        auto_retry_backoff_seconds: getenv_num("AUTO_RETRY_BACKOFF_SECONDS", 15),
        default_rate_limit_kibs: getenv_num("RATE_LIMIT_KIBS", 0),
        thumbnail_max_dimension: getenv_num("THUMBNAIL_MAX_DIMENSION", 320),
        wrapper_dir: getenv_opt("WRAPPER_V2_DIR").or_else(|| getenv_opt("WRAPPER_DIR")),
        wrapper_url: getenv_opt("WRAPPER_URL"),
        apple_codec: getenv_opt("APPLE_CODEC"),
        apple_priority: getenv_opt("APPLE_PRIORITY"),
        apple_segments: std::env::var("APPLE_SEGMENTS").ok().and_then(|v| v.parse().ok()),
        youtube_format: getenv_opt("YOUTUBE_FORMAT"),
        youtube_quality: getenv("YOUTUBE_QUALITY", "premium-preferred"),
        aria2c_enabled: matches!(
            getenv("ARIA2C_ENABLED", "").to_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ),
    });
}

static COOKIES_EXPIRED: AtomicBool = AtomicBool::new(false);

pub fn set_cookies_expired() {
    COOKIES_EXPIRED.store(true, Ordering::Relaxed);
}

pub fn cookies_expired() -> bool {
    COOKIES_EXPIRED.load(Ordering::Relaxed)
}

pub fn acknowledge_cookies_expiry() {
    COOKIES_EXPIRED.store(false, Ordering::Relaxed);
}

// --- persisted settings (.env writer, used by `bulker settings`) ------------

/// Live value of a setting: process env first (the settings page updates it
/// via `save_env_values`, so changes apply to new downloads in the same
/// session), which is also where `.env` values were loaded into at init.
pub fn env_setting(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.trim().is_empty())
}

pub fn dotenv_path() -> PathBuf {
    get_base_dir().join(".env")
}

fn quote_env_value(v: &str) -> String {
    let needs_quotes = v.is_empty()
        || v.chars()
            .any(|c| c.is_whitespace() || c == '#' || c == '"' || c == '\'');
    if needs_quotes {
        format!("\"{}\"", v.replace('"', "'"))
    } else {
        v.to_string()
    }
}

/// Apply `KEY=value` updates (None = remove the line) to .env text, preserving
/// comments and untouched lines. Pure, so it is unit-testable.
pub fn update_env_text(existing: &str, updates: &[(&str, Option<&str>)]) -> String {
    let mut lines: Vec<String> = existing.lines().map(str::to_string).collect();
    for &(key, value) in updates {
        let pos = lines.iter().position(|l| {
            let l = l.trim();
            !l.starts_with('#')
                && l.split_once('=').is_some_and(|(k, _)| k.trim() == key)
        });
        match (pos, value) {
            (Some(i), Some(v)) => lines[i] = format!("{key}={}", quote_env_value(v)),
            (Some(i), None) => {
                lines.remove(i);
            }
            (None, Some(v)) => lines.push(format!("{key}={}", quote_env_value(v))),
            (None, None) => {}
        }
    }
    if lines.is_empty() {
        String::new()
    } else {
        let mut out = lines.join("\n");
        out.push('\n');
        out
    }
}

/// Persist settings to `.env` (atomic write, 0600) and update the live
/// process env so the rest of this session sees the new values immediately.
pub fn save_env_values(updates: &[(&str, Option<&str>)]) -> Result<PathBuf, String> {
    let path = dotenv_path();
    let base = get_base_dir();
    std::fs::create_dir_all(&base)
        .map_err(|e| format!("cannot create {}: {e}", base.display()))?;
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    let text = update_env_text(&existing, updates);
    let tmp = base.join(format!(".env.tmp.{}", std::process::id()));
    std::fs::write(&tmp, &text).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, &path)
        .map_err(|e| format!("cannot replace {}: {e}", path.display()))?;
    for &(key, value) in updates {
        match value {
            Some(v) => std::env::set_var(key, v),
            None => std::env::remove_var(key),
        }
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_text_replace_append_remove() {
        let existing = "# comment\nAPPLE_CODEC=aac\nOTHER=keep\nYT_COOKIES_FROM_BROWSER=firefox\n";
        let out = update_env_text(
            existing,
            &[
                ("APPLE_CODEC", Some("alac-lossless")),
                ("YOUTUBE_QUALITY", Some("premium-only")),
                ("YT_COOKIES_FROM_BROWSER", None),
            ],
        );
        assert!(out.contains("APPLE_CODEC=alac-lossless"), "{out}");
        assert!(out.contains("YOUTUBE_QUALITY=premium-only"), "{out}");
        assert!(out.contains("OTHER=keep"), "{out}");
        assert!(out.contains("# comment"), "{out}");
        assert!(!out.contains("YT_COOKIES_FROM_BROWSER="), "{out}");
        // commented-out key is not treated as the live line
        let out = update_env_text("#APPLE_CODEC=aac\n", &[("APPLE_CODEC", Some("alac"))]);
        assert!(out.contains("#APPLE_CODEC=aac"), "{out}");
        assert!(out.contains("\nAPPLE_CODEC=alac\n"), "{out}");
    }

    #[test]
    fn env_text_quoting() {
        let out = update_env_text("", &[("MUSIC_DOWNLOADS_DIR", Some("/home/me/My Music"))]);
        assert_eq!(out, "MUSIC_DOWNLOADS_DIR=\"/home/me/My Music\"\n");
        assert_eq!(quote_env_value("plain-value_1"), "plain-value_1");
    }
}
