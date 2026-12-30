//! Persistent download queue with network-failure pause/resume.
//!
//! One URL per line in `queue.txt`. The queue is saved atomically after
//! every finished item. A failed item stays in the queue; the worker
//! pauses, retries, and exits cleanly if the network is still down.

use crate::config::{self, Config};
use crate::engine::{self, DownloadOptions};
use crate::util;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn queue_file() -> PathBuf {
    config::queue_path()
}

fn load(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// Atomic temp-file + rename so an interrupted run never corrupts the queue.
fn save(path: &Path, items: &[String]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    let tmp = path.with_extension("txt.tmp");
    let mut text = String::new();
    for item in items {
        text.push_str(item);
        text.push('\n');
    }
    std::fs::write(&tmp, text).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("cannot replace {}: {e}", path.display()))
}

pub fn run(args: &[String], cfg: &Config) -> i32 {
    let path = queue_file();
    let action = args.first().map(String::as_str).unwrap_or("list");
    match action {
        "add" => {
            let mut items = load(&path);
            let mut added = 0;
            let mut skipped = 0;
            for raw in &args[1..] {
                let u = raw.trim().to_string();
                if !util::valid_url(&u) {
                    eprintln!("invalid URL skipped: {u}");
                    skipped += 1;
                    continue;
                }
                if items.contains(&u) {
                    skipped += 1;
                    continue;
                }
                items.push(u);
                added += 1;
            }
            match save(&path, &items) {
                Ok(()) => {
                    println!(
                        "Queue: {added} added, {skipped} skipped ({})",
                        path.display()
                    );
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
        "list" => {
            let items = load(&path);
            if items.is_empty() {
                println!("Queue is empty.");
                return 0;
            }
            for (i, item) in items.iter().enumerate() {
                println!("{:>3}. {item}", i + 1);
            }
            println!("{} item(s) in {}", items.len(), path.display());
            0
        }
        "remove" => {
            let mut items = load(&path);
            let mut indexes: Vec<usize> = Vec::new();
            for a in &args[1..] {
                if let Ok(n) = a.parse::<usize>() {
                    if n >= 1 && n <= items.len() {
                        indexes.push(n - 1);
                    } else {
                        eprintln!("no item {n}");
                    }
                }
            }
            indexes.sort_unstable();
            indexes.dedup();
            for i in indexes.iter().rev() {
                items.remove(*i);
            }
            match save(&path, &items) {
                Ok(()) => {
                    println!("Queue: {} item(s) left", items.len());
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
        "clear" => match save(&path, &[]) {
            Ok(()) => {
                println!("Queue cleared.");
                0
            }
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        "run" => run_queue(&args[1..], cfg, &path),
        "-h" | "--help" | "help" => {
            println!(
                "usage: bulker-rs queue [add URL... | list | remove N... | clear | run [options]]"
            );
            println!("run options: --attempts N --pause SECS --format F --apple-codec C --to-flac --dir DIR");
            0
        }
        other => {
            eprintln!("unknown queue action '{other}' (add|list|remove|clear|run)");
            2
        }
    }
}

fn run_queue(args: &[String], cfg: &Config, path: &Path) -> i32 {
    let mut attempts = cfg.queue_attempts.max(1);
    let mut pause_secs = cfg.queue_pause_secs;
    let mut download = DownloadOptions::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--attempts" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<u32>().ok()) {
                    Some(n) if n > 0 => attempts = n,
                    _ => {
                        eprintln!("--attempts needs a positive integer");
                        return 2;
                    }
                }
            }
            "--pause" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<u64>().ok()) {
                    Some(n) => pause_secs = n,
                    None => {
                        eprintln!("--pause needs a number of seconds");
                        return 2;
                    }
                }
            }
            "--format" => {
                i += 1;
                let f = args.get(i).cloned().unwrap_or_default();
                if !crate::youtube::FORMATS.contains(&f.as_str()) {
                    eprintln!("unknown --format '{f}'");
                    return 2;
                }
                download.format = Some(f);
            }
            "--apple-codec" => {
                i += 1;
                let c = args.get(i).cloned().unwrap_or_default();
                if !crate::apple::CODECS.contains(&c.as_str()) {
                    eprintln!("unknown --apple-codec '{c}'");
                    return 2;
                }
                download.apple_codec = Some(c);
            }
            "--apple-priority" => {
                i += 1;
                let p = args.get(i).cloned().unwrap_or_default();
                if let Err(e) = engine::validate_priority(&p) {
                    eprintln!("{e}");
                    return 2;
                }
                download.apple_priority = Some(p);
            }
            "--to-flac" => download.to_flac = Some(true),
            "--no-flac" => download.to_flac = Some(false),
            "--dir" => {
                i += 1;
                download.dir = args.get(i).cloned();
            }
            "--aria2c" => download.aria2c = Some(true),
            "--no-aria2c" => download.aria2c = Some(false),
            other => {
                eprintln!("unknown queue run option: {other}");
                return 2;
            }
        }
        i += 1;
    }

    loop {
        let items = load(path);
        let Some(url) = items.first().cloned() else {
            println!("Queue finished.");
            return 0;
        };
        let mut done = false;
        for attempt in 1..=attempts {
            println!("\n[queue] {url} (attempt {attempt}/{attempts})");
            if engine::download_all(std::slice::from_ref(&url), cfg, &download) {
                let mut rest = load(path);
                if !rest.is_empty() {
                    rest.remove(0);
                    if let Err(e) = save(path, &rest) {
                        eprintln!("{e}");
                        return 1;
                    }
                }
                done = true;
                break;
            }
            if attempt < attempts {
                println!(
                    "[queue] network/download failed — pausing {pause_secs}s before retry. \
                     Queue is saved; Ctrl+C and run `bulker-rs queue run` later to resume."
                );
                std::thread::sleep(Duration::from_secs(pause_secs));
            }
        }
        if !done {
            println!(
                "[queue] {url} failed after {attempts} attempt(s). It stays at the front of the queue."
            );
            println!("Resume later with: bulker-rs queue run");
            return 1;
        }
        let delay = cfg.request_delay_ms;
        if delay > 0 && !load(path).is_empty() {
            // Gentle pacing between items to avoid request bursts.
            std::thread::sleep(Duration::from_millis(delay));
        }
    }
}
