//! Honest audio conversion with ffmpeg.
//!
//! ALAC and FLAC are both lossless, so ALAC -> FLAC is a true lossless
//! transcode (tags and cover art preserved). MP3/AAC/Opus -> FLAC is only
//! a container/codec change: it cannot restore discarded detail. This
//! module refuses lossy -> FLAC and offers no fake "lossy to hi-res" upscaling.

use crate::{telemetry, util};
use std::path::{Path, PathBuf};
use std::time::Instant;

pub fn flac_output_path(path: &Path) -> PathBuf {
    path.with_extension("flac")
}

/// Lossless codecs only. Lossy sources are never expanded into FLAC.
pub fn is_lossless_codec(codec: &str) -> bool {
    let c = codec.to_lowercase();
    c == "alac"
        || c == "flac"
        || c.starts_with("pcm_")
        || matches!(c.as_str(), "truehd" | "mlp" | "wavpack" | "ape" | "tta")
}

/// Read the first audio stream codec with ffprobe.
pub fn probe_codec(src: &Path) -> Result<String, String> {
    if !util::which("ffprobe") {
        return Err("ffprobe not found on PATH (install ffmpeg)".into());
    }
    let src_s = src.to_string_lossy();
    let out = util::run_output(
        "ffprobe",
        &[
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=codec_name",
            "-of",
            "default=nw=1:nk=1",
            src_s.as_ref(),
        ],
    )
    .map_err(|e| format!("cannot run ffprobe: {e}"))?;
    if !out.status.success() {
        return Err("ffprobe could not read the file".into());
    }
    let codec = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if codec.is_empty() {
        return Err("no audio stream found".into());
    }
    Ok(codec)
}

/// Convert one lossless audio file to FLAC. Preserves metadata and cover art.
/// Returns the new path. When `replace` is true, removes the source only
/// after ffmpeg succeeds and the output is non-empty.
pub fn convert_to_flac(src: &Path, replace: bool) -> Result<PathBuf, String> {
    if !util::which("ffmpeg") {
        return Err("ffmpeg not found on PATH".into());
    }
    if src
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("flac"))
    {
        return Err("already FLAC".into());
    }
    let codec = probe_codec(src)?;
    if !is_lossless_codec(&codec) {
        return Err(format!(
            "refusing lossy->FLAC ({codec} is lossy; FLAC cannot restore lost detail — download the lossless source instead)"
        ));
    }
    let dest = flac_output_path(src);
    if dest == src {
        return Err("source and destination are the same".into());
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    let src_s = src.to_string_lossy().into_owned();
    let dest_s = dest.to_string_lossy().into_owned();
    let args: Vec<String> = [
        "-v",
        "error",
        "-nostdin",
        "-y",
        "-i",
        &src_s,
        "-map",
        "0:a:0",
        "-map",
        "0:v?",
        "-map_metadata",
        "0",
        "-c:a",
        "flac",
        "-compression_level",
        "8",
        "-c:v",
        "copy",
        &dest_s,
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect();
    if util::run_inherit("ffmpeg", &args).is_err()
        || !dest.is_file()
        || std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0) == 0
    {
        let _ = std::fs::remove_file(&dest);
        return Err("ffmpeg conversion failed".into());
    }
    if replace {
        let _ = std::fs::remove_file(src);
    }
    Ok(dest)
}

pub fn run_convert(args: &[String]) -> i32 {
    let mut replace = false;
    let mut paths: Vec<PathBuf> = Vec::new();
    for a in args {
        match a.as_str() {
            "--replace" => replace = true,
            "--keep" => replace = false,
            "-h" | "--help" => {
                println!("usage: bulker-rs convert [--replace] <file-or-dir>...");
                println!("  Lossless ALAC/M4A/TrueHD -> FLAC only. Refuses lossy sources.");
                println!("  Keeps the original unless --replace is passed.");
                return 0;
            }
            p if p.starts_with('-') => {
                eprintln!("unknown option: {p}");
                return 2;
            }
            p => paths.push(crate::config::expand_path(p)),
        }
    }
    if paths.is_empty() {
        eprintln!("usage: bulker-rs convert [--replace] <file-or-dir>...");
        return 2;
    }
    let mut files = Vec::new();
    for p in paths {
        if p.is_dir() {
            for f in util::collect_audio(&p) {
                let ext = f
                    .extension()
                    .map(|e| e.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                if ext != "flac" {
                    files.push(f);
                }
            }
        } else if p.is_file() {
            files.push(p);
        } else {
            eprintln!("not found: {}", p.display());
        }
    }
    if files.is_empty() {
        println!("No non-FLAC audio files to convert.");
        return 0;
    }
    let mut failed = 0;
    for f in &files {
        let started = Instant::now();
        match convert_to_flac(f, replace) {
            Ok(dest) => {
                telemetry::metric(
                    "convert.duration_ms",
                    started.elapsed().as_secs_f64() * 1000.0,
                    "ms",
                    &[("status", "ok")],
                );
                println!("FLAC: {}", dest.display());
            }
            Err(e) => {
                telemetry::metric(
                    "convert.duration_ms",
                    started.elapsed().as_secs_f64() * 1000.0,
                    "ms",
                    &[("status", "error")],
                );
                eprintln!("warning: {}: {e}", f.display());
                failed += 1;
            }
        }
    }
    if failed > 0 {
        1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flac_name_replaces_extension() {
        assert_eq!(
            flac_output_path(Path::new("a/b/song.m4a")),
            PathBuf::from("a/b/song.flac")
        );
    }

    #[test]
    fn only_lossless_codecs_pass() {
        assert!(is_lossless_codec("alac"));
        assert!(is_lossless_codec("flac"));
        assert!(is_lossless_codec("pcm_s24le"));
        assert!(is_lossless_codec("truehd"));
        assert!(!is_lossless_codec("aac"));
        assert!(!is_lossless_codec("mp3"));
        assert!(!is_lossless_codec("opus"));
    }
}
