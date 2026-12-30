//! Optional adb push to an Android phone. Kept small: pick one connected
//! device, create parent dirs in one shell call, push files preserving
//! their paths relative to the source folder.

use crate::config::Config;
use crate::util;
use std::path::PathBuf;
use std::process::Command;

fn devices() -> Result<Vec<(String, String)>, String> {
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
            other => dir = Some(PathBuf::from(other)),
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
    let serial = match pick_device(device.as_deref(), cfg) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    if !util::which("adb") {
        eprintln!("adb not found on PATH");
        return 1;
    }

    let mut parents: Vec<String> = Vec::new();
    for f in &files {
        if let Ok(rel) = f.strip_prefix(&dir) {
            if let Some(parent) = rel.parent() {
                if !parent.as_os_str().is_empty() {
                    let p = parent.to_string_lossy().replace('\\', "/");
                    let target = format!("{dest}/{p}");
                    if !parents.contains(&target) {
                        parents.push(target);
                    }
                }
            }
        }
    }
    if !parents.is_empty() {
        let mut shell = String::from("mkdir -p");
        for p in &parents {
            shell.push(' ');
            shell.push_str(&util::shell_quote(p));
        }
        let ok = Command::new("adb")
            .args(["-s", &serial, "shell", &shell])
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            eprintln!("failed to create phone directories");
            return 1;
        }
    }

    let mut failed = 0;
    for f in &files {
        let rel = match f.strip_prefix(&dir) {
            Ok(r) => r.to_string_lossy().replace('\\', "/"),
            Err(_) => f
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        };
        let target = format!("{dest}/{rel}");
        let status = Command::new("adb")
            .args(["-s", &serial, "push", "--sync"])
            .arg(f)
            .arg(&target)
            .status();
        if matches!(status, Ok(s) if s.success()) {
            println!("pushed: {target}");
        } else {
            // Older adb may reject --sync after push on some versions.
            let retry = Command::new("adb")
                .args(["-s", &serial, "push"])
                .arg(f)
                .arg(&target)
                .status();
            if matches!(retry, Ok(s) if s.success()) {
                println!("pushed: {target}");
            } else {
                eprintln!("failed: {}", f.display());
                failed += 1;
            }
        }
    }
    println!("Done: {} pushed, {failed} failed", files.len() - failed);
    if failed > 0 {
        1
    } else {
        0
    }
}
