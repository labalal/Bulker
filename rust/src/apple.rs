//! Apple Music provider. Thin wrapper around gamdl.
//! AAC needs only gamdl auth; ALAC lossless additionally needs wrapper-v2
//! running and a logged-in wrapper session (`--auth-mode wrapper`).

use crate::audio;
use crate::config::{self, Config};
use crate::util;
use crate::wrapper;
use std::collections::HashSet;
use std::path::PathBuf;

pub const CODECS: &[&str] = &[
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

pub struct Options {
    pub codec: Option<String>,
    pub priority: Option<String>,
    pub to_flac: Option<bool>,
    pub dir: Option<String>,
    pub allow_duplicates: Option<bool>,
}

pub fn is_alac(label: &str) -> bool {
    label.split(',').any(|tok| tok.trim().starts_with("alac"))
}

fn gamdl_ready() -> Result<(), String> {
    if !util::which("gamdl") {
        return Err(
            "gamdl not installed. Install it with: uv tool install 'gamdl[widevine]'".into(),
        );
    }
    if !wrapper::gamdl_token_or_wrapper_configured() {
        return Err(format!(
            "gamdl is not authenticated — run `bulker-rs login apple` (wrapper-v2 + gamdl) or `gamdl auth` first (config: {})",
            config::gamdl_config_path().display()
        ));
    }
    Ok(())
}

pub fn download(urls: &[String], cfg: &Config, opts: &Options) -> Result<(), String> {
    gamdl_ready()?;
    let dir = opts
        .dir
        .as_deref()
        .map(config::expand_path)
        .unwrap_or_else(|| cfg.download_dir());
    let out = dir.join("apple");
    std::fs::create_dir_all(&out).map_err(|e| format!("cannot create {}: {e}", out.display()))?;

    let before: HashSet<PathBuf> = util::collect_audio(&out).into_iter().collect();

    let priority = opts.priority.clone().or_else(|| cfg.apple_priority.clone());
    let label = if let Some(p) = priority.as_deref() {
        for tok in p.split(',') {
            if !CODECS.contains(&tok.trim()) {
                return Err(format!("unknown codec '{}' in priority", tok.trim()));
            }
        }
        p.to_string()
    } else {
        opts.codec
            .clone()
            .unwrap_or_else(|| cfg.apple_codec.clone())
    };
    if priority.is_none() && !CODECS.contains(&label.as_str()) {
        return Err(format!(
            "unknown Apple codec '{label}' (one of {})",
            CODECS.join("|")
        ));
    }

    let mut args: Vec<String> = vec![
        "rip".into(),
        "--output-dir".into(),
        out.to_string_lossy().into_owned(),
    ];
    if priority.is_some() {
        args.push("--song-codec-priority".into());
        args.push(label.clone());
        println!("[Apple Music -> gamdl priority {label}]");
    } else {
        args.push("--song-codec".into());
        args.push(label.clone());
        println!("[Apple Music -> gamdl {label}]");
    }
    // gamdl skips files that already exist by default. --overwrite allows
    // testing a different codec or re-downloading the same song.
    if opts.allow_duplicates.unwrap_or(cfg.allow_duplicates) {
        args.push("--overwrite".into());
    }
    if is_alac(&label) {
        args.push("--auth-mode".into());
        args.push("wrapper".into());
        let endpoint = wrapper::endpoint_url(cfg);
        if !wrapper::wrapper_url_in_gamdl() {
            eprintln!(
                "warning: ALAC requested but wrapper_url is not set in {}. \
                 Apple normally refuses lossless without wrapper-v2. Forcing --auth-mode wrapper.",
                config::gamdl_config_path().display()
            );
        } else if !wrapper::tcp_up(&endpoint) {
            eprintln!(
                "warning: wrapper-v2 is not reachable at {endpoint}. \
                 Start it with `bulker-rs wrapper start` or use --apple-codec aac."
            );
        }
        if wrapper::session_state(&endpoint).as_deref() == Some("logged_out") {
            eprintln!(
                "warning: wrapper Apple session is logged_out — run `bulker-rs login apple` to sign in."
            );
        }
    }
    args.push("--".into());
    args.extend(urls.iter().cloned());

    util::run_inherit("gamdl", &args)?;

    let to_flac = opts.to_flac.unwrap_or(cfg.apple_to_flac);
    if to_flac {
        let after = util::collect_audio(&out);
        for f in after {
            if before.contains(&f) {
                continue;
            }
            let is_m4a = f.extension().is_some_and(|e| e.eq_ignore_ascii_case("m4a"));
            if is_m4a {
                match audio::convert_to_flac(&f, true) {
                    Ok(dest) => println!("transcoded to FLAC: {}", dest.display()),
                    Err(e) => eprintln!("warning: FLAC transcode failed for {}: {e}", f.display()),
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_alac_tiers() {
        assert!(is_alac("alac"));
        assert!(is_alac("alac-hires"));
        assert!(is_alac("alac,aac"));
        assert!(is_alac("aac,alac-hires"));
        assert!(!is_alac("aac"));
    }
}
