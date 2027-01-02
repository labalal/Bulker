//! First-run setup, doctor and `config` editing.

use crate::apple::{self, CODECS};
use crate::config::{self, Config, BROWSERS};
use crate::telemetry;
use crate::util;
use crate::wrapper;
use crate::youtube;

const FORMAT_CHOICES: &[&str] = &["opus", "flac", "mp3", "m4a"];
const APPLE_CHOICES: &[&str] = &["aac", "alac", "alac-lossless", "alac-hires"];

pub fn print_tools() {
    println!("Detected tools:");
    for (name, needed) in [
        ("yt-dlp", "required for YouTube"),
        ("ffmpeg", "required for audio extraction"),
        ("ffprobe", "required for lossless checks"),
        ("aria2c", "optional — 16-connection downloader"),
        ("gamdl", "optional — Apple Music"),
        ("docker", "optional — wrapper-v2 for Apple ALAC"),
        ("adb", "optional — push to phone"),
    ] {
        let mark = if util::which(name) {
            "found"
        } else {
            "missing"
        };
        println!("  {name:<8} {mark:<8} ({needed})");
    }
}

pub fn run_setup(cfg: &mut Config, path: &std::path::Path) -> Result<(), String> {
    println!("Bulker setup");
    println!("Config file: {}\n", path.display());
    print_tools();
    println!();

    // 1. Browser for YouTube cookies.
    println!("Which browser are you signed in to YouTube Music with?");
    for (i, b) in BROWSERS.iter().enumerate() {
        println!("  {}. {b}", i + 1);
    }
    println!("  0. None / I will use cookies.txt later");
    let current = if cfg.browser.is_empty() {
        "0".to_string()
    } else {
        cfg.browser.clone()
    };
    loop {
        let input = util::read_line(&format!("Choose 0-{} [{}]: ", BROWSERS.len(), current))
            .unwrap_or_else(|| current.clone());
        let choice = if input.is_empty() {
            current.clone()
        } else {
            input
        };
        if choice == "0" {
            cfg.browser.clear();
            break;
        }
        if let Ok(n) = choice.parse::<usize>() {
            if (1..=BROWSERS.len()).contains(&n) {
                cfg.browser = BROWSERS[n - 1].to_string();
                break;
            }
        } else if config::browser_valid(&choice) {
            // Allow profile suffixes such as chrome:Default.
            cfg.browser = choice;
            break;
        }
        println!("  Invalid choice. Enter a number, or a browser name (optionally with :profile).");
    }
    if cfg.browser.is_empty() {
        println!("  Tip: export cookies.txt later, or re-run setup to pick a browser.");
    } else {
        println!(
            "  yt-dlp will read cookies from {}. Keep that browser signed in.",
            cfg.browser
        );
    }
    println!();

    // 2. Download folder.
    let dir_default = cfg.download_dir.clone();
    let dir = util::read_line(&format!("Download folder [{dir_default}]: ")).unwrap_or_default();
    if !dir.is_empty() {
        cfg.download_dir = config::expand_path(&dir).to_string_lossy().into_owned();
    }
    println!();

    // 3. YouTube format.
    println!("Default YouTube audio format:");
    for (i, f) in FORMAT_CHOICES.iter().enumerate() {
        let extra = match *f {
            "opus" => "best quality, small (recommended)",
            "flac" => "lossless container, large",
            "mp3" => "universal",
            "m4a" => "AAC",
            _ => "",
        };
        println!("  {}. {f}  ({extra})", i + 1);
    }
    let cur_fmt = if FORMAT_CHOICES.contains(&cfg.youtube_format.as_str()) {
        cfg.youtube_format.clone()
    } else {
        "opus".into()
    };
    let input = util::read_line(&format!("Choose 1-4 [{cur_fmt}]: ")).unwrap_or_default();
    if let Ok(n) = input.parse::<usize>() {
        if (1..=FORMAT_CHOICES.len()).contains(&n) {
            cfg.youtube_format = FORMAT_CHOICES[n - 1].to_string();
        }
    } else if FORMAT_CHOICES.contains(&input.as_str()) {
        cfg.youtube_format = input;
    }
    println!();

    // 4. Apple codec and ALAC -> FLAC.
    println!("Apple Music codec (needs gamdl; ALAC also needs wrapper-v2):");
    for (i, c) in APPLE_CHOICES.iter().enumerate() {
        let label = match *c {
            "aac" => "aac — 256 kbps lossy",
            "alac" => "alac — Lossless, CD quality",
            "alac-lossless" => "alac-lossless — Lossless up to 24-bit/48 kHz",
            "alac-hires" => "alac-hires — Hi-Res Lossless up to 24-bit/192 kHz (best)",
            other => other,
        };
        println!("  {}. {label}", i + 1);
    }
    let cur_apple = if APPLE_CHOICES.contains(&cfg.apple_codec.as_str()) {
        cfg.apple_codec.clone()
    } else {
        "aac".into()
    };
    let input = util::read_line(&format!("Choose 1-4 [{cur_apple}]: ")).unwrap_or_default();
    if let Ok(n) = input.parse::<usize>() {
        if (1..=APPLE_CHOICES.len()).contains(&n) {
            cfg.apple_codec = APPLE_CHOICES[n - 1].to_string();
        }
    } else if CODECS.contains(&input.as_str()) {
        cfg.apple_codec = input;
    }
    cfg.apple_to_flac = util::ask_yes(
        "Transcode new lossless Apple .m4a files to FLAC? (lossless only; lossy files are refused)",
    );

    let url_default = cfg.wrapper_url.clone();
    let url = util::read_line(&format!("wrapper-v2 URL [{url_default}]: ")).unwrap_or_default();
    if !url.is_empty() {
        cfg.wrapper_url = url;
    }

    if cfg.apple_codec.starts_with("alac")
        && util::ask_yes("Run the Apple lossless wrapper walkthrough now?")
    {
        apple_walkthrough(cfg);
    }

    cfg.use_aria2c = util::ask_yes(
        "Use aria2c for faster downloads when installed? (balanced 16 connections + pacing)",
    );
    let conns = util::read_line(&format!(
        "aria2c connections (1-32) [{}]: ",
        cfg.aria2c_connections
    ))
    .unwrap_or_default();
    if let Ok(n) = conns.parse::<u32>() {
        cfg.aria2c_connections = n.clamp(1, 32);
    }

    cfg.save(path)?;
    println!("\nSaved: {}", path.display());
    println!("Next:");
    println!(
        "  1. Sign in to https://music.youtube.com in {}.",
        if cfg.browser.is_empty() {
            "your browser".into()
        } else {
            cfg.browser.clone()
        }
    );
    println!("  2. Run: bulker-rs doctor");
    println!("  3. Run: bulker-rs music \"<url>\"");
    println!(
        "  Apple lossless also needs: `bulker-rs wrapper start` + `bulker-rs wrapper auth` (Apple ID + 2FA)"
    );
    Ok(())
}

fn apple_walkthrough(cfg: &mut Config) {
    println!("\nApple lossless walkthrough");
    if !util::which("gamdl") {
        println!("  [missing] gamdl. Install it (external tool):");
        println!("    uv tool install 'gamdl[widevine]'");
        println!("    # or: pipx install 'gamdl[widevine]'");
    } else {
        println!("  [ok] gamdl found");
    }
    if !util::which("docker") {
        println!("  [missing] Docker. Install Docker Desktop (Windows/macOS) or docker + docker compose (Linux).");
        println!("    wrapper-v2 is required for Apple ALAC lossless and Hi-Res Lossless.");
    } else {
        let endpoint = wrapper::endpoint_url(cfg);
        println!("  wrapper-v2 endpoint: {endpoint}");
        if wrapper::tcp_up(&endpoint) {
            println!("  [ok] wrapper-v2 is running");
        } else if util::ask_yes("  wrapper-v2 is not running. Start it now?") {
            let rc = wrapper::run(&["start".to_string()], cfg);
            println!("  wrapper start exit code: {rc}");
        } else {
            println!("  Later: set wrapper_dir, then `bulker-rs wrapper start`");
        }
        println!("  Point wrapper_dir at the folder with wrapper-v2's compose file:");
        let dir = util::read_line("  wrapper_dir (Enter to keep current): ").unwrap_or_default();
        if !dir.is_empty() {
            cfg.wrapper_dir = Some(config::expand_path(&dir).to_string_lossy().into_owned());
            println!("  Saved wrapper_dir in config.");
        }
    }
    println!("  Then sign in once (interactive):");
    println!("    bulker-rs wrapper auth");
    println!("    # Apple ID + 2FA through wrapper-v2 (or run `gamdl auth`)");
    println!("  Do not delete the wrapper volume: it holds your Apple session.");
}

fn mark(ok: bool, required: bool) -> &'static str {
    if ok {
        "[PASS]"
    } else if required {
        "[FAIL]"
    } else {
        "[WARN]"
    }
}

pub fn run_doctor(cfg: &Config, online: bool) -> i32 {
    let mut failures = 0;
    let mut check = |ok: bool, required: bool, what: &str, hint: &str| {
        println!("  {} {what}", mark(ok, required));
        if !ok {
            telemetry::log("warn", "doctor check failed", &[("check", what)]);
            if required {
                failures += 1;
            }
            if !hint.is_empty() {
                println!("         fix: {hint}");
            }
        }
    };

    println!("Bulker doctor");
    println!("Config: {}", config::config_path().display());

    check(
        util::which("yt-dlp"),
        true,
        "yt-dlp",
        "install yt-dlp (https://github.com/yt-dlp/yt-dlp#installation)",
    );
    check(
        util::which("ffmpeg"),
        true,
        "ffmpeg",
        "install ffmpeg (needed for audio extraction and ALAC->FLAC)",
    );
    check(
        util::which("ffprobe"),
        true,
        "ffprobe",
        "install ffmpeg (ffprobe checks lossless codecs before conversion)",
    );
    if util::which("aria2c") {
        println!(
            "  [PASS] aria2c (optional, {} connections)",
            cfg.aria2c_connections.clamp(1, 32)
        );
    } else {
        println!("  [WARN] aria2c not installed (optional; yt-dlp downloader is used)");
    }

    // YouTube auth.
    if !cfg.browser.is_empty() {
        check(
            config::browser_valid(&cfg.browser),
            false,
            &format!("YouTube browser cookies ({})", cfg.browser),
            &format!("set browser to one of: {}", BROWSERS.join(", ")),
        );
    } else if let Some(f) = cfg
        .youtube_cookies_file
        .as_deref()
        .filter(|f| !f.is_empty())
    {
        check(
            std::path::Path::new(f).is_file(),
            false,
            &format!("YouTube cookies.txt ({f})"),
            "export cookies.txt, or run `bulker-rs setup` to choose a browser",
        );
    } else {
        println!(
            "  [WARN] YouTube auth — no browser or cookies.txt configured; run `bulker-rs setup`"
        );
    }
    if let Some(d) = cfg.ytdlp_plugin_dir.as_ref().filter(|d| !d.is_empty()) {
        check(
            std::path::Path::new(d).is_dir(),
            false,
            &format!("yt-dlp plugin dir ({d})"),
            "fix ytdlp_plugin_dir or leave it empty",
        );
    }

    // Apple Music.
    if util::which("gamdl") {
        check(
            wrapper::gamdl_token_or_wrapper_configured(),
            false,
            "gamdl auth config",
            "run `bulker-rs wrapper auth` once",
        );
        let alac = cfg.add_apple_codec();
        if alac {
            check(
                wrapper::wrapper_url_in_gamdl(),
                false,
                "wrapper-v2 configured in gamdl config",
                &format!(
                    "add wrapper_url to {} (or run `bulker-rs wrapper auth`)",
                    config::gamdl_config_path().display()
                ),
            );
        }
    } else {
        println!("  [WARN] gamdl not installed — Apple Music downloads unavailable (optional)");
    }

    let endpoint = wrapper::endpoint_url(cfg);
    if let Some((host, _)) = wrapper::host_port(&endpoint) {
        check(
            wrapper::is_loopback(&host),
            false,
            &format!("wrapper-v2 bound to loopback ({endpoint})"),
            "wrapper-v2 has no auth; use 127.0.0.1 only",
        );
    }
    let up = wrapper::tcp_up(&endpoint);
    check(
        up,
        false,
        &format!("wrapper-v2 reachable at {endpoint}"),
        "run `bulker-rs wrapper start` (only needed for ALAC lossless)",
    );
    if up {
        match wrapper::session_state(&endpoint) {
            Some(s) if s == "logged_out" => {
                println!(
                    "  [WARN] wrapper Apple session is logged_out — run `bulker-rs wrapper auth` and sign in"
                );
            }
            Some(s) => println!("  [PASS] wrapper Apple session: {s}"),
            None => println!("  [WARN] wrapper session state unknown"),
        }
    }

    if util::which("adb") {
        let out = util::run_output("adb", &["devices"]);
        let count = out
            .ok()
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .skip(1)
                    .filter(|l| l.split_whitespace().nth(1) == Some("device"))
                    .count()
            })
            .unwrap_or(0);
        println!(
            "  [{}] adb device ({count} connected)",
            if count > 0 { "PASS" } else { "WARN" }
        );
    }

    if online {
        match youtube::test_auth(cfg) {
            Ok(title) => println!("  [PASS] online YouTube test: {title}"),
            Err(e) => {
                println!("  [WARN] online YouTube test failed: {e}");
                println!("         Check `bulker-rs setup` browser choice and that the browser is signed in.");
            }
        }
    }

    if failures > 0 {
        println!("doctor: {failures} required part(s) failing");
        1
    } else {
        println!("doctor: required parts OK");
        0
    }
}

pub fn print_config(cfg: &Config) {
    let path = config::config_path();
    println!("# {}", path.display());
    println!("# {}", youtube::browser_hint(&cfg.browser));
    println!("{}", toml::to_string_pretty(cfg).unwrap_or_default());
}

pub fn set_config(cfg: &mut Config, key: &str, value: &str) -> Result<(), String> {
    let v = value.trim();
    match key {
        "browser" => {
            if v.is_empty() {
                cfg.browser.clear();
            } else if config::browser_valid(v) {
                cfg.browser = v.to_string();
            } else {
                return Err(format!(
                    "unknown browser '{v}' (use {})",
                    BROWSERS.join(", ")
                ));
            }
        }
        "youtube_format" => {
            if !FORMAT_CHOICES.contains(&v) {
                return Err(format!(
                    "unknown format '{v}' (use {})",
                    FORMAT_CHOICES.join("|")
                ));
            }
            cfg.youtube_format = v.into();
        }
        "youtube_cookies_file" => {
            cfg.youtube_cookies_file =
                nonempty(v).map(|p| config::expand_path(&p).to_string_lossy().into_owned());
        }
        "ytdlp_plugin_dir" => {
            cfg.ytdlp_plugin_dir =
                nonempty(v).map(|p| config::expand_path(&p).to_string_lossy().into_owned());
        }
        "apple_codec" => {
            if !apple::CODECS.contains(&v) {
                return Err(format!("unknown Apple codec '{v}'"));
            }
            cfg.apple_codec = v.into();
        }
        "apple_priority" => {
            if !v.is_empty() {
                for tok in v.split(',') {
                    if !apple::CODECS.contains(&tok.trim()) {
                        return Err(format!("unknown Apple codec '{}'", tok.trim()));
                    }
                }
            }
            cfg.apple_priority = nonempty(v);
        }
        "apple_to_flac" => {
            cfg.apple_to_flac = matches!(v.to_lowercase().as_str(), "1" | "true" | "yes" | "on");
        }
        "theme" => {
            if !matches!(
                v.to_lowercase().as_str(),
                "auto"
                    | "apple"
                    | "apple-music"
                    | "applemusic"
                    | "youtube"
                    | "youtube-music"
                    | "ytm"
                    | "red"
            ) {
                return Err("theme must be auto, apple, or youtube".into());
            }
            cfg.theme = v.to_lowercase();
        }
        "wrapper_url" => {
            if v.is_empty() {
                return Err("wrapper_url cannot be empty".into());
            }
            cfg.wrapper_url = v.into();
        }
        "wrapper_dir" => {
            cfg.wrapper_dir =
                nonempty(v).map(|p| config::expand_path(&p).to_string_lossy().into_owned());
        }
        "download_dir" => {
            if v.is_empty() {
                return Err("download_dir cannot be empty".into());
            }
            cfg.download_dir = config::expand_path(v).to_string_lossy().into_owned();
        }
        "adb_device" => cfg.adb_device = nonempty(v),
        "phone_music_dir" => {
            if v.is_empty() {
                return Err("phone_music_dir cannot be empty".into());
            }
            cfg.phone_music_dir = v.into();
        }
        "auto_push" => {
            cfg.auto_push = matches!(v.to_lowercase().as_str(), "1" | "true" | "yes" | "on");
        }
        "allow_duplicates" => {
            cfg.allow_duplicates = matches!(v.to_lowercase().as_str(), "1" | "true" | "yes" | "on");
        }
        "use_aria2c" => {
            cfg.use_aria2c = matches!(v.to_lowercase().as_str(), "1" | "true" | "yes" | "on");
        }
        "aria2c_connections" => {
            let n: u32 = v
                .parse()
                .map_err(|_| "aria2c_connections needs an integer")?;
            cfg.aria2c_connections = n.clamp(1, 32);
        }
        "rate_limit_kib" => {
            cfg.rate_limit_kib = v.parse().map_err(|_| "rate_limit_kib needs a number")?;
        }
        "sleep_requests" => {
            cfg.sleep_requests = v.parse().map_err(|_| "sleep_requests needs a number")?;
        }
        "sleep_interval" => {
            cfg.sleep_interval = v.parse().map_err(|_| "sleep_interval needs a number")?;
        }
        "retries" => {
            cfg.retries = v.parse().map_err(|_| "retries needs an integer")?;
        }
        "retry_sleep" => {
            cfg.retry_sleep = v.parse().map_err(|_| "retry_sleep needs an integer")?;
        }
        "request_delay_ms" => {
            cfg.request_delay_ms = v.parse().map_err(|_| "request_delay_ms needs an integer")?;
        }
        "queue_attempts" => {
            cfg.queue_attempts = v.parse().map_err(|_| "queue_attempts needs an integer")?;
        }
        "queue_pause_secs" => {
            cfg.queue_pause_secs = v.parse().map_err(|_| "queue_pause_secs needs an integer")?;
        }
        "telemetry" => {
            cfg.telemetry = matches!(v.to_lowercase().as_str(), "1" | "true" | "yes" | "on");
        }
        "telemetry_max_bytes" => {
            cfg.telemetry_max_bytes = v
                .parse()
                .map_err(|_| "telemetry_max_bytes needs an integer")?;
        }
        _ => {
            return Err(
                "unknown key (browser, youtube_format, youtube_cookies_file, ytdlp_plugin_dir, \
                 apple_codec, apple_priority, apple_to_flac, theme, wrapper_url, wrapper_dir, \
                 download_dir, adb_device, phone_music_dir, auto_push, allow_duplicates, \
                 use_aria2c, aria2c_connections, rate_limit_kib, sleep_requests, sleep_interval, \
                 retries, retry_sleep, request_delay_ms, queue_attempts, queue_pause_secs, \
                 telemetry, telemetry_max_bytes)"
                    .into(),
            )
        }
    }
    Ok(())
}

fn nonempty(v: &str) -> Option<String> {
    (!v.is_empty()).then(|| v.to_string())
}
