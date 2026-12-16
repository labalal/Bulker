//! `music` + `push` commands: the Rust replacement for the two shell scripts
//! `music-tui.sh` (paste URLs -> download -> one push prompt at the end) and
//! `push-music.sh` (copy ~/MusicDownloads to the phone over adb).
//!
//! Deliberately boring std-only code: no gum, no marker-file tricks, no
//! unquoted word splitting. Session files are found by diffing a before/after
//! snapshot of the download dir, so a file can never be counted twice.

use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const AUDIO_EXTS: &[&str] = &["m4a", "aac", "alac", "flac", "opus", "mp3", "ogg"];
const DEFAULT_SERIAL: &str = "21d81470"; // the OnePlus, as hardcoded in the shell scripts
pub(crate) const FORMATS: &[(&str, &str)] = &[
    ("flac", "flac (LOSSLESS CD quality, large)"),
    ("opus", "opus (best quality, small)"),
    ("mp3", "mp3 320kbps (universal)"),
    ("m4a", "m4a AAC (best quality)"),
];

pub(crate) fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub(crate) fn download_dir() -> PathBuf {
    std::env::var("MUSIC_DOWNLOADS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| home_dir().join("MusicDownloads"))
}

fn phone_music_dir() -> String {
    std::env::var("ANDROID_MUSIC_DIR").unwrap_or_else(|_| "/storage/emulated/0/Music".into())
}

fn preferred_device(cli: Option<String>) -> Option<String> {
    cli.or_else(|| std::env::var("ANDROID_SERIAL").ok())
        .filter(|s| !s.is_empty())
}

fn is_audio(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTS.iter().any(|a| a.eq_ignore_ascii_case(e)))
}

/// All audio files under `dir`, sorted. Simple iterative walk, no walkdir crate.
pub(crate) fn collect_audio(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if is_audio(&p) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// All audio files under `dirs`, de-duplicated and sorted.
pub(crate) fn scan_library_files_in(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for d in dirs {
        for f in collect_audio(d) {
            if !out.contains(&f) {
                out.push(f);
            }
        }
    }
    out.sort();
    out
}

/// The on-disk library: download dir + configured archive dir. This is
/// the ground truth for `bulker songs` — the SQLite `songs` catalog
/// was only ever written by the removed server pipeline, so live
/// downloads (gamdl/yt-dlp direct) must be listed from disk instead.
pub(crate) fn scan_library_files() -> Vec<PathBuf> {
    let mut dirs = vec![download_dir()];
    if let Some(cfg) = crate::config::try_config() {
        dirs.push(PathBuf::from(&cfg.songs_archive_dir));
    }
    scan_library_files_in(&dirs)
}

/// Files present now that were not in `before` (the shell scripts used a
/// `mktemp` marker + `find -newer`, which double-counted apple/ files).
fn new_files(before: &HashSet<PathBuf>, dir: &Path) -> Vec<PathBuf> {
    collect_audio(dir)
        .into_iter()
        .filter(|p| !before.contains(p))
        .collect()
}

fn is_apple_url(u: &str) -> bool {
    let l = u.to_lowercase();
    l.contains("apple.com")
}

fn valid_url(u: &str) -> bool {
    !u.starts_with('-') && u.contains("://") && u.bytes().all(|b| b >= 0x20 && b != 0x7f)
}

pub(crate) fn which(prog: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|d| {
            let p = d.join(prog);
            p.is_file()
                && std::fs::metadata(&p).is_ok_and(|m| {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        m.permissions().mode() & 0o111 != 0
                    }
                    #[cfg(not(unix))]
                    {
                        true
                    }
                })
        })
    })
}

/// gamdl song codecs (`gamdl rip --song-codec` in gamdl 4.x). ALAC tiers are
/// lossless Apple streams; requesting them needs wrapper-v2 (see below).
pub(crate) const APPLE_CODECS: &[&str] = &[
    "aac",
    "aac-he",
    "aac-binaural",
    "aac-downmix",
    "aac-he-binaural",
    "aac-he-downmix",
    "aac-web",
    "aac-he-web",
    "atmos",
    "ac3",
    "alac",
    "alac-lossless",
    "alac-hires",
];

fn is_alac(codec: &str) -> bool {
    codec.starts_with("alac")
}

/// Extra gamdl args for ALAC labels: force wrapper (Temari) auth. Verified
/// 2026-12-14: with `auth.mode: media-user-token` in gamdl's config an ALAC
/// attempt dies with `DrmLicenseError: Unable to obtain or process DRM
/// license` and never contacts the wrapper; `--auth-mode wrapper` is what
/// makes lossless licences work. AAC labels keep gamdl's configured
/// default auth (token/cookies), which works without a running wrapper.
fn gamdl_auth_args(label: &str) -> Vec<String> {
    if is_alac(label) {
        vec!["--auth-mode".into(), "wrapper".into()]
    } else {
        Vec::new()
    }
}

/// True when any of `keys` appears in gamdl's YAML config with a non-empty,
/// non-null value. Same keys the shell script grepped for, without a YAML dep.
fn config_key_nonempty(config_text: &str, keys: &[&str]) -> bool {
    config_text.lines().any(|line| {
        let Some((k, v)) = line.split_once(':') else {
            return false;
        };
        let key = k.trim().trim_matches(['"', '\'']).to_lowercase();
        let val = v.trim().trim_matches(['"', '\'']);
        keys.contains(&key.as_str()) && !val.is_empty() && val != "null"
    })
}

pub(crate) fn token_present(config_text: &str) -> bool {
    config_key_nonempty(
        config_text,
        &["media_user_token", "media-user-token", "cookies_path"],
    )
}

/// Wrapper-v2 mode is what makes ALAC possible: gamdl gets FairPlay/Temari
/// decryption contexts from a local wrapper-v2 server (Docker, default
/// http://127.0.0.1:8080). With token/Widevine alone Apple refuses lossless.
pub(crate) fn wrapper_configured(config_text: &str) -> bool {
    config_key_nonempty(config_text, &["wrapper_url", "wrapper-url"])
}

/// First non-empty YAML value for any of `keys` (value of `key: value`).
pub(crate) fn config_value(config_text: &str, keys: &[&str]) -> Option<String> {
    config_text.lines().find_map(|line| {
        let (k, v) = line.split_once(':')?;
        let key = k.trim().trim_matches(['"', '\'']).to_lowercase();
        let val = v.trim().trim_matches(['"', '\'']);
        (keys.contains(&key.as_str()) && !val.is_empty() && val != "null")
            .then(|| val.to_string())
    })
}

/// Parse a wrapper URL into (host, port), defaulting the port from the scheme
/// (https 443, otherwise 80). Returns None when no usable host is present.
pub(crate) fn parse_wrapper_url(value: &str) -> Option<(String, u16)> {
    let v = value.trim().trim_matches(['"', '\'']);
    let (scheme, rest) = match v.split_once("://") {
        Some((s, r)) => (s.to_lowercase(), r),
        None => (String::new(), v),
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    if authority.is_empty() {
        return None;
    }
    let default_port: u16 = if scheme == "https" { 443 } else { 80 };
    // IPv6 literal: [::1] or [::1]:8080
    if let Some(rest) = authority.strip_prefix('[') {
        let (host, tail) = rest.split_once(']')?;
        let port = tail
            .strip_prefix(':')
            .and_then(|p| p.parse().ok())
            .unwrap_or(default_port);
        return (!host.is_empty() && port > 0).then(|| (host.to_string(), port));
    }
    match authority.rsplit_once(':') {
        Some((host, p)) if !host.is_empty() => {
            let port: u16 = p.parse().ok()?;
            (port > 0).then(|| (host.to_string(), port))
        }
        _ => Some((authority.to_string(), default_port)),
    }
}

/// True when the file exists and is not group/world-readable (0600-style).
/// None when missing or on non-Unix (caller skips the check).
#[cfg(unix)]
fn file_is_private(path: &Path) -> Option<bool> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path).ok()?.permissions().mode();
    Some(mode & 0o077 == 0)
}

#[cfg(not(unix))]
fn file_is_private(_path: &Path) -> Option<bool> {
    None
}

/// (host, port) of the configured wrapper-v2 endpoint, if parseable.
pub(crate) fn wrapper_host_port(config_text: &str) -> Option<(String, u16)> {
    config_value(config_text, &["wrapper_url", "wrapper-url"])
        .and_then(|v| parse_wrapper_url(&v))
}

pub(crate) fn gamdl_config() -> String {
    std::fs::read_to_string(home_dir().join(".gamdl/config.yml")).unwrap_or_default()
}

pub(crate) fn gamdl_ready() -> Result<(), String> {
    if !which("gamdl") {
        return Err("gamdl not installed".into());
    }
    let text = gamdl_config();
    if !token_present(&text) && !wrapper_configured(&text) {
        return Err("gamdl not authenticated — run 'gamdl auth' in a terminal first".into());
    }
    Ok(())
}

pub(crate) fn read_line(prompt: &str) -> Option<String> {
    print!("{prompt}");
    let _ = std::io::stdout().flush();
    let mut s = String::new();
    match std::io::stdin().lock().read_line(&mut s) {
        Ok(0) | Err(_) => None, // EOF: treat as "done" so piped input just works
        Ok(_) => Some(s.trim().to_string()),
    }
}

fn ask_yes(prompt: &str) -> bool {
    matches!(
        read_line(&format!("{prompt} [y/N] ")).as_deref(),
        Some("y" | "Y" | "yes" | "YES")
    )
}

fn choose_format() -> Option<&'static str> {
    println!("Audio format:");
    for (i, (_, label)) in FORMATS.iter().enumerate() {
        println!("  {}. {label}", i + 1);
    }
    loop {
        match read_line("Choose 1-4 (Enter = opus): ").as_deref() {
            None => return None, // EOF = cancel this batch
            Some("") => return Some("opus"),
            Some("1") => return Some("flac"),
            Some("2") => return Some("opus"),
            Some("3") => return Some("mp3"),
            Some("4") => return Some("m4a"),
            Some(other) => println!("  '{other}' is not 1-4, try again."),
        }
    }
}

fn choose_apple_codec() -> &'static str {
    println!("Apple Music codec:");
    println!("  1. aac (256 kbps, default)");
    println!("  2. alac (best lossless tier available)");
    println!("  3. alac-lossless (<=48 kHz)");
    println!("  4. alac-hires (>48 kHz, up to 24-bit/192 kHz)");
    loop {
        match read_line("Choose 1-4 (Enter = aac): ").as_deref() {
            None | Some("") | Some("1") => return "aac",
            Some("2") => return "alac",
            Some("3") => return "alac-lossless",
            Some("4") => return "alac-hires",
            Some(other) => println!("  '{other}' is not 1-4, try again."),
        }
    }
}

/// yt-dlp args to route downloads through aria2c (`-x`/`-s` parallel
/// connections per file, resume on). Empty unless explicitly enabled via
/// `--aria2c` *and* the binary is on PATH — the caller warns on the
/// enabled-but-missing case and falls back to yt-dlp's built-in downloader.
fn aria2c_yt_args(enabled: bool, connections: i64, available: bool) -> Vec<String> {
    if !enabled || !available {
        return Vec::new();
    }
    let n = connections.clamp(1, 32).to_string();
    vec![
        "--external-downloader".into(),
        "aria2c".into(),
        "--downloader-args".into(),
        format!("aria2c:-c -x{n} -s{n} --min-split-size=1M --max-connection-per-server={n}"),
    ]
}

/// yt-dlp output template: organize by uploader (artist/channel name on
/// YouTube Music), mirroring gamdl's Artist/Album folder layout on the
/// Apple side. Filename keeps `Title [id]`; the snapshot-diff session
/// accounting works on full paths, so nesting changes nothing there.
fn ytdlp_output_template(dir: &Path) -> PathBuf {
    dir.join("%(uploader)s/%(title)s [%(id)s].%(ext)s")
}

/// `--embed-thumbnail` only where yt-dlp/ffmpeg embed a picture reliably
/// (mp3/m4a/flac), so music players show cover art. Opus is skipped: no
/// dependable attached-picture support on the `-x` path, and a failed
/// embed postprocess would fail otherwise-good downloads.
fn ytdlp_embed_args(fmt: &str) -> Vec<String> {
    match fmt {
        "mp3" | "m4a" | "flac" => vec!["--embed-thumbnail".into()],
        _ => Vec::new(),
    }
}

/// `--dj-set`: write the batch's new files as a separate `.m3u` playlist
/// under `DJ Sets/` (named after the album folder gamdl created). The mix
/// itself stays one continuous download — this only adds the playlist
/// entry for players that work playlist-first. ClassiPod (iPod-Classic
/// UI) plays the local files directly after a folder scan, and can also
/// stream them via a Subsonic server (e.g. Navidrome on the NAS), which
/// auto-imports `.m3u` playlists placed in its playlists folder.
fn write_dj_playlist(dir: &Path, files: &[PathBuf]) -> Option<PathBuf> {
    if files.is_empty() {
        return None;
    }
    let mut sorted: Vec<PathBuf> = files.to_vec();
    sorted.sort();
    let first = &sorted[0];
    let raw_name = first
        .parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty() && n != "apple")
        .unwrap_or_else(|| {
            first
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "DJ Set".to_string())
        });
    let playlist_name: String = raw_name
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '-'
            } else {
                c
            }
        })
        .collect::<String>()
        .trim()
        .to_string();
    let playlists_dir = dir.join("DJ Sets");
    std::fs::create_dir_all(&playlists_dir).ok()?;
    let playlist = playlists_dir.join(format!("{playlist_name}.m3u"));
    let mut content = String::from("#EXTM3U\n");
    for f in &sorted {
        let title = f
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let rel = match f.strip_prefix(dir) {
            Ok(rel) => format!("../{}", rel.display()),
            Err(_) => f.display().to_string(),
        };
        content.push_str(&format!("#EXTINF:-1,{title}\n{rel}\n"));
    }
    std::fs::write(&playlist, content).ok()?;
    Some(playlist)
}

/// ffmpeg args for the `--dj-set` tagging pass: stream-copy remux that
/// only rewrites metadata (audio untouched). Fields chosen for
/// ClassiPod Cover Flow, which groups albums by (Album, Album Artist),
/// sorts tracks by track number, and uses the first embedded picture —
/// gamdl's tags are mostly there, this fills the DJ-set specifics:
/// one continuous mix = track 1/1, genre `DJ Mix`.
fn dj_tag_args(file: &Path, artist: &str, album: &str, title: &str, tmp: &Path) -> Vec<String> {
    let mut a: Vec<String> = vec![
        "-v".into(), "error".into(), "-y".into(),
        "-i".into(), file.display().to_string(),
        "-map".into(), "0".into(), "-c".into(), "copy".into(),
    ];
    for (k, v) in [
        ("title", title),
        ("artist", artist),
        ("album_artist", artist),
        ("album", album),
        ("genre", "DJ Mix"),
        ("track", "1/1"),
        ("disc", "1/1"),
    ] {
        a.push("-metadata".into());
        a.push(format!("{k}={v}"));
    }
    a.push(tmp.display().to_string());
    a
}

/// Derive (artist, album) from gamdl's layout `<dir>/apple/<Artist>/<Album>/<file>`.
fn dj_album_parts(dir: &Path, file: &Path) -> (String, String) {
    if let Ok(rel) = file.strip_prefix(dir) {
        let comps: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        // apple/<Artist>/<Album>/<file...>
        if comps.len() >= 4 {
            return (comps[1].clone(), comps[2].clone());
        }
    }
    let parent = file
        .parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    (String::new(), parent)
}

/// `--dj-set` tagging pass. Best-effort: missing ffmpeg or a failed remux
/// warns and leaves the file untouched (gamdl's own tags usually remain).
/// Files are never moved or renamed — no organization step for DJ sets.
fn tag_dj_set_files(dir: &Path, files: &[PathBuf]) -> usize {
    if !which("ffmpeg") {
        eprintln!("warning: --dj-set tagging skipped (ffmpeg not found)");
        return 0;
    }
    let mut tagged = 0;
    for f in files {
        if !is_audio(f) {
            continue;
        }
        let (artist, album) = dj_album_parts(dir, f);
        let title = if album.is_empty() {
            f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
        } else {
            album.clone()
        };
        let ext = f.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_else(|| "m4a".into());
        let stem = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let tmp = f.with_file_name(format!(".{stem}.djtag.{ext}"));
        let st = Command::new("ffmpeg").args(dj_tag_args(f, &artist, &album, &title, &tmp)).status();
        match st {
            Ok(s) if s.success() => {
                if std::fs::rename(&tmp, f).is_ok() {
                    tagged += 1;
                } else {
                    let _ = std::fs::remove_file(&tmp);
                }
            }
            _ => {
                let _ = std::fs::remove_file(&tmp);
                eprintln!("warning: DJ-set tagging failed for {}", f.display());
            }
        }
    }
    tagged
}

/// Output path for a FLAC transcode of `path` (same stem, .flac extension).
fn flac_output_path(path: &Path) -> PathBuf {
    path.with_extension("flac")
}

/// True for files gamdl produced under `<dir>/apple/` with an .m4a
/// extension — the only files `--to-flac` applies to (converting a
/// YouTube-path AAC-in-m4a would be a pointless lossy upconvert).
fn is_apple_m4a(dir: &Path, path: &Path) -> bool {
    path.extension()
        .map(|e| e.eq_ignore_ascii_case("m4a"))
        .unwrap_or(false)
        && path.strip_prefix(dir.join("apple")).is_ok()
}

/// `--to-flac` pass: transcode Apple .m4a downloads to FLAC (lossless;
/// tags + cover preserved) because some players — notably ClassiPod's
/// just_audio/ExoPlayer stack without the FFmpeg extension — cannot
/// decode ALAC and render silence while appearing to play. Best-effort
/// like `--dj-set`: missing ffmpeg or a failed conversion warns and
/// keeps the original .m4a. The .lrc lyric companion (same stem) is
/// left in place and still matches the .flac file by name.
fn maybe_transcode_to_flac(dir: &Path, files: &[PathBuf], enabled: bool) -> Vec<PathBuf> {
    if !enabled {
        return files.to_vec();
    }
    if !which("ffmpeg") {
        eprintln!("warning: --to-flac skipped (ffmpeg not found)");
        return files.to_vec();
    }
    let mut out = Vec::with_capacity(files.len());
    for f in files {
        if !is_apple_m4a(dir, f) {
            out.push(f.clone());
            continue;
        }
        let dest = flac_output_path(f);
        let st = Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-i"])
            .arg(f)
            .args(["-map", "0", "-c:a", "flac", "-c:v", "copy"])
            .arg(&dest)
            .status();
        match st {
            Ok(s) if s.success() && dest.is_file() => {
                let _ = std::fs::remove_file(f);
                println!("transcoded to FLAC: {}", dest.display());
                out.push(dest);
            }
            _ => {
                let _ = std::fs::remove_file(&dest);
                eprintln!("warning: FLAC transcode failed for {}, keeping original", f.display());
                out.push(f.clone());
            }
        }
    }
    out
}

/// One download batch. Returns (ok, files that appeared). Apple URLs go to
/// gamdl, everything else to yt-dlp — the shell script sent a mixed batch
/// entirely to whichever branch matched first.
fn download_batch(
    urls: &[String],
    dir: &Path,
    format: Option<&str>,
    apple_codec: Option<&str>,
    apple_priority: Option<&str>,
    segments: Option<u64>,
    aria2c: bool,
    dj_set: bool,
) -> (bool, Vec<PathBuf>) {
    let (bad, good): (Vec<_>, Vec<_>) = urls.iter().partition(|u| !valid_url(u));
    for u in &bad {
        eprintln!("skipping invalid URL: {u}");
    }
    let (apple, other): (Vec<&String>, Vec<&String>) =
        good.iter().copied().partition(|u| is_apple_url(u));
    let before: HashSet<PathBuf> = collect_audio(dir).into_iter().collect();
    let mut ok = bad.is_empty();

    if !apple.is_empty() {
        match gamdl_ready() {
            Err(e) => {
                eprintln!("{e}");
                ok = false;
            }
            Ok(()) => {
                let out = dir.join("apple");
                let _ = std::fs::create_dir_all(&out);
                // Exact codec, or ordered fallback priority, or gamdl default (aac).
                // gamdl 4 has a native segment streamer, so no aria2c/yt-dlp is
                // involved on this path; --segment-concurrency is its equivalent.
                let mut cmd = Command::new("gamdl");
                cmd.args(["rip", "--output-dir"]).arg(&out);
                let label: String = match (apple_codec, apple_priority) {
                    (_, Some(p)) => {
                        cmd.args(["--song-codec-priority", p]);
                        p.to_string()
                    }
                    (Some(c), None) => {
                        cmd.args(["--song-codec", c]);
                        c.to_string()
                    }
                    (None, None) => {
                        if dj_set {
                            // DJ sets: never prompt for a codec — lossless
                            // first with AAC fallback, one continuous file.
                            cmd.args(["--song-codec-priority", "alac,aac"]);
                            "alac,aac".to_string()
                        } else if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
                            let c = choose_apple_codec();
                            cmd.args(["--song-codec", c]);
                            c.to_string()
                        } else {
                            cmd.args(["--song-codec", "aac"]);
                            "aac".to_string()
                        }
                    }
                };
                if let Some(n) = segments {
                    cmd.args(["--segment-concurrency", &n.to_string()]);
                }
                cmd.args(gamdl_auth_args(&label));
                let wants_alac = is_alac(&label);
                if wants_alac && wrapper_configured(&gamdl_config()) {
                    let wst = crate::wrapper::probe();
                    if let Some(hint) = wst.session_fix_hint() {
                        eprintln!("warning: ALAC requested but {hint}.");
                    } else if !wst.endpoint_up {
                        eprintln!(
                            "warning: ALAC requested but wrapper-v2 is not answering at {} — \
                             run `bulker wrapper start` (status: `bulker wrapper status`, \
                             logs: `bulker wrapper logs`); AAC works without it.",
                            wst.endpoint_url
                        );
                    }
                }
                if wants_alac && !wrapper_configured(&gamdl_config()) {
                    eprintln!(
                        "warning: ALAC requested but no wrapper_url in ~/.gamdl/config.yml — \
                         Apple usually refuses lossless licenses without wrapper-v2 \
                         (Docker + Apple Music 3.6.0-beta build 1109 package). Forcing \
                         --auth-mode wrapper anyway; use --apple-priority alac,aac to \
                         fall back to AAC per track."
                    );
                }
                println!("[Apple Music -> gamdl {label}]");
                let st = cmd.args(apple.iter().copied()).status();
                ok &= matches!(st, Ok(s) if s.success());
                if !ok {
                    eprintln!("gamdl failed: {st:?}");
                }
            }
        }
    }
    if !other.is_empty() {
        let fmt = match format {
            Some(f) => Some(f),
            None => choose_format(),
        };
        match fmt {
            None => {
                println!("Cancelled at format chooser.");
                ok = false;
            }
            Some(fmt) => {
                if !which("yt-dlp") {
                    eprintln!("yt-dlp not found");
                    return (false, new_files(&before, dir));
                }
                let use_aria2c = aria2c && which("aria2c");
                if aria2c && !use_aria2c {
                    eprintln!(
                        "warning: --aria2c requested but aria2c not found on PATH; \
                         falling back to yt-dlp's built-in downloader \
                         (install it with: sudo pacman -S aria2)"
                    );
                }
                let conns = crate::config::try_config()
                    .map(|c| c.aria2c_connections)
                    .unwrap_or(16);
                let quality = crate::ytdlp::youtube_quality_mode();
                println!(
                    "[general URL -> yt-dlp {fmt} · {quality}{}]",
                    if use_aria2c { " + aria2c" } else { "" }
                );
                let rate_kibs = crate::config::env_setting("RATE_LIMIT_KIBS")
                    .and_then(|v| v.parse::<i64>().ok())
                    .or_else(|| crate::config::try_config().map(|c| c.default_rate_limit_kibs))
                    .unwrap_or(0);
                let rate_args: Vec<String> = if rate_kibs > 0 {
                    vec!["--rate-limit".to_string(), format!("{rate_kibs}K")]
                } else {
                    Vec::new()
                };
                let tmpl = ytdlp_output_template(dir);
                let st = Command::new("yt-dlp")
                    .args([
                        "-x",
                        "--audio-format",
                        fmt,
                        "--audio-quality",
                        "0",
                        "--restrict-filenames",
                        "-o",
                    ])
                    .args(crate::ytdlp::format_selector_args())
                    .args(&rate_args)
                    .arg(&tmpl)
                    .args(crate::ytdlp::auth_args())
                    .args(aria2c_yt_args(aria2c, conns, use_aria2c))
                    .args(ytdlp_embed_args(fmt))
                    .arg("--")
                    .args(other.iter().copied())
                    .status();
                ok &= matches!(st, Ok(s) if s.success());
                if !ok {
                    eprintln!("yt-dlp failed: {st:?}");
                }
            }
        }
    }
    (ok, new_files(&before, dir))
}

// --- adb push (push-music.sh) ------------------------------------------------

fn adb_devices() -> Result<Vec<(String, String)>, String> {
    let out = Command::new("adb")
        .arg("devices")
        .output()
        .map_err(|e| format!("adb not runnable: {e}"))?;
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .skip(1)
        .filter_map(|l| {
            let mut p = l.split_whitespace();
            match (p.next(), p.next()) {
                (Some(s), Some(st)) => Some((s.to_string(), st.to_string())),
                _ => None,
            }
        })
        .collect())
}

fn resolve_device(preferred: Option<&str>, devices: &[(String, String)]) -> Result<String, String> {
    let connected: Vec<&str> = devices
        .iter()
        .filter(|(_, s)| s == "device")
        .map(|(s, _)| s.as_str())
        .collect();
    match preferred {
        Some(p) if connected.contains(&p) => Ok(p.to_string()),
        Some(p) => Err(format!(
            "device {p} not connected (state must be 'device'). Connected: {}",
            connected.join(", ")
        )),
        None if connected.contains(&DEFAULT_SERIAL) => Ok(DEFAULT_SERIAL.into()),
        None => match connected.as_slice() {
            [only] => Ok(only.to_string()),
            [] => Err("no adb device connected — plug in the phone and unlock it".into()),
            many => Err(format!(
                "multiple devices connected ({}); pass --device <serial>",
                many.join(", ")
            )),
        },
    }
}

/// Quote one argument for the *phone's* shell (adb shell joins args itself).
fn shell_quote(s: &str) -> String {
    if !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_%+=:,./-@".contains(&b))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

fn adb(serial: &str, args: &[&str]) -> std::process::ExitStatus {
    Command::new("adb")
        .args(["-s", serial])
        .args(args)
        .status()
        .unwrap_or_else(|_| std::process::exit(2))
}

fn adb_supports_sync() -> bool {
    // Modern adb: `push [--sync] ...` — the flag belongs AFTER the push
    // subcommand. (Putting it in the global position fails with
    // "unknown command --sync" on platform-tools 37; the old generic
    // "--sync" help match also fires for the partition `sync` command,
    // so match the push-specific help text.)
    Command::new("adb")
        .arg("help")
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("push [--sync]"))
}

/// Candidate phone destinations: internal Music first, then a Music folder on
/// each SD-card volume under /storage, discovered over adb.
fn phone_destinations(serial: &str) -> Vec<String> {
    let mut dests = vec![phone_music_dir().trim_end_matches('/').to_string()];
    let vols = Command::new("adb")
        .args(["-s", serial, "shell", "ls", "/storage"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    for v in vols.split_whitespace() {
        if v == "emulated"
            || v == "self"
            || !v
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
        {
            continue;
        }
        let music = format!("/storage/{v}/Music");
        let probe = format!("test -d {} && echo ok", shell_quote(&music));
        let exists = Command::new("adb")
            .args(["-s", serial, "shell", &probe])
            .output()
            .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("ok"));
        if exists && !dests.contains(&music) {
            dests.push(music);
        }
    }
    dests
}

/// Destination picker: --dest preset wins, non-terminal stdin gets the
/// internal Music default, a terminal gets a numbered list (internal, SD
/// cards, custom path).
fn choose_dest(serial: &str, preset: Option<String>) -> String {
    if let Some(d) = preset {
        return d.trim_end_matches('/').to_string();
    }
    let dests = phone_destinations(serial);
    if !std::io::IsTerminal::is_terminal(&std::io::stdin()) || dests.len() == 1 {
        return dests[0].clone();
    }
    println!("Push destination:");
    for (i, d) in dests.iter().enumerate() {
        println!(
            "  {}. {d}{}",
            i + 1,
            if i == 0 {
                " (internal storage)"
            } else {
                " (SD card)"
            }
        );
    }
    println!("  {}. custom path...", dests.len() + 1);
    loop {
        match read_line(&format!(
            "Choose 1-{} (Enter = internal Music): ",
            dests.len() + 1
        ))
        .as_deref()
        {
            None | Some("") | Some("1") => return dests[0].clone(),
            Some(s) => {
                if let Ok(n) = s.parse::<usize>() {
                    if (2..=dests.len()).contains(&n) {
                        return dests[n - 1].clone();
                    }
                    if n == dests.len() + 1 {
                        if let Some(p) =
                            read_line("Folder on phone (e.g. /storage/XXXX-XXXX/Music): ")
                        {
                            if p.starts_with('/') {
                                return p.trim_end_matches('/').to_string();
                            }
                        }
                        println!("  needs an absolute path, try again.");
                        continue;
                    }
                }
                println!("  '{s}' is not a valid choice, try again.");
            }
        }
    }
}

/// Push `files`, each placed under `dest` at its path relative to `base`
/// (so `apple/X.m4a` stays in `Music/apple/`). All parent dirs are created in
/// ONE adb shell call, and `--sync` (when the installed adb supports it)
/// skips files already on the phone with matching timestamps — re-pushes of
/// a folder are then nearly free. Returns (pushed, failed).
fn push_files(files: &[PathBuf], base: &Path, serial: &str, dest: &str) -> (usize, usize) {
    let music = dest.trim_end_matches('/').to_string();
    let rels: Vec<String> = files
        .iter()
        .map(|f| {
            f.strip_prefix(base)
                .unwrap_or(f)
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();
    let mut parents: Vec<String> = rels
        .iter()
        .map(|r| match r.rsplit_once('/') {
            Some((p, _)) => format!("{music}/{p}"),
            None => music.clone(),
        })
        .collect();
    parents.sort();
    parents.dedup();
    let mkdir = format!(
        "mkdir -p {}",
        parents
            .iter()
            .map(|p| shell_quote(p))
            .collect::<Vec<_>>()
            .join(" ")
    );
    let _ = adb(serial, &["shell", &mkdir]);
    let sync = adb_supports_sync();
    let (mut pushed, mut failed) = (0, 0);
    for (f, rel) in files.iter().zip(&rels) {
        let remote = format!("{music}/{rel}");
        let mut cmd = Command::new("adb");
        cmd.args(["-s", serial, "push"]);
        if sync {
            cmd.arg("--sync");
        }
        let out = cmd.arg(f).arg(&remote).output();
        match out {
            Ok(o) if o.status.success() => {
                println!("pushed: {rel}");
                pushed += 1;
            }
            Ok(o) => {
                eprintln!(
                    "FAILED {rel}: {}",
                    String::from_utf8_lossy(&o.stderr).trim()
                );
                failed += 1;
            }
            Err(e) => {
                eprintln!("FAILED {rel}: {e}");
                failed += 1;
            }
        }
    }
    if failed == 0 {
        // Best-effort: deprecated on Modern Android but harmless, same as the scripts.
        let _ = adb(
            serial,
            &[
                "shell",
                "am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d",
                &format!("file://{music}"),
            ],
        );
    }
    (pushed, failed)
}

fn open_device(preferred: Option<String>) -> Result<String, String> {
    let pref = preferred_device(preferred);
    resolve_device(pref.as_deref(), &adb_devices()?)
}

// --- CLI parsing ---------------------------------------------------------------

/// Persisted provider defaults (`bulker settings` → `.env`, also live env):
/// CLI flags win over these; invalid persisted values are ignored w/ a warning.
fn default_format() -> Option<&'static str> {
    let v = crate::config::env_setting("YOUTUBE_FORMAT")?;
    match FORMATS.iter().find(|(n, _)| *n == v) {
        Some((n, _)) => Some(n),
        None => {
            eprintln!("warning: ignoring invalid YOUTUBE_FORMAT={v} from settings (flac|opus|mp3|m4a)");
            None
        }
    }
}

fn default_apple_codec() -> Option<&'static str> {
    let v = crate::config::env_setting("APPLE_CODEC")?;
    match APPLE_CODECS.iter().find(|n| **n == v) {
        Some(c) => Some(c),
        None => {
            eprintln!("warning: ignoring invalid APPLE_CODEC={v} from settings");
            None
        }
    }
}

fn default_apple_priority() -> Option<String> {
    let v = crate::config::env_setting("APPLE_PRIORITY")?;
    if v.split(',').all(|t| APPLE_CODECS.contains(&t.trim())) {
        Some(v)
    } else {
        eprintln!("warning: ignoring invalid APPLE_PRIORITY={v} from settings");
        None
    }
}

fn default_segments() -> Option<u64> {
    crate::config::env_setting("APPLE_SEGMENTS").and_then(|v| v.parse().ok())
}

fn default_aria2c() -> bool {
    matches!(
        crate::config::env_setting("ARIA2C_ENABLED")
            .unwrap_or_default()
            .to_lowercase()
            .as_str(),
        "1" | "true" | "yes" | "on"
    )
}

struct Opts {
    dir: PathBuf,
    device: Option<String>,
    format: Option<&'static str>,
    apple_codec: Option<&'static str>,
    apple_priority: Option<String>,
    segments: Option<u64>,
    dest: Option<String>,
    push: Option<bool>, // None = ask at the end
    aria2c: bool,
    dj_set: bool,
    to_flac: bool,
    strip_tags: bool,
    from_phone: bool,
    push_back: bool,
    dry_run: bool,
    rest: Vec<String>,
}

fn parse(args: &[String], usage: &str) -> Result<Opts, String> {
    let mut o = Opts {
        dir: download_dir(),
        device: None,
        // Settings-page defaults (`.env`); CLI flags below override them.
        format: default_format(),
        apple_codec: default_apple_codec(),
        apple_priority: default_apple_priority(),
        segments: default_segments(),
        dest: None,
        push: None,
        aria2c: default_aria2c(),
        dj_set: false,
        to_flac: false,
        strip_tags: false,
        from_phone: false,
        push_back: false,
        dry_run: false,
        rest: Vec::new(),
    };
    let mut it = args.iter().peekable();
    while let Some(a) = it.next() {
        let mut take = |flag: &str| {
            it.next()
                .ok_or_else(|| format!("{flag} needs a value\n{usage}"))
        };
        match a.as_str() {
            "--dir" => o.dir = PathBuf::from(take("--dir")?),
            "--device" | "-s" => o.device = Some(take("--device")?.clone()),
            "--format" => {
                let f = take("--format")?;
                o.format = Some(
                    FORMATS
                        .iter()
                        .find(|(n, _)| *n == f)
                        .map(|(n, _)| *n)
                        .ok_or_else(|| format!("unknown --format '{f}' (flac|opus|mp3|m4a)"))?,
                );
            }
            "--apple-codec" => {
                let c = take("--apple-codec")?;
                o.apple_codec = Some(
                    APPLE_CODECS
                        .iter()
                        .find(|n| **n == *c)
                        .copied()
                        .ok_or_else(|| {
                            format!(
                                "unknown --apple-codec '{c}' (one of {})",
                                APPLE_CODECS.join("|")
                            )
                        })?,
                );
            }
            "--apple-priority" => {
                let p = take("--apple-priority")?;
                for tok in p.split(',') {
                    if !APPLE_CODECS.contains(&tok.trim()) {
                        return Err(format!(
                            "unknown codec '{tok}' in --apple-priority (one of {})",
                            APPLE_CODECS.join("|")
                        ));
                    }
                }
                o.apple_priority = Some(p.clone());
            }
            "--segments" => {
                let n = take("--segments")?;
                o.segments = Some(
                    n.parse()
                        .map_err(|_| format!("--segments needs an integer, got '{n}'"))?,
                );
            }
            "--dest" => o.dest = Some(take("--dest")?.clone()),
            "--push" => o.push = Some(true),
            "--no-push" => o.push = Some(false),
            "--aria2c" => o.aria2c = true,
            "--no-aria2c" => o.aria2c = false,
            "--dj-set" => o.dj_set = true,
            "--to-flac" => o.to_flac = true,
            "--strip" => o.strip_tags = true,
            "--from-phone" => o.from_phone = true,
            "--push-back" => o.push_back = true,
            "--dry-run" => o.dry_run = true,
            "--" => o.rest.extend(it.by_ref().cloned()),
            "-h" | "--help" => return Err(usage.to_string()),
            other => o.rest.push(other.to_string()),
        }
    }
    Ok(o)
}

// ============================ tag / detag ============================
//
// `bulker tag` — clean up tags on already-downloaded music so players
// that group by tags (ClassiPod Cover Flow on the phone: albums keyed by
// (Album, Album Artist list), tracks sorted by disc/track, cover = first
// embedded picture) present one clean album instead of fragments.
//
// Rules (safe mode, the default): never overwrite a non-empty tag, only
// fill/trim. Fixes applied per file:
//   title        <- filename stem (leading "01 " stripped) when missing
//   album        <- parent folder name when missing
//   album_artist <- first split artist when missing (THE Cover Flow fix:
//                   without it ClassiPod groups by each track's full
//                   artist list and featured-artist tracks split off)
//   genre        <- "DJ Mix" for DJ-mix albums when missing
//   track/disc   <- assigned sequentially within the album group by
//                   filename order where missing (total = group size)
//   cover        <- embedded from cover.jpg/folder.jpg/front.jpg in the
//                   folder when the file has no attached picture
// `--strip` is the detagger: removes ALL format tags (stream copy).
// `--from-phone` pulls the OnePlus Music folder over adb first;
// `--push-back` pushes the cleaned files back. `--dry-run` prints the
// plan + album ranking scores and writes nothing.

#[derive(Clone, Debug, Default, PartialEq)]
struct FileTags {
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    album_artist: Option<String>,
    genre: Option<String>,
    track_raw: Option<String>,
    disc_raw: Option<String>,
    date: Option<String>,
    has_cover: bool,
}

fn norm_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn norm_opt(v: &Option<String>) -> Option<String> {
    v.as_ref().map(|s| norm_ws(s)).filter(|s| !s.is_empty())
}

/// Mirror of ClassiPod's `splitArtistNames`: split on `&`, `;`, `,`, `//`
/// and the words feat./ft./featuring/x, trim, dedupe preserving order.
fn split_artist_names(s: &str) -> Vec<String> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r"\s*(?:[&;,]|//|\s+(?:ft\.|featuring|feat\.?|x)\s+)\s*")
            .expect("artist split regex")
    });
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for part in re.split(s) {
        let t = norm_ws(part);
        if !t.is_empty() && seen.insert(t.clone()) {
            out.push(t);
        }
    }
    out
}

/// ClassiPod album identity (local files): lowercase album + the full
/// album-artist name list (ALBUMARTIST tag, else the track artists),
/// each split the ClassiPod way. Missing album_artist with varying
/// featured artists therefore splits one album into several — the main
/// thing `tag` fixes.
fn album_identity(tags: &FileTags) -> String {
    let album = norm_opt(&tags.album)
        .unwrap_or_else(|| "Unknown Album".to_string())
        .trim()
        .to_lowercase();
    let names: Vec<String> = if let Some(aa) = norm_opt(&tags.album_artist) {
        split_artist_names(&aa)
    } else if let Some(a) = norm_opt(&tags.artist) {
        split_artist_names(&a)
    } else {
        vec!["Unknown Album Artist".to_string()]
    };
    let primary = names
        .iter()
        .map(|n| n.trim().to_lowercase())
        .collect::<Vec<_>>()
        .join("\u{1}");
    format!("{album}\u{0}{primary}")
}

fn parse_pair(raw: &str) -> Option<(u32, Option<u32>)> {
    let first = raw.trim().split('/').next()?;
    let n: u32 = first.trim().parse().ok()?;
    let total = raw.trim().split('/').nth(1).and_then(|t| t.trim().parse().ok());
    Some((n, total))
}

fn read_tags(path: &Path) -> Option<FileTags> {
    let out = Command::new("ffprobe")
        .args(["-v", "quiet", "-print_format", "json", "-show_format", "-show_streams"])
        .arg(path)
        .output()
        .ok()?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let mut raw: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    if let Some(tags) = v.get("format").and_then(|f| f.get("tags")).and_then(|t| t.as_object()) {
        for (k, val) in tags {
            if let Some(s) = val.as_str() {
                raw.insert(k.to_lowercase(), s.to_string());
            }
        }
    }
    let has_cover = v
        .get("streams")
        .and_then(|s| s.as_array())
        .is_some_and(|streams| {
            streams.iter().any(|s| {
                s.get("disposition")
                    .and_then(|d| d.get("attached_pic"))
                    .and_then(|x| x.as_i64())
                    == Some(1)
            })
        });
    let get = |k: &str| raw.get(k).cloned();
    Some(FileTags {
        title: get("title"),
        artist: get("artist"),
        album: get("album"),
        album_artist: get("album_artist").or_else(|| get("album artist")),
        genre: get("genre"),
        track_raw: get("track"),
        disc_raw: get("disc"),
        date: get("date").or_else(|| get("year")),
        has_cover,
    })
}

/// Album quality score 0–100 for Cover Flow health (100 = perfect):
/// explicit album_artist 20, cover art 20, complete unique track numbers
/// 20, consistent primary album artist 15, consistent album name 10,
/// title+artist present 10, genre present 5.
fn album_score(entries: &[&FileTags]) -> u32 {
    if entries.is_empty() {
        return 0;
    }
    let n = entries.len() as f64;
    let ratio = |pred: &dyn Fn(&FileTags) -> bool| -> f64 {
        entries.iter().filter(|t| pred(t)).count() as f64 / n
    };
    let most_common_ratio = |keys: Vec<String>| -> f64 {
        let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for k in &keys {
            *counts.entry(k.clone()).or_default() += 1;
        }
        counts.values().copied().max().unwrap_or(0) as f64 / n
    };
    let mut score = 0.0;
    score += 20.0 * ratio(&|t| norm_opt(&t.album_artist).is_some());
    score += 20.0 * ratio(&|t| t.has_cover);
    // track numbers: present and unique within the group
    let mut nums: Vec<u32> = entries
        .iter()
        .filter_map(|t| t.track_raw.as_ref().and_then(|r| parse_pair(r).map(|(n, _)| n)))
        .collect();
    nums.sort_unstable();
    let unique_tracks = nums.iter().copied().collect::<std::collections::HashSet<_>>().len() as f64;
    score += 20.0 * (unique_tracks / n).min(1.0);
    score += 15.0 * most_common_ratio(entries.iter().map(|t| album_identity(t)).collect());
    score += 10.0 * most_common_ratio(
        entries
            .iter()
            .map(|t| norm_opt(&t.album).unwrap_or_default().to_lowercase())
            .collect(),
    );
    score += 10.0 * ratio(&|t| norm_opt(&t.title).is_some() && norm_opt(&t.artist).is_some());
    score += 5.0 * ratio(&|t| norm_opt(&t.genre).is_some());
    score.round().clamp(0.0, 100.0) as u32
}

fn set_meta(meta: &mut Vec<(String, String)>, key: &str, value: &str) {
    if let Some(slot) = meta.iter_mut().find(|(k, _)| k == key) {
        slot.1 = value.to_string();
    } else {
        meta.push((key.to_string(), value.to_string()));
    }
}

fn get_meta<'a>(meta: &'a [(String, String)], key: &str) -> Option<&'a str> {
    meta.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

fn cover_candidate(dir: &Path) -> Option<PathBuf> {
    ["cover.jpg", "folder.jpg", "front.jpg", "cover.png", "folder.png"]
        .iter()
        .map(|n| dir.join(n))
        .find(|p| p.exists())
}

fn apply_tag_pass(path: &Path, meta: &[(String, String)], cover: Option<&Path>, strip: bool) -> bool {
    let ext = path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_else(|| "m4a".into());
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = path.with_file_name(format!(".{stem}.bulktag.{ext}"));
    let mut args: Vec<String> = vec!["-v".into(), "error".into(), "-y".into(), "-i".into(), path.display().to_string()];
    if let Some(c) = cover {
        args.push("-i".into());
        args.push(c.display().to_string());
    }
    args.push("-map".into());
    args.push("0".into());
    if cover.is_some() {
        args.push("-map".into());
        args.push("1".into());
        args.push("-disposition:v".into());
        args.push("attached_pic".into());
    }
    args.push("-c".into());
    args.push("copy".into());
    if strip {
        args.push("-map_metadata".into());
        args.push("-1".into());
    } else {
        for (k, v) in meta {
            args.push("-metadata".into());
            args.push(format!("{k}={v}"));
        }
    }
    args.push(tmp.display().to_string());
    let ok = Command::new("ffmpeg").args(&args).status().is_ok_and(|s| s.success());
    if ok && std::fs::rename(&tmp, path).is_ok() {
        true
    } else {
        let _ = std::fs::remove_file(&tmp);
        false
    }
}

fn first_adb_device(preferred: Option<&str>) -> Option<String> {
    if let Some(s) = preferred {
        return Some(s.to_string());
    }
    let out = Command::new("adb").args(["devices"]).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines().skip(1) {
        let mut parts = line.split_whitespace();
        if let (Some(serial), Some(state)) = (parts.next(), parts.next()) {
            if state == "device" {
                return Some(serial.to_string());
            }
        }
    }
    None
}

pub fn run_tag(args: &[String]) -> i32 {
    const USAGE: &str = "usage: bulker tag [--dir DIR] [--device SERIAL] [--dry-run] [--strip] [--from-phone] [--push-back] [DIR]\n  Clean/fill tags for Cover Flow (Album, Album Artist, track/disc, genre, cover) without overwriting non-empty tags. --strip removes ALL tags (detagger). --from-phone pulls /Music from the OnePlus first; --push-back pushes cleaned files back. --dry-run prints album ranking + planned changes only.";
    let o = match parse(args, USAGE) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    if !which("ffprobe") || !which("ffmpeg") {
        eprintln!("tag needs ffprobe + ffmpeg on PATH (install ffmpeg)");
        return 1;
    }
    let mut dir = o.rest.first().map(PathBuf::from).unwrap_or_else(|| o.dir.clone());
    let mut serial: Option<String> = None;
    if o.from_phone {
        let Some(s) = first_adb_device(o.device.as_deref()) else {
            eprintln!("--from-phone: no adb device connected");
            return 1;
        };
        dir = dir.join("phone-import");
        if std::fs::create_dir_all(&dir).is_err() {
            eprintln!("cannot create {}", dir.display());
            return 1;
        }
        println!("Pulling phone Music (device {s}) -> {} ...", dir.display());
        let st = Command::new("adb").args(["-s", &s, "pull", "/storage/emulated/0/Music"]).arg(&dir).status();
        if !matches!(st, Ok(x) if x.success()) {
            eprintln!("adb pull failed: {st:?}");
            return 1;
        }
        serial = Some(s);
    }
    if o.push_back && !o.from_phone {
        eprintln!("warning: --push-back without --from-phone still pushes the cleaned local files to the phone");
    }
    let files = collect_audio(&dir);
    if files.is_empty() {
        println!("No audio files under {}", dir.display());
        return 0;
    }
    // Read current tags for every file.
    let mut entries: Vec<(PathBuf, FileTags)> = Vec::new();
    for f in &files {
        match read_tags(f) {
            Some(t) => entries.push((f.clone(), t)),
            None => eprintln!("warning: could not probe {}", f.display()),
        }
    }
    // Group like ClassiPod: (album, primary album artist list).
    let mut groups: std::collections::BTreeMap<String, Vec<usize>> = std::collections::BTreeMap::new();
    for (i, (_, t)) in entries.iter().enumerate() {
        groups.entry(album_identity(t)).or_default().push(i);
    }
    // Ranking report, worst albums first.
    let mut ranked: Vec<(u32, String, Vec<usize>)> = groups
        .iter()
        .map(|(id, idxs)| (album_score(&idxs.iter().map(|&i| &entries[i].1).collect::<Vec<_>>()), id.clone(), idxs.clone()))
        .collect();
    ranked.sort();
    println!("Album ranking (Cover Flow health, worst first):");
    for (score, id, idxs) in &ranked {
        let (album, primary) = id.split_once('\u{0}').unwrap_or((id, ""));
        let grade = if *score >= 90 { "A" } else if *score >= 75 { "B" } else if *score >= 50 { "C" } else { "D" };
        println!("  {grade} {score:3}  {} — {} ({} file{})", album, primary.replace('\u{1}', " & "), idxs.len(), if idxs.len() == 1 { "" } else { "s" });
    }
    // Planned final metadata per file.
    struct Planned {
        idx: usize,
        meta: Vec<(String, String)>,
        cover: Option<PathBuf>,
        changes: Vec<String>,
    }
    let mut plans: Vec<Planned> = Vec::new();
    for (_, idxs) in &groups {
        // disc subgroups, tracks assigned by filename order within disc
        let mut by_disc: std::collections::BTreeMap<u32, Vec<usize>> = std::collections::BTreeMap::new();
        for &i in idxs {
            let d = entries[i].1.disc_raw.as_ref().and_then(|r| parse_pair(r).map(|(n, _)| n)).unwrap_or(1);
            by_disc.entry(d).or_default().push(i);
        }
        let max_disc = by_disc.keys().copied().max().unwrap_or(1);
        for (disc, didxs) in &by_disc {
            let mut sorted = didxs.clone();
            sorted.sort_by(|&a, &b| entries[a].0.cmp(&entries[b].0));
            let total = sorted.len() as u32;
            let mut used: std::collections::HashSet<u32> = sorted
                .iter()
                .filter_map(|&i| entries[i].1.track_raw.as_ref().and_then(|r| parse_pair(r).map(|(n, _)| n)))
                .collect();
            let mut next = 1u32;
            for &i in &sorted {
                let (path, tags) = &entries[i];
                let mut meta: Vec<(String, String)> = Vec::new();
                let mut set = |meta: &mut Vec<(String, String)>, k: &str, v: &str| set_meta(meta, k, v);
                // title: existing, else filename stem minus leading "01 "
                let title = norm_opt(&tags.title).unwrap_or_else(|| {
                    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    let stem = stem.trim();
                    let stripped = stem.split_once([' ', '-', '_']).map(|(_, rest)| rest.trim()).filter(|r| !r.is_empty());
                    norm_ws(stripped.unwrap_or(stem))
                });
                set(&mut meta, "title", &title);
                // Artist fallback from gamdl layout <dir>/[apple/]<Artist>/<Album>/<file>
                let artist_fallback = path.strip_prefix(&dir).ok().and_then(|rel| {
                    let comps: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
                    if comps.len() >= 3 && comps[comps.len() - 3] != "apple" {
                        Some(norm_ws(&comps[comps.len() - 3]))
                    } else {
                        None
                    }
                }).filter(|s| !s.is_empty());
                let artist_final = norm_opt(&tags.artist).or(artist_fallback);
                if let Some(v) = &artist_final { set(&mut meta, "artist", v); }
                let album = norm_opt(&tags.album).unwrap_or_else(|| {
                    path.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
                });
                if !album.is_empty() { set(&mut meta, "album", &album); }
                let album_artist = norm_opt(&tags.album_artist).or_else(|| {
                    artist_final.as_ref().and_then(|a| split_artist_names(a).into_iter().next())
                });
                if let Some(v) = &album_artist { set(&mut meta, "album_artist", v); }
                let genre = norm_opt(&tags.genre).or_else(|| {
                    let p = path.display().to_string().to_lowercase();
                    if album.to_lowercase().contains("dj mix") || p.contains("/dj sets/") {
                        Some("DJ Mix".to_string())
                    } else { None }
                });
                if let Some(v) = &genre { set(&mut meta, "genre", v); }
                // track / disc (assigned or normalized)
                let existing_track = tags.track_raw.as_ref().and_then(|r| parse_pair(r));
                let n = match existing_track {
                    Some((n, _)) => n,
                    None => {
                        while used.contains(&next) { next += 1; }
                        used.insert(next);
                        next
                    }
                };
                let tot = existing_track.and_then(|(_, t)| t).unwrap_or(total);
                set(&mut meta, "track", &format!("{n}/{tot}"));
                let existing_disc = tags.disc_raw.as_ref().and_then(|r| parse_pair(r));
                let (dn, dtot) = existing_disc.unwrap_or((*disc, None));
                set(&mut meta, "disc", &format!("{dn}/{}", dtot.unwrap_or(max_disc)));
                if let Some(v) = norm_opt(&tags.date) { set(&mut meta, "date", &v); }
                // what actually changes vs current normalized tags?
                let cur = [
                    ("title", norm_opt(&tags.title)),
                    ("artist", norm_opt(&tags.artist)),
                    ("album", norm_opt(&tags.album)),
                    ("album_artist", norm_opt(&tags.album_artist)),
                    ("genre", norm_opt(&tags.genre)),
                ];
                let mut changes: Vec<String> = Vec::new();
                for (k, cur_v) in cur {
                    if get_meta(&meta, k).map(str::to_string) != cur_v {
                        changes.push(k.to_string());
                    }
                }
                let want_track = format!("{n}/{tot}");
                if tags.track_raw.as_deref().map(norm_ws) != Some(want_track.clone()) { changes.push("track".into()); }
                let want_disc = format!("{dn}/{}", dtot.unwrap_or(max_disc));
                if tags.disc_raw.as_deref().map(norm_ws) != Some(want_disc) { changes.push("disc".into()); }
                let cover = if tags.has_cover {
                    None
                } else {
                    path.parent().and_then(cover_candidate)
                };
                if cover.is_some() { changes.push("cover".into()); }
                plans.push(Planned { idx: i, meta, cover, changes });
            }
        }
    }
    plans.sort_by_key(|p| p.idx);
    if o.strip_tags {
        println!("Detagger: {} file(s) will lose ALL format tags.", entries.len());
    } else {
        for p in &plans {
            if !p.changes.is_empty() {
                println!("  {}: {}", entries[p.idx].0.display(), p.changes.join(", "));
            }
        }
    }
    if o.dry_run {
        println!("Dry run — no files changed. Re-run without --dry-run to apply.");
        return 0;
    }
    let mut applied = 0usize;
    let mut failed = 0usize;
    for p in &plans {
        let path = &entries[p.idx].0;
        let ok = if o.strip_tags {
            apply_tag_pass(path, &p.meta, None, true)
        } else if p.changes.is_empty() {
            true
        } else {
            apply_tag_pass(path, &p.meta, p.cover.as_deref(), false)
        };
        if ok { applied += 1; } else { failed += 1; eprintln!("warning: tag pass failed for {}", path.display()); }
    }
    println!("Tagged {applied} file(s), {failed} failed.");
    if o.push_back {
        let serial = match serial.or_else(|| first_adb_device(o.device.as_deref())) {
            Some(s) => s,
            None => {
                eprintln!("--push-back: no adb device connected");
                return 1;
            }
        };
        let dest = choose_dest(&serial, o.dest.clone());
        let all: Vec<PathBuf> = entries.iter().map(|(p, _)| p.clone()).collect();
        let (pushed, failed_push) = push_files(&all, &dir, &serial, &dest);
        println!("Pushed back to phone: {pushed} pushed, {failed_push} failed. Rescan the folder in ClassiPod to refresh Cover Flow.");
        if failed_push > 0 { failed += failed_push; }
    }
    if failed == 0 { 0 } else { 1 }
}

pub fn run_push(args: &[String]) -> i32 {
    const USAGE: &str = "usage: bulker push [--device SERIAL] [--dest DIR] [--dry-run] [DIR]   (DIR defaults to ~/MusicDownloads; dest defaults to phone Music, picker offers SD-card volumes on a terminal)";
    let o = match parse(args, USAGE) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let mut dir = if let Some(d) = o.rest.first() {
        PathBuf::from(d)
    } else {
        o.dir.clone()
    };
    // Local folder picker (terminal only): Enter keeps the default folder.
    if o.rest.is_empty() && std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        if let Some(p) = read_line(&format!("Source folder [{}]: ", dir.display())) {
            if !p.is_empty() {
                dir = PathBuf::from(p);
            }
        }
    }
    if !dir.is_dir() {
        eprintln!("Source folder not found: {}", dir.display());
        return 1;
    }
    let files = collect_audio(&dir);
    if files.is_empty() {
        println!("No audio files in {}.", dir.display());
        return 0;
    }
    let dest_hint = o
        .dest
        .clone()
        .unwrap_or_else(|| phone_music_dir().trim_end_matches('/').to_string());
    println!(
        "{} audio file(s) in {} -> {dest_hint}/",
        files.len(),
        dir.display()
    );
    if o.dry_run {
        for f in &files {
            println!("  {}", f.display());
        }
        return 0;
    }
    let serial = match open_device(o.device) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let dest = choose_dest(&serial, o.dest);
    let (pushed, failed) = push_files(&files, &dir, &serial, &dest);
    println!(
        "Done: {pushed} pushed, {failed} failed. Open ClassiPod/Auxio — new tracks are in Music."
    );
    if failed > 0 {
        1
    } else {
        0
    }
}

pub fn run_music(args: &[String]) -> i32 {
    crate::config::init(); // for yt-dlp auth args (browser cookies / PO provider)
    const USAGE: &str = "usage: bulker music [--dir DIR] [--device SERIAL] [--format flac|opus|mp3|m4a] [--apple-codec aac|alac|alac-lossless|alac-hires|...] [--apple-priority alac,aac] [--segments N] [--aria2c|--no-aria2c] [--dj-set] [--to-flac] [--dest DIR] [--push|--no-push] [URL ...]\n  With no URLs it loops like music-tui.sh: paste URL(s), empty line finishes, then one push prompt. ALAC needs wrapper-v2 running (see ~/.gamdl/config.yml wrapper_url). --aria2c routes yt-dlp downloads through aria2c (parallel connections per file, ARIA2C_CONNECTIONS config, default 16); gamdl/Apple is unaffected. Defaults for --format/--apple-codec/--apple-priority/--segments/--aria2c can be preset in `bulker settings` (tabbed Apple/YouTube/General page, saved to .env); explicit flags win.";
    let mut o = match parse(args, USAGE) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    if let Err(e) = std::fs::create_dir_all(&o.dir) {
        eprintln!("cannot create {}: {e}", o.dir.display());
        return 1;
    }
    let interactive = o.rest.is_empty();
    let mut session: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut all_ok = true;

    loop {
        let batch: Vec<String> = if !o.rest.is_empty() {
            std::mem::take(&mut o.rest)
        } else {
            println!("\nPaste URL(s) — one, or many separated by spaces. Empty = finish.");
            match read_line("URL(s): ") {
                None => break,
                Some(s) if s.is_empty() => break,
                Some(s) => s.split_whitespace().map(str::to_string).collect(),
            }
        };
        let (ok, files) = download_batch(
            &batch,
            &o.dir,
            o.format,
            o.apple_codec,
            o.apple_priority.as_deref(),
            o.segments,
            o.aria2c,
            o.dj_set,
        );
        all_ok &= ok;
        let files = maybe_transcode_to_flac(&o.dir, &files, o.to_flac);
        for f in &files {
            if seen.insert(f.clone()) {
                session.push(f.clone());
            }
        }
        if o.dj_set {
            let tagged = tag_dj_set_files(&o.dir, &files);
            if tagged > 0 {
                println!("DJ set tagging: {tagged} file(s) tagged for Cover Flow (Album/Album Artist/Genre=DJ Mix, track 1/1)");
            }
            match write_dj_playlist(&o.dir, &files) {
                Some(pl) => {
                    println!("DJ set playlist: {}", pl.display());
                    println!(
                        "ClassiPod: point its local library scan at {} (files are under {}), \
                         or copy the .m3u into your Navidrome playlists folder to stream it via Subsonic.",
                        o.dir.display(),
                        o.dir.join("apple").display()
                    );
                }
                None => eprintln!("warning: --dj-set requested but no new files to playlist"),
            }
        }
        println!("Session files so far: {}", session.len());
        if !interactive {
            break;
        }
        if !ask_yes("Download more URLs?") {
            break;
        }
    }

    if session.is_empty() {
        println!("Nothing downloaded this session.");
        return if all_ok { 0 } else { 1 };
    }
    let do_push = match o.push {
        Some(p) => p,
        None => ask_yes(&format!("Push {} new file(s) to the phone?", session.len())),
    };
    if !do_push {
        println!(
            "Skipped push. Files are in {} — push anytime with: bulker push {}",
            o.dir.display(),
            o.dir.display()
        );
        return if all_ok { 0 } else { 1 };
    }
    match open_device(o.device) {
        Err(e) => {
            eprintln!(
                "{e} — {} file(s) remain in {}",
                session.len(),
                o.dir.display()
            );
            1
        }
        Ok(serial) => {
            let dest = choose_dest(&serial, o.dest);
            let (pushed, failed) = push_files(&session, &o.dir, &serial, &dest);
            println!("Done: {pushed} pushed, {failed} failed. Open ClassiPod/Auxio — new tracks are in Music.");
            if failed > 0 || !all_ok {
                1
            } else {
                0
            }
        }
    }
}

/// One entry in the persistent (resumable) queue: a URL plus when it was
/// queued. Serialized as one JSON object per line so the file stays
/// human-inspectable/editable and appends are trivial.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct QueueEntry {
    url: String,
    added_at: String,
}

/// Queue file location: `$BULKER_QUEUE_FILE`, else `queue.jsonl` next to
/// the SQLite DB (same directory users already know to keep private).
fn queue_file_path() -> PathBuf {
    if let Some(p) = std::env::var_os("BULKER_QUEUE_FILE") {
        return PathBuf::from(p);
    }
    crate::config::try_config()
        .map(|c| PathBuf::from(&c.queue_db_path).with_extension("jsonl"))
        .unwrap_or_else(|| PathBuf::from("queue.jsonl"))
}

fn load_queue(path: &Path) -> Vec<QueueEntry> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            if l.is_empty() {
                return None;
            }
            match serde_json::from_str::<QueueEntry>(l) {
                Ok(e) => Some(e),
                Err(_) => {
                    eprintln!("warning: skipping malformed queue line in {}: {l}", path.display());
                    None
                }
            }
        })
        .collect()
}

/// Atomic save (temp file + rename) so a crash mid-write can never leave a
/// half-written queue behind.
fn save_queue(path: &Path, entries: &[QueueEntry]) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let mut text = String::new();
    for e in entries {
        text.push_str(&serde_json::to_string(e).map_err(|e| e.to_string())?);
        text.push('\n');
    }
    let tmp = path.with_extension("jsonl.tmp");
    std::fs::write(&tmp, &text).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("cannot replace {}: {e}", path.display()))
}

/// Queue-file lines: trimmed, blank lines and `#` comments skipped.
fn parse_queue_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// Append new URLs, skipping invalid ones and exact duplicates.
/// Returns (added, skipped).
fn queue_add(entries: &mut Vec<QueueEntry>, urls: &[String]) -> (usize, usize) {
    let (mut added, mut skipped) = (0, 0);
    for u in urls {
        let u = u.trim();
        if u.is_empty()
            || u.starts_with('#')
            || !valid_url(u)
            || entries.iter().any(|e| e.url == u)
        {
            skipped += 1;
            continue;
        }
        entries.push(QueueEntry {
            url: u.to_string(),
            added_at: crate::iso_now(),
        });
        added += 1;
    }
    (added, skipped)
}

/// `bulker queue <add|list|run|remove|clear>`: a persistent, resumable
/// download queue. Items are removed (and the queue re-saved) immediately
/// after each successful download, so interrupting a run — Ctrl+C,
/// crash, closing the terminal — resumes from the next pending item.
pub fn run_queue(args: &[String]) -> i32 {
    crate::config::init();
    const USAGE: &str = "usage: bulker queue <command>\n  queue add <URL...> | queue add --file <links.txt>\n  queue list\n  queue run [--dir DIR] [--format flac|opus|mp3|m4a] [--apple-codec CODE] [--apple-priority LIST] [--segments N] [--aria2c] [--dj-set] [--to-flac] [--dest DIR] [--push|--no-push]\n  queue remove <N>   (1-based, as shown by `queue list`)\n  queue clear";
    let path = queue_file_path();
    let Some(sub) = args.first().map(|s| s.as_str()) else {
        eprintln!("{USAGE}");
        return 2;
    };
    let rest = &args[1..];
    match sub {
        "add" => {
            let mut urls: Vec<String> = Vec::new();
            let mut i = 0;
            while i < rest.len() {
                if rest[i] == "--file" {
                    let Some(f) = rest.get(i + 1) else {
                        eprintln!("--file needs a path\n{USAGE}");
                        return 2;
                    };
                    match std::fs::read_to_string(f) {
                        Ok(text) => urls.extend(parse_queue_lines(&text)),
                        Err(e) => {
                            eprintln!("cannot read {f}: {e}");
                            return 1;
                        }
                    }
                    i += 2;
                } else {
                    urls.push(rest[i].clone());
                    i += 1;
                }
            }
            if urls.is_empty() {
                eprintln!("nothing to add\n{USAGE}");
                return 2;
            }
            let mut entries = load_queue(&path);
            let (added, skipped) = queue_add(&mut entries, &urls);
            if let Err(e) = save_queue(&path, &entries) {
                eprintln!("{e}");
                return 1;
            }
            println!(
                "queued {added} new item(s) ({skipped} skipped: invalid or duplicate) · {} item(s) in {}",
                entries.len(),
                path.display()
            );
            0
        }
        "list" => {
            let entries = load_queue(&path);
            if entries.is_empty() {
                println!("queue is empty ({})", path.display());
            } else {
                for (i, e) in entries.iter().enumerate() {
                    println!("{:>3}. {}  (added {})", i + 1, e.url, e.added_at);
                }
                println!("{} item(s) in {}", entries.len(), path.display());
            }
            0
        }
        "remove" => {
            let Some(n) = rest.first().and_then(|s| s.parse::<usize>().ok()).filter(|n| *n >= 1)
            else {
                eprintln!("`queue remove` needs a 1-based item number\n{USAGE}");
                return 2;
            };
            let mut entries = load_queue(&path);
            if n > entries.len() {
                eprintln!("no item #{n} (queue has {} item(s))", entries.len());
                return 1;
            }
            let gone = entries.remove(n - 1);
            if let Err(e) = save_queue(&path, &entries) {
                eprintln!("{e}");
                return 1;
            }
            println!("removed #{n}: {}", gone.url);
            0
        }
        "clear" => {
            let n = load_queue(&path).len();
            if let Err(e) = save_queue(&path, &[]) {
                eprintln!("{e}");
                return 1;
            }
            println!("cleared {n} item(s) from {}", path.display());
            0
        }
        "run" => {
            let o = match parse(rest, USAGE) {
                Ok(o) => o,
                Err(e) => {
                    eprintln!("{e}");
                    return 2;
                }
            };
            if let Err(e) = std::fs::create_dir_all(&o.dir) {
                eprintln!("cannot create {}: {e}", o.dir.display());
                return 1;
            }
            let entries = load_queue(&path);
            if entries.is_empty() {
                println!("queue is empty ({}) — add URLs with: bulker queue add <URL...>", path.display());
                return 0;
            }
            println!("running {} queued item(s) from {}", entries.len(), path.display());
            let total = entries.len();
            let mut session: Vec<PathBuf> = Vec::new();
            let mut seen: HashSet<PathBuf> = HashSet::new();
            let mut remaining: Vec<QueueEntry> = Vec::new();
            let mut all_ok = true;
            for (idx, entry) in entries.iter().enumerate() {
                println!("\n[queue {}/{}] {}", idx + 1, total, entry.url);
                let (ok, files) = download_batch(
                    std::slice::from_ref(&entry.url),
                    &o.dir,
                    o.format,
                    o.apple_codec,
                    o.apple_priority.as_deref(),
                    o.segments,
                    o.aria2c,
                    o.dj_set,
                );
                all_ok &= ok;
                let files = maybe_transcode_to_flac(&o.dir, &files, o.to_flac);
                for f in &files {
                    if seen.insert(f.clone()) {
                        session.push(f.clone());
                    }
                }
                if o.dj_set {
                    let tagged = tag_dj_set_files(&o.dir, &files);
                    if tagged > 0 {
                        println!("DJ set tagging: {tagged} file(s) tagged for Cover Flow (Album/Album Artist/Genre=DJ Mix, track 1/1)");
                    }
                    if let Some(pl) = write_dj_playlist(&o.dir, &files) {
                        println!("DJ set playlist: {}", pl.display());
                    }
                }
                if !ok {
                    remaining.push(entry.clone());
                }
                // Persist progress now: finished items are gone for good,
                // failed + not-yet-run items stay queued for the next run.
                let mut pending = remaining.clone();
                pending.extend_from_slice(&entries[idx + 1..]);
                if let Err(e) = save_queue(&path, &pending) {
                    eprintln!("warning: could not persist queue progress: {e}");
                }
                println!("Session files so far: {}", session.len());
            }
            if session.is_empty() {
                println!("Nothing downloaded this run ({} item(s) remain queued).", remaining.len());
                return if all_ok { 0 } else { 1 };
            }
            let do_push = match o.push {
                Some(p) => p,
                None => ask_yes(&format!("Push {} new file(s) to the phone?", session.len())),
            };
            if !do_push {
                println!(
                    "Skipped push. Files are in {} — push anytime with: bulker push {}",
                    o.dir.display(),
                    o.dir.display()
                );
                return if all_ok { 0 } else { 1 };
            }
            match open_device(o.device) {
                Err(e) => {
                    eprintln!("{e} — {} file(s) remain in {}", session.len(), o.dir.display());
                    1
                }
                Ok(serial) => {
                    let dest = choose_dest(&serial, o.dest);
                    let (pushed, failed) = push_files(&session, &o.dir, &serial, &dest);
                    println!("Done: {pushed} pushed, {failed} failed. Open ClassiPod/Auxio — new tracks are in Music.");
                    if failed > 0 || !all_ok {
                        1
                    } else {
                        0
                    }
                }
            }
        }
        _ => {
            eprintln!("unknown queue command '{sub}'\n{USAGE}");
            2
        }
    }
}

/// `bulker doctor`: name every part of the stack, whether it is OK, and
/// exactly how to fix it if not. Exit 1 when a required part is missing.
pub fn run_doctor() -> i32 {
    crate::config::init();
    let mut failures = 0;
    let mut check = |ok: bool, required: bool, part: &str, hint: &str| {
        if ok {
            println!("  [PASS] {part}");
        } else if required {
            failures += 1;
            println!("  [FAIL] {part} — fix: {hint}");
        } else {
            println!("  [WARN] {part} — {hint}");
        }
    };
    println!("Bulker doctor:");
    check(
        which("yt-dlp"),
        true,
        "yt-dlp (YouTube downloads)",
        "pacman -S yt-dlp / apt install yt-dlp / brew install yt-dlp, or uv tool install yt-dlp",
    );
    check(
        which("ffmpeg"),
        true,
        "ffmpeg (tagging/thumbnails)",
        "pacman -S ffmpeg / apt install ffmpeg / brew install ffmpeg",
    );
    // Optional on purpose: default paths shell out to yt-dlp directly and to
    // gamdl's native segment streamer. aria2c is only invoked when the user
    // passes `music --aria2c` (yt-dlp external downloader), so its absence
    // must never fail doctor — `--aria2c` itself warns and falls back.
    check(
        which("aria2c"),
        false,
        "aria2c (download accelerator; optional — only with `music --aria2c`)",
        "pacman -S aria2 / apt install aria2 / brew install aria2 — not required unless you pass --aria2c",
    );
    check(
        which("adb"),
        true,
        "adb (phone push)",
        "pacman -S android-tools / apt install android-tools / brew install android-platform-tools",
    );
    check(
        which("bun"),
        false,
        "bun (yt-dlp JS runtime; optional)",
        "pacman -S bun / brew install bun — YouTube may still work without it",
    );

    let gtext = gamdl_config();
    match gamdl_ready() {
        Ok(()) => println!("  [PASS] gamdl auth (Apple Music)"),
        Err(e) => {
            println!("  [WARN] gamdl auth — {e}; fix: install gamdl (uv tool install \"gamdl[widevine]\"), then run: gamdl auth");
        }
    }
    // Secret-file permissions: gamdl config + cookies hold login tokens —
    // shipped installs must not leave them group/world-readable.
    let gcfg = home_dir().join(".gamdl/config.yml");
    if let Some(ok) = file_is_private(&gcfg) {
        check(ok, false, "gamdl config permissions (0600)", &format!("chmod 600 {} — it contains your Apple login token", gcfg.display()));
    }
    if let Some(cfg) = crate::config::try_config() {
        let cookies = PathBuf::from(&cfg.cookies_file);
        if let Some(ok) = file_is_private(&cookies) {
            check(ok, false, "cookies.txt permissions (0600)", &format!("chmod 600 {} — it contains your YouTube session cookies", cookies.display()));
        }
    }

    if wrapper_configured(&gtext) {
        use std::net::ToSocketAddrs;
        match wrapper_host_port(&gtext) {
            Some((host, port)) => {
                if !matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1") {
                    println!("  [WARN] wrapper_url host {host} is not loopback — the wrapper API has NO authentication; anyone who can reach it can use your Apple session. Keep wrapper_url on 127.0.0.1.");
                }
                let up = format!("{host}:{port}").to_socket_addrs().is_ok_and(|addrs| {
                    addrs.into_iter().any(|a| {
                        std::net::TcpStream::connect_timeout(
                            &a,
                            std::time::Duration::from_millis(800),
                        )
                        .is_ok()
                    })
                });
                check(up, false, &format!("wrapper-v2 at {host}:{port} (needed for ALAC lossless)"), &format!("start your wrapper-v2 container (docker compose up -d in wrapper-v2; expected on {host}:{port}) — AAC works without it"));
            }
            None => {
                println!("  [WARN] wrapper-v2 — wrapper_url is set in ~/.gamdl/config.yml but could not be parsed as a URL; ALAC lossless will fail");
            }
        }
    } else {
        println!("  [WARN] wrapper-v2 — not configured in ~/.gamdl/config.yml; ALAC lossless will be refused by Apple (AAC still works)");
    }

    // Container-level wrapper-v2 state (the TCP probe above only says the
    // port answers). `bulker wrapper start|stop|logs|open` controls it.
    {
        let wst = crate::wrapper::probe();
        if let Some(v) = &wst.gamdl_version {
            println!("  [INFO] gamdl version: {v}");
        }
        match &wst.container {
            Some(c) if c.running => check(
                true,
                false,
                &format!("wrapper-v2 container {} ({})", c.name, c.status),
                "",
            ),
            Some(c) => check(
                false,
                false,
                &format!("wrapper-v2 container {} ({})", c.name, c.status),
                "`bulker wrapper start` (or `bulker wrapper logs` to see why it stopped) — AAC works without it",
            ),
            None if wst.docker_daemon_down => check(
                false,
                false,
                "wrapper-v2 container",
                "docker daemon is not responding — start Docker, then `bulker wrapper start`",
            ),
            None => check(
                false,
                false,
                "wrapper-v2 container",
                "no wrapper-v2 container found — `bulker wrapper start` (setup steps in `bulker wrapper status`)",
            ),
        }
        if wst.session_state.as_deref() == Some("logged_out") {
            check(
                false,
                false,
                "wrapper-v2 Apple session (logged_out — ALAC fails with HTTP 502)",
                "run `gamdl auth`, choose wrapper auth, and complete the Apple ID + 2FA login through the wrapper",
            );
        } else if wst.session_state.is_some() {
            check(
                true,
                false,
                &format!(
                    "wrapper-v2 Apple session ({})",
                    wst.session_state.as_deref().unwrap_or("?")
                ),
                "",
            );
        }
    }

    let cfg = crate::config::try_config();
    let yt_ok = cfg.is_some_and(|c| {
        c.youtube_cookies_from_browser.is_some()
            || c.ytdlp_plugin_dir.is_some()
            || std::path::Path::new(&c.cookies_file).exists()
    });
    check(yt_ok, false, "YouTube auth (browser cookies / PO plugin / cookies.txt)", "set YT_COOKIES_FROM_BROWSER=firefox (signed into YouTube Music there), or run `bulker bridge` and send cookies from the browser extension, or export cookies.txt");
    if let Ok(devs) = adb_devices() {
        let connected: Vec<&str> = devs
            .iter()
            .filter(|(_, s)| s == "device")
            .map(|(s, _)| s.as_str())
            .collect();
        if connected.is_empty() {
            println!(
                "  [WARN] adb device — none connected right now (only needed for `bulker push`)"
            );
        } else {
            println!("  [PASS] adb device: {}", connected.join(", "));
        }
    }
    if failures > 0 {
        println!("doctor: {failures} required part(s) failing — see [FAIL] lines above.");
        1
    } else {
        println!("doctor: all required parts OK.");
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_exts() {
        assert!(is_audio(Path::new("a/b.FLAC")));
        assert!(is_audio(Path::new("x.m4a")));
        assert!(!is_audio(Path::new("x.m4a.part")));
        assert!(!is_audio(Path::new("apple-urls.txt")));
    }

    #[test]
    fn classify_and_validate() {
        assert!(is_apple_url("https://music.apple.com/us/album/x/1"));
        assert!(!is_apple_url("https://music.youtube.com/watch?v=x"));
        assert!(valid_url("https://youtu.be/x"));
        assert!(!valid_url("--exec=whoami"));
        assert!(!valid_url("not a url"));
    }

    #[test]
    fn gamdl_wrapper_detection() {
        assert!(wrapper_configured("  wrapper_url: http://127.0.0.1:8080\n"));
        assert!(!wrapper_configured("  wrapper_url: null\n"));
        assert!(!wrapper_configured("  media_user_token: abc\n"));
        assert!(is_alac("alac-hires") && is_alac("alac") && !is_alac("aac"));
    }

    #[test]
    fn to_flac_helpers() {
        let dir = Path::new("/music");
        let apple = Path::new("/music/apple/Coldplay/Yellow - Single/01 Yellow.m4a");
        assert!(is_apple_m4a(dir, apple));
        assert_eq!(
            flac_output_path(apple),
            Path::new("/music/apple/Coldplay/Yellow - Single/01 Yellow.flac")
        );
        // YouTube-path m4a (AAC) and non-m4a files are never transcoded.
        assert!(!is_apple_m4a(dir, Path::new("/music/Blender/big.m4a")));
        assert!(!is_apple_m4a(dir, Path::new("/music/apple/X/y.flac")));
        assert!(!is_apple_m4a(dir, Path::new("/music/apple/X/y.txt")));
        // Disabled = identity (same paths, no ffmpeg needed).
        let files = vec![apple.to_path_buf()];
        assert_eq!(maybe_transcode_to_flac(dir, &files, false), files);
    }

    #[test]
    fn split_artists_classipod_parity() {
        // ClassiPod splitArtistNames: &, ;, ,, //, feat./ft./featuring/x
        assert_eq!(split_artist_names("Fred again.. & Thomas Bangalter"), ["Fred again..", "Thomas Bangalter"]);
        assert_eq!(split_artist_names("Artist feat. Someone"), ["Artist", "Someone"]);
        assert_eq!(split_artist_names("A, B; C x D"), ["A", "B", "C", "D"]);
        assert_eq!(split_artist_names("A & A"), ["A"]); // deduped
        assert_eq!(split_artist_names("  Various  Artists "), ["Various Artists"]);
    }

    #[test]
    fn album_identity_and_score() {
        let mut t = FileTags {
            title: Some("One".into()),
            artist: Some("Fred again.. feat. Someone".into()),
            album: Some("Alexandra Palace (DJ Mix)".into()),
            album_artist: Some("Fred again..".into()),
            genre: Some("DJ Mix".into()),
            track_raw: Some("1/1".into()),
            disc_raw: Some("1/1".into()),
            date: Some("2026".into()),
            has_cover: true,
        };
        let id = album_identity(&t);
        // identity uses the full album-artist list, lowercased
        assert_eq!(id, "alexandra palace (dj mix)\u{0}fred again..");
        assert_eq!(album_score(&[&t]), 100);
        // bare file: only consistent-album/primary points (10 + 15)
        t = FileTags::default();
        assert_eq!(album_score(&[&t]), 25);
        // missing album_artist falls back to full split artist list -> feat. splits identity
        let mut u = FileTags::default();
        u.album = Some("Album".into());
        u.artist = Some("A feat. B".into());
        assert!(album_identity(&u).contains("a\u{1}b"));
    }

    #[test]
    fn dj_tag_args_cover_flow_fields() {
        let f = Path::new("/music/apple/Fred again/Alexandra Palace (DJ Mix)/01 mix.m4a");
        let tmp = Path::new("/music/apple/Fred again/Alexandra Palace (DJ Mix)/.01 mix.djtag.m4a");
        let args = dj_tag_args(f, "Fred again..", "Alexandra Palace (DJ Mix)", "Alexandra Palace (DJ Mix)", tmp);
        let joined = args.join(" ");
        assert!(joined.contains("-map 0 -c copy"));
        assert!(joined.contains("album_artist=Fred again.."));
        assert!(joined.contains("album=Alexandra Palace (DJ Mix)"));
        assert!(joined.contains("genre=DJ Mix"));
        assert!(joined.contains("track=1/1"));
        // Album/artist derived from gamdl folder layout.
        let dir = Path::new("/music");
        assert_eq!(
            dj_album_parts(dir, f),
            ("Fred again".to_string(), "Alexandra Palace (DJ Mix)".to_string())
        );
    }

    #[test]
    fn dj_playlist_written_from_batch() {
        let dir = std::env::temp_dir().join(format!("bulker-dj-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // gamdl layout: <dir>/apple/<artist>/<album>/<file>
        let album_dir = dir.join("apple/Fred again../Alexandra Palace (DJ Mix)");
        std::fs::create_dir_all(&album_dir).unwrap();
        let f1 = album_dir.join("01 Alexandra Palace (DJ Mix).m4a");
        std::fs::write(&f1, b"x").unwrap();

        // Empty batch writes nothing.
        assert!(write_dj_playlist(&dir, &[]).is_none());

        let pl = write_dj_playlist(&dir, &[f1]).expect("playlist written");
        assert_eq!(pl, dir.join("DJ Sets/Alexandra Palace (DJ Mix).m3u"));
        let text = std::fs::read_to_string(&pl).unwrap();
        assert!(text.starts_with("#EXTM3U\n"));
        assert!(text.contains("#EXTINF:-1,01 Alexandra Palace (DJ Mix)\n"));
        assert!(text.contains("../apple/Fred again../Alexandra Palace (DJ Mix)/01 Alexandra Palace (DJ Mix).m4a\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scan_library_files_dedupes_and_filters() {
        let dir = std::env::temp_dir().join(format!("bulker-libscan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.mp3"), b"").unwrap();
        std::fs::write(dir.join("sub/b.m4a"), b"").unwrap();
        std::fs::write(dir.join("sub/c.txt"), b"").unwrap();
        // Same dir passed twice (download dir == archive dir) must dedupe.
        let got = scan_library_files_in(&[dir.clone(), dir.clone()]);
        assert_eq!(got, vec![dir.join("a.mp3"), dir.join("sub/b.m4a")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn queue_lines_dedupe_and_validation() {
        // File parsing: blank lines and comments skipped, order preserved.
        let text = "\n# my list\nhttps://youtu.be/a\n  https://music.apple.com/song/x  \n\n";
        assert_eq!(
            parse_queue_lines(text),
            ["https://youtu.be/a", "https://music.apple.com/song/x"]
        );
        // Add: invalid (flag-like / non-URL) and duplicates skipped.
        let mut entries: Vec<QueueEntry> = Vec::new();
        let urls = vec![
            "https://youtu.be/a".to_string(),
            "https://youtu.be/a".to_string(), // duplicate within batch
            "--exec=whoami".to_string(),      // flag injection attempt
            "not a url".to_string(),
            "https://music.apple.com/song/x".to_string(),
        ];
        let (added, skipped) = queue_add(&mut entries, &urls);
        assert_eq!((added, skipped), (2, 3));
        assert_eq!(entries.len(), 2);
        // Re-adding an existing URL is a no-op (idempotent resume-friendly).
        let (added, skipped) = queue_add(&mut entries, &["https://youtu.be/a".to_string()]);
        assert_eq!((added, skipped), (0, 1));
    }

    #[test]
    fn queue_file_roundtrip_and_remove() {
        let dir = std::env::temp_dir().join(format!("bulker-queue-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("nested/queue.jsonl"); // parent does not exist yet
        let mut entries = Vec::new();
        queue_add(
            &mut entries,
            &[
                "https://youtu.be/a".to_string(),
                "https://youtu.be/b".to_string(),
            ],
        );
        save_queue(&path, &entries).unwrap(); // creates parent dirs, atomic rename
        assert_eq!(load_queue(&path), entries);
        // Simulate resumable progress: drop the finished first item, re-save.
        entries.remove(0);
        save_queue(&path, &entries).unwrap();
        let left = load_queue(&path);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].url, "https://youtu.be/b");
        // Malformed lines are skipped, valid neighbors survive.
        std::fs::write(&path, format!("{{\"url\":\"https://youtu.be/c\",\"added_at\":\"t\"}}\nGARBAGE\n")).unwrap();
        let got = load_queue(&path);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].url, "https://youtu.be/c");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ytdlp_org_and_thumbnail_gating() {
        // Organized layout: <dir>/<uploader>/<title> [<id>].<ext>
        let t = ytdlp_output_template(Path::new("/music"));
        assert_eq!(
            t,
            Path::new("/music/%(uploader)s/%(title)s [%(id)s].%(ext)s")
        );
        // Cover-art embedding only where it is reliable.
        for f in ["mp3", "m4a", "flac"] {
            assert_eq!(ytdlp_embed_args(f), ["--embed-thumbnail"], "{f}");
        }
        assert!(ytdlp_embed_args("opus").is_empty());
    }

    #[test]
    fn gamdl_wrapper_auth_gating() {
        // ALAC labels (incl. priority lists starting with alac) must force
        // wrapper auth; AAC labels keep gamdl's configured default mode.
        assert_eq!(gamdl_auth_args("alac"), ["--auth-mode", "wrapper"]);
        assert_eq!(gamdl_auth_args("alac-hires"), ["--auth-mode", "wrapper"]);
        assert_eq!(gamdl_auth_args("alac,aac"), ["--auth-mode", "wrapper"]);
        assert!(gamdl_auth_args("aac").is_empty());
        assert!(gamdl_auth_args("aac,alac").is_empty());
        assert!(gamdl_auth_args("atmos").is_empty());
    }

    #[test]
    fn aria2c_args_gating() {
        // Off by default, and never emitted when the binary is unavailable
        // (the caller warns + falls back in that case).
        assert!(aria2c_yt_args(false, 16, true).is_empty());
        assert!(aria2c_yt_args(true, 16, false).is_empty());
        let got = aria2c_yt_args(true, 16, true);
        assert_eq!(got[0], "--external-downloader");
        assert_eq!(got[1], "aria2c");
        assert_eq!(got[2], "--downloader-args");
        assert!(got[3].starts_with("aria2c:") && got[3].contains("-x16") && got[3].contains("-s16"));
        // Connections are clamped to a sane range.
        assert!(aria2c_yt_args(true, 999, true)[3].contains("-x32"));
        assert!(aria2c_yt_args(true, 0, true)[3].contains("-x1 "));
        // The CLI flag parses (and defaults off).
        assert!(parse(&["--aria2c".into()], "u").unwrap().aria2c);
        assert!(!parse(&[], "u").unwrap().aria2c);
    }

    #[test]
    fn wrapper_url_parsing() {
        // Doctor must probe the endpoint the user actually configured, not a
        // hardcoded 127.0.0.1:8080.
        let hp = |v: &str| parse_wrapper_url(v).unwrap();
        assert_eq!(hp("http://127.0.0.1:8080"), ("127.0.0.1".into(), 8080));
        assert_eq!(hp("http://127.0.0.1:8080/"), ("127.0.0.1".into(), 8080));
        assert_eq!(hp("http://localhost"), ("localhost".into(), 80));
        assert_eq!(hp("https://wrapper.lan"), ("wrapper.lan".into(), 443));
        assert_eq!(hp("127.0.0.1:9000"), ("127.0.0.1".into(), 9000));
        assert_eq!(
            wrapper_host_port("auth:\n  wrapper_url: http://127.0.0.1:8080\n"),
            Some(("127.0.0.1".into(), 8080))
        );
        assert_eq!(wrapper_host_port("wrapper_url: null\n"), None);
        assert_eq!(parse_wrapper_url(""), None);
        assert_eq!(parse_wrapper_url("http://"), None);
    }

    #[test]
    fn gamdl_token() {
        assert!(token_present("media_user_token: abc123\n"));
        assert!(token_present("Cookies_Path: \"/tmp/c.txt\"\n"));
        assert!(!token_present("media_user_token:\n"));
        assert!(!token_present("other: x\n"));
    }

    #[test]
    fn shell_quoting() {
        assert_eq!(
            shell_quote("/storage/emulated/0/Music"),
            "/storage/emulated/0/Music"
        );
        assert_eq!(shell_quote("/a b/c'd"), "'/a b/c'\\''d'");
    }

    #[test]
    fn device_resolution() {
        let dev = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            resolve_device(Some("21d81470"), &dev(&[("21d81470", "device")])).unwrap(),
            "21d81470"
        );
        assert!(resolve_device(Some("21d81470"), &dev(&[("21d81470", "unauthorized")])).is_err());
        assert_eq!(
            resolve_device(None, &dev(&[("abc", "device")])).unwrap(),
            "abc"
        );
        assert_eq!(
            resolve_device(None, &dev(&[("abc", "device"), ("21d81470", "device")])).unwrap(),
            "21d81470"
        );
        assert!(resolve_device(None, &dev(&[("a", "device"), ("b", "device")])).is_err());
        assert!(resolve_device(None, &dev(&[])).is_err());
    }

    #[test]
    fn dest_preset_wins_without_device() {
        assert_eq!(
            choose_dest("unused", Some("/storage/1234-5678/Music/".into())),
            "/storage/1234-5678/Music"
        );
    }

    #[test]
    fn new_files_diff() {
        let dir = std::env::temp_dir().join(format!("bulker-music-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("apple")).unwrap();
        std::fs::write(dir.join("old.flac"), b"").unwrap();
        let before: HashSet<PathBuf> = collect_audio(&dir).into_iter().collect();
        std::fs::write(dir.join("apple/new.m4a"), b"").unwrap();
        std::fs::write(dir.join("notes.txt"), b"").unwrap();
        let got = new_files(&before, &dir);
        assert_eq!(got, vec![dir.join("apple/new.m4a")]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
