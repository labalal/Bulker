//! Optional adb push to an Android phone. Kept small: pick one connected
//! device, create parent dirs in one shell call, push files preserving
//! their paths relative to the source folder.

use crate::config::Config;
use crate::util;
use std::path::{Path, PathBuf};
use std::process::Command;

fn devices() -> Result<Vec<(String, String)>, String> {
    let out =
        util::run_output("adb", &["devices"]).map_err(|e| format!("adb not runnable: {e}"))?;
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

fn pick_device(preferred: Option<&str>, cfg: &Config) -> Result<String, String> {
    let all = devices()?;
    let connected: Vec<&str> = all
        .iter()
        .filter(|(_, s)| s == "device")
        .map(|(s, _)| s.as_str())
        .collect();
    let want = preferred
        .or(cfg.adb_device.as_deref())
        .filter(|s| !s.is_empty());
    if let Some(p) = want {
        if connected.contains(&p) {
            return Ok(p.to_string());
        }
        return Err(format!(
            "device {p} is not connected (state 'device'). Connected: {}",
            connected.join(", ")
        ));
    }
    match connected.as_slice() {
        [one] => Ok((*one).to_string()),
        [] => Err("no adb device connected".into()),
        _ => Err(format!(
            "multiple adb devices ({}); pass --device SERIAL",
            connected.join(", ")
        )),
    }
}

fn target_for(dest: &str, rel: &str) -> String {
    match rel.rsplit_once('/') {
        Some((parent, _)) if !parent.is_empty() => format!("{dest}/{parent}"),
        _ => dest.to_string(),
    }
}

fn relative_path(base: &Path, file: &Path) -> String {
    file.strip_prefix(base)
        .map(|r| r.to_string_lossy().into_owned())
        .unwrap_or_else(|_| {
            file.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        })
        .replace('\\', "/")
}

/// Push `files` (relative to `base`) to `dest` on the adb phone.
///
/// Fast path: create all remote folders in one `adb shell` call, then send
/// files per target folder in one `adb push --sync` call. `--sync` skips
/// files that did not change, so repeated pushes are cheap. If a batched
/// push is rejected by an older adb, it falls back to one push per file.
pub fn push_files(
    files: &[PathBuf],
    base: &Path,
    dest: &str,
    cfg: &Config,
    device: Option<&str>,
) -> Result<(), String> {
    if files.is_empty() {
        println!("No new audio files to push.");
        return Ok(());
    }
    if !util::which("adb") {
        return Err("adb not found on PATH".into());
    }
    let serial = pick_device(device, cfg)?;
    let dest = dest.trim().trim_end_matches('/');
    if dest.is_empty() {
        return Err("phone destination folder is empty".into());
    }

    // Group files by remote folder, keeping relative paths (apple/, artist/…).
    let mut groups: Vec<(String, Vec<PathBuf>)> = Vec::new();
    for f in files {
        let rel = relative_path(base, f);
        let target = target_for(dest, &rel);
        match groups.iter_mut().find(|(t, _)| *t == target) {
            Some((_, list)) => list.push(f.clone()),
            None => groups.push((target, vec![f.clone()])),
        }
    }

    // Create every remote folder in one shell call.
    let mut dirs: Vec<String> = vec![dest.to_string()];
    for (target, _) in &groups {
        if !dirs.contains(target) {
            dirs.push(target.clone());
        }
    }
    let mut shell = String::from("mkdir -p");
    for d in &dirs {
        shell.push(' ');
        shell.push_str(&util::shell_quote(d));
    }
    let ok = Command::new("adb")
        .args(["-s", &serial, "shell", &shell])
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        return Err("failed to create phone directories".into());
    }

    let mut pushed = 0usize;
    let mut failed = 0usize;
    for (target, group) in &groups {
        // One adb process per target folder with --sync (incremental, fast).
        let mut batch = Command::new("adb");
        batch.args(["-s", &serial, "push", "--sync"]);
        for f in group {
            batch.arg(f);
        }
        batch.arg(target);
        if batch.status().is_ok_and(|s| s.success()) {
            pushed += group.len();
            println!("pushed {} file(s) -> phone:{target}", group.len());
            continue;
        }
        // Older adb may reject --sync with many sources; retry per file.
        for f in group {
            let rel = relative_path(base, f);
            let remote = format!("{dest}/{rel}");
            let status = Command::new("adb")
                .args(["-s", &serial, "push", "--sync"])
                .arg(f)
                .arg(&remote)
                .status();
            if matches!(status, Ok(s) if s.success()) {
                pushed += 1;
                println!("pushed: phone:{remote}");
            } else {
                let retry = Command::new("adb")
                    .args(["-s", &serial, "push"])
                    .arg(f)
                    .arg(&remote)
                    .status();
                if matches!(retry, Ok(s) if s.success()) {
                    pushed += 1;
                    println!("pushed: phone:{remote}");
                } else {
                    eprintln!("failed: {}", f.display());
                    failed += 1;
                }
            }
        }
    }
    println!("Phone push done: {pushed} pushed, {failed} failed -> {dest}");
    if failed > 0 {
        Err(format!("{failed} file(s) failed to push to phone"))
    } else {
        Ok(())
    }
}

pub fn run_push(args: &[String], cfg: &Config) -> i32 {
    let mut dir: Option<PathBuf> = None;
    let mut dest: Option<String> = None;
    let mut device: Option<String> = None;
    let mut dry_run = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--device" | "-s" => device = it.next().cloned(),
            "--dest" => dest = it.next().cloned(),
            "--dry-run" => dry_run = true,
            "-h" | "--help" => {
                println!("usage: bulker-rs push [--device SERIAL] [--dest DIR] [--dry-run] [DIR]");
                return 0;
            }
            other if other.starts_with('-') => {
                eprintln!("unknown option: {other}");
                return 2;
            }
            other => dir = Some(crate::config::expand_path(other)),
        }
    }
    let dir = dir.unwrap_or_else(|| cfg.download_dir());
    let files = util::collect_audio(&dir);
    if files.is_empty() {
        println!("No audio files in {}", dir.display());
        return 0;
    }
    let dest = dest.unwrap_or_else(|| cfg.phone_music_dir.clone());
    if dry_run {
        println!(
            "Would push {} file(s) from {} to phone:{dest}",
            files.len(),
            dir.display()
        );
        return 0;
    }
    match push_files(&files, &dir, &dest, cfg, device.as_deref()) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}
