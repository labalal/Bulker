//! YouTube / YouTube Music provider. Thin wrapper around yt-dlp.
//! Cookies come from the browser chosen in setup, so a user gets signed-in
//! quality without exporting cookies.txt by hand.

use crate::config::{self, Config};
use crate::util;

pub const FORMATS: &[&str] = &["opus", "flac", "mp3", "m4a"];

pub struct Options {
    pub format: Option<String>,
    pub dir: Option<String>,
    pub aria2c: Option<bool>,
    pub allow_duplicates: Option<bool>,
}

fn parse_query(qs: &str) -> Vec<(String, String)> {
    qs.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| match p.split_once('=') {
            Some((k, v)) => (k.to_string(), v.to_string()),
            None => (p.to_string(), String::new()),
        })
        .collect()
}

/// Every YouTube input goes to music.youtube.com: the Music surface exposes
/// the Premium ~256 kbps Opus stream (itag 774).
pub fn to_music_youtube_url(url: &str) -> String {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url)
        .trim_end_matches('/');
    let (host_path, raw_query) = rest.split_once('?').unwrap_or((rest, ""));
    let host_path = host_path.split('#').next().unwrap_or(host_path);
    let (host, path) = match host_path.split_once('/') {
        Some((h, p)) => (h.to_lowercase(), p.to_string()),
        None => (host_path.to_lowercase(), String::new()),
    };
    let query = raw_query.split('#').next().unwrap_or(raw_query);

    if host == "music.youtube.com" {
        return normalize_keep(url);
    }
    if !matches!(
        host.as_str(),
        "www.youtube.com" | "youtube.com" | "m.youtube.com" | "youtu.be"
    ) {
        return url.to_string();
    }

    let qs = parse_query(query);
    let video_id = if host == "youtu.be" {
        path.split('/')
            .next()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    } else if let Some(rest) = path.strip_prefix("shorts/") {
        rest.split('/')
            .next()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    } else {
        qs.iter().find(|(k, _)| k == "v").map(|(_, v)| v.clone())
    };

    if let Some(v) = video_id {
        let mut params = vec![format!("v={v}")];
        if let Some((_, list)) = qs.iter().find(|(k, _)| k == "list") {
            params.push(format!("list={list}"));
        }
        return format!("https://music.youtube.com/watch?{}", params.join("&"));
    }
    if let Some((_, list)) = qs.iter().find(|(k, _)| k == "list") {
        return format!("https://music.youtube.com/playlist?list={list}");
    }
    normalize_keep(url)
}

fn normalize_keep(url: &str) -> String {
    let stripped: String = url.chars().filter(|c| *c != ' ' && *c != '\t').collect();
    let stripped = stripped
        .split('#')
        .next()
        .unwrap_or(&stripped)
        .trim_end_matches('/');
    stripped.to_string()
}

pub fn clean_urls(urls: &[String]) -> Vec<String> {
    urls.iter()
        .map(|u| to_music_youtube_url(u.trim()))
        .filter(|u| util::valid_url(u))
        .collect()
}

pub fn auth_args(cfg: &Config) -> Vec<String> {
    let mut args = Vec::new();
    if !cfg.browser.trim().is_empty() {
        args.push("--cookies-from-browser".into());
        args.push(cfg.browser.trim().to_string());
    } else if let Some(path) = &cfg.youtube_cookies_file {
        let expanded = config::expand_path(path);
        if !path.trim().is_empty() && expanded.is_file() {
            args.push("--cookies".into());
            args.push(expanded.to_string_lossy().into_owned());
        }
    }
    if let Some(d) = cfg
        .ytdlp_plugin_dir
        .as_ref()
        .filter(|d| !d.trim().is_empty())
    {
        args.push("--plugin-dirs".into());
        args.push(config::expand_path(d).to_string_lossy().into_owned());
    }
    args
}

pub fn download(urls: &[String], cfg: &Config, opts: &Options) -> Result<(), String> {
    if !util::which("yt-dlp") {
        return Err(
            "yt-dlp not found on PATH. Install it: https://github.com/yt-dlp/yt-dlp#installation"
                .into(),
        );
    }
    let urls = clean_urls(urls);
    if urls.is_empty() {
        return Err("no valid YouTube/URL input".into());
    }
    let fmt = opts
        .format
        .clone()
        .unwrap_or_else(|| cfg.youtube_format.clone());
    if !FORMATS.contains(&fmt.as_str()) {
        return Err(format!(
            "unknown format '{fmt}' (use {})",
            FORMATS.join("|")
        ));
    }
    let dir = opts
        .dir
        .as_deref()
        .map(config::expand_path)
        .unwrap_or_else(|| cfg.download_dir());
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let template = dir.join("%(uploader)s/%(title)s [%(id)s].%(ext)s");

    let use_aria2c = opts.aria2c.unwrap_or(cfg.use_aria2c);
    let aria2c_ok = util::which("aria2c");
    if use_aria2c && !aria2c_ok {
        eprintln!("warning: aria2c requested but not on PATH; falling back to yt-dlp's downloader");
    }
    let active_aria2c = use_aria2c && aria2c_ok;

    let mut args: Vec<String> = vec![
        "-x".into(),
        "--audio-format".into(),
        fmt.clone(),
        "--audio-quality".into(),
        "0".into(),
        "--restrict-filenames".into(),
        "--continue".into(),
        "--extractor-args".into(),
        "youtube:player_client=web".into(),
        "-o".into(),
        template.to_string_lossy().into_owned(),
    ];
    args.extend(network_args(cfg, active_aria2c));
    if opts.allow_duplicates.unwrap_or(cfg.allow_duplicates) {
        args.push("--force-overwrites".into());
    }
    args.extend(auth_args(cfg));
    if matches!(fmt.as_str(), "flac" | "mp3" | "m4a") {
        args.push("--embed-thumbnail".into());
    }
    args.push("--".into());
    args.extend(urls);

    println!(
        "[YouTube -> yt-dlp {fmt}{}]",
        if active_aria2c { " + aria2c" } else { "" }
    );
    util::run_inherit("yt-dlp", &args)
}

/// Retry, pacing and throughput controls. Pacing (`--sleep-requests`,
/// `--sleep-interval`) plus retries make long playlists look less like a
/// bot burst; `rate_limit_kib` caps the bandwidth when set.
pub fn network_args(cfg: &Config, aria2c: bool) -> Vec<String> {
    let mut a = vec![
        "--retries".to_string(),
        cfg.retries.max(1).to_string(),
        "--fragment-retries".to_string(),
        cfg.retries.max(1).to_string(),
        "--retry-sleep".to_string(),
        format!("{}:10", cfg.retry_sleep.max(1)),
    ];
    if cfg.sleep_requests > 0.0 {
        a.push("--sleep-requests".into());
        a.push(format!("{}", cfg.sleep_requests));
    }
    if cfg.sleep_interval > 0.0 {
        a.push("--sleep-interval".into());
        a.push(format!("{}", cfg.sleep_interval));
        a.push("--max-sleep-interval".into());
        a.push(format!("{}", cfg.sleep_interval * 2.0));
    }
    if cfg.rate_limit_kib > 0 {
        a.push("--limit-rate".into());
        a.push(format!("{}K", cfg.rate_limit_kib));
    }
    if aria2c {
        let conns = cfg.aria2c_connections.clamp(1, 32);
        let per_server = conns.min(16);
        let mut d = format!(
            "aria2c:-c -x{conns} -s{conns} --min-split-size=1M --max-connection-per-server={per_server}"
        );
        if cfg.rate_limit_kib > 0 {
            d.push_str(&format!(
                " --max-overall-download-limit={}K",
                cfg.rate_limit_kib
            ));
        }
        a.push("--external-downloader".into());
        a.push("aria2c".into());
        a.push("--downloader-args".into());
        a.push(d);
    }
    a
}

/// Optional online auth check used by `doctor --online`.
pub fn test_auth(cfg: &Config) -> Result<String, String> {
    if !util::which("yt-dlp") {
        return Err("yt-dlp not found".into());
    }
    let mut args: Vec<String> = vec![
        "--simulate".into(),
        "--no-warnings".into(),
        "--print".into(),
        "%(title)s".into(),
        "--extractor-args".into(),
        "youtube:player_client=web".into(),
    ];
    args.extend(auth_args(cfg));
    args.push("https://music.youtube.com/watch?v=dQw4w9WgXcQ".into());
    let out = util::run_output("yt-dlp", &args).map_err(|e| format!("cannot run yt-dlp: {e}"))?;
    let title = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() && !title.is_empty() {
        Ok(title)
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() {
            "yt-dlp returned no output".into()
        } else {
            err.lines().last().unwrap_or(&err).to_string()
        })
    }
}

/// Build a printable command line for setup/help.
pub fn browser_hint(browser: &str) -> String {
    if browser.trim().is_empty() {
        "no browser cookies configured".into()
    } else if config::browser_valid(browser) {
        format!("cookies from browser: {browser}")
    } else {
        format!(
            "unknown browser '{browser}' (use {})",
            config::BROWSERS.join(", ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_watch_and_short_links() {
        assert_eq!(
            to_music_youtube_url("https://www.youtube.com/watch?v=abc123"),
            "https://music.youtube.com/watch?v=abc123"
        );
        assert_eq!(
            to_music_youtube_url("https://youtu.be/abc123?si=x"),
            "https://music.youtube.com/watch?v=abc123"
        );
        assert_eq!(
            to_music_youtube_url("https://www.youtube.com/playlist?list=PL1"),
            "https://music.youtube.com/playlist?list=PL1"
        );
        assert_eq!(
            to_music_youtube_url("https://example.com/a"),
            "https://example.com/a"
        );
    }

    #[test]
    fn auth_prefers_browser_then_file() {
        let cfg = Config {
            browser: "firefox".into(),
            ..Config::default()
        };
        assert_eq!(
            auth_args(&cfg),
            vec!["--cookies-from-browser".to_string(), "firefox".to_string()]
        );
    }

    #[test]
    fn aria2c_uses_balanced_connections() {
        let cfg = Config::default();
        let args = network_args(&cfg, true);
        let joined = args.join(" ");
        assert!(joined.contains("-x16 -s16"));
        assert!(joined.contains("--max-connection-per-server=16"));
        assert!(joined.contains("--sleep-requests 1"));
    }
}
