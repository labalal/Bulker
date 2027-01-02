//! Persistent download queue with network-failure pause/resume.
//!
//! One URL per line in `queue.txt`. The queue lives in memory while `queue
//! run` works and is saved with temp-file + rename only after an item
//! succeeds. A failed item stays at the front; the worker pauses, retries,
//! and exits cleanly if the network is still down.

use crate::config::{self, Config};
use crate::engine::{self, DownloadOptions};
use crate::{telemetry, util};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// In-memory view of the queue file. No database is needed for a list this
/// small: loading once and saving only on change is faster and simpler.
struct Queue {
    path: PathBuf,
    items: Vec<String>,
}

impl Queue {
    fn load(path: &Path) -> Self {
        let items = std::fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(str::to_string)
            .collect();
        Self {
            path: path.to_path_buf(),
            items,
        }
    }

    /// Atomic temp-file + rename so an interrupted run never corrupts the queue.
    fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        let name = self
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("queue.txt");
        let tmp = self.path.with_file_name(format!("{name}.tmp"));
        let mut text = String::with_capacity(
            self.items.iter().map(String::len).sum::<usize>() + self.items.len(),
        );
        for item in &self.items {
            text.push_str(item);
            text.push('\n');
        }
        std::fs::write(&tmp, text).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &self.path)
            .map_err(|e| format!("cannot replace {}: {e}", self.path.display()))
    }

    fn front(&self) -> Option<&String> {
        self.items.first()
    }

    fn pop_front(&mut self) -> Option<String> {
        if self.items.is_empty() {
            None
        } else {
            Some(self.items.remove(0))
        }
    }

    fn remove_indexes(&mut self, mut indexes: Vec<usize>) {
        indexes.sort_unstable();
        indexes.dedup();
        for i in indexes.into_iter().rev() {
            if i < self.items.len() {
                self.items.remove(i);
            }
        }
    }
}

/// Queue entries for the TUI queue screen (same file `queue run` uses).
pub fn items() -> Vec<String> {
    Queue::load(&config::queue_path()).items
}

/// Friendly song label for the queue screen (offline, from the URL).
pub fn label(url: &str) -> String {
    let rest = url.split("://").nth(1).unwrap_or(url).trim_end_matches('/');
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_lowercase();
    let titleize = |s: &str| {
        let words: Vec<String> = s
            .trim_matches('-')
            .split(['-', '_'])
            .filter(|w| !w.is_empty())
            .map(|w| {
                let mut c = w.chars();
                match c.next() {
                    Some(first) => first.to_uppercase().collect::<String>() + c.as_str(),
                    None => String::new(),
                }
            })
            .collect();
        words.join(" ")
    };
    if host.contains("music.apple.com") || host.contains("itunes.apple.com") {
        let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        // Apple paths end with a numeric ID; the slug before it is the title.
        for i in 1..segs.len() {
            if segs[i].parse::<u64>().is_ok() {
                let label = titleize(segs[i - 1]);
                if !label.is_empty() {
                    return label;
                }
            }
        }
        // Song URLs can include /song/<slug>/<id>; use the last slug before ID.
        for seg in segs.iter().rev() {
            if !matches!(
                *seg,
                "album" | "song" | "playlist" | "artist" | "us" | "in" | "gb"
            ) && seg.parse::<u64>().is_err()
            {
                let label = titleize(seg);
                if !label.is_empty() {
                    return label;
                }
            }
        }
    }
    if host.contains("youtube.com") || host.contains("youtu.be") {
        if let Some((_, v)) = url.split_once("v=") {
            let id = v.split(&['&', '#'][..]).next().unwrap_or(v);
            return format!("YouTube video {id}");
        }
        if let Some((_, list)) = url.split_once("list=") {
            let id = list.split(&['&', '#'][..]).next().unwrap_or(list);
            return format!("YouTube playlist {id}");
        }
        if host.contains("youtu.be") {
            let id = path.split('/').next().unwrap_or(path);
            return format!("YouTube video {id}");
        }
    }
    if !host.is_empty() {
        return host.to_string();
    }
    url.to_string()
}

/// Add URLs without printing (TUI); returns (added, skipped).
/// Duplicate URLs are allowed only when `allow_duplicates` is true.
pub fn add_urls(urls: &[String], allow_duplicates: bool) -> Result<(usize, usize), String> {
    let path = config::queue_path();
    let mut queue = Queue::load(&path);
    let (mut added, mut skipped) = (0, 0);
    for raw in urls {
        let u = raw.trim().to_string();
        if u.is_empty() || !util::valid_url(&u) || (!allow_duplicates && queue.items.contains(&u)) {
            skipped += 1;
            continue;
        }
        queue.items.push(u);
        added += 1;
    }
    queue.save()?;
    Ok((added, skipped))
}

pub fn remove_at(index: usize) -> Result<bool, String> {
    let path = config::queue_path();
    let mut queue = Queue::load(&path);
    if index >= queue.items.len() {
        return Ok(false);
    }
    queue.remove_indexes(vec![index]);
    queue.save()?;
    Ok(true)
}

pub fn clear_all() -> Result<(), String> {
    let queue = Queue {
        path: config::queue_path(),
        items: Vec::new(),
    };
    queue.save()
}

pub fn run(args: &[String], cfg: &Config) -> i32 {
    let path = config::queue_path();
    let action = args.first().map(String::as_str).unwrap_or("list");
    match action {
        "add" => {
            let mut queue = Queue::load(&path);
            let mut added = 0;
            let mut skipped = 0;
            for raw in &args[1..] {
                let u = raw.trim().to_string();
                if !util::valid_url(&u) {
                    eprintln!("invalid URL skipped: {u}");
                    skipped += 1;
                    continue;
                }
                if !cfg.allow_duplicates && queue.items.contains(&u) {
                    skipped += 1;
                    continue;
                }
                queue.items.push(u);
                added += 1;
            }
            match queue.save() {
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
            let queue = Queue::load(&path);
            if queue.items.is_empty() {
                println!("Queue is empty.");
                return 0;
            }
            for (i, item) in queue.items.iter().enumerate() {
                println!("{:>3}. {item}", i + 1);
            }
            println!("{} item(s) in {}", queue.items.len(), path.display());
            0
        }
        "remove" => {
            let mut queue = Queue::load(&path);
            let mut indexes: Vec<usize> = Vec::new();
            for a in &args[1..] {
                if let Ok(n) = a.parse::<usize>() {
                    if n >= 1 && n <= queue.items.len() {
                        indexes.push(n - 1);
                    } else {
                        eprintln!("no item {n}");
                    }
                }
            }
            queue.remove_indexes(indexes);
            match queue.save() {
                Ok(()) => {
                    println!("Queue: {} item(s) left", queue.items.len());
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
        "clear" => {
            let queue = Queue {
                path: path.clone(),
                items: Vec::new(),
            };
            match queue.save() {
                Ok(()) => {
                    println!("Queue cleared.");
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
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
    let span =
        telemetry::Span::new("queue.run").attr("items", Queue::load(path).items.len().to_string());
    let started = Instant::now();
    let code = run_queue_inner(args, cfg, path);
    let code_s = code.to_string();
    let remaining_s = Queue::load(path).items.len().to_string();
    telemetry::metric(
        "queue.run.duration_ms",
        started.elapsed().as_secs_f64() * 1000.0,
        "ms",
        &[("exit_code", &code_s), ("remaining", &remaining_s)],
    );
    span.finish(if code == 0 { "ok" } else { "error" });
    code
}

fn run_queue_inner(args: &[String], cfg: &Config, path: &Path) -> i32 {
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

    let mut queue = Queue::load(path);
    loop {
        let Some(url) = queue.front().cloned() else {
            println!("Queue finished.");
            return 0;
        };
        let item_started = Instant::now();
        let mut done = false;
        for attempt in 1..=attempts {
            println!("\n[queue] {url} (attempt {attempt}/{attempts})");
            if engine::download_all(std::slice::from_ref(&url), cfg, &download) {
                queue.pop_front();
                if let Err(e) = queue.save() {
                    eprintln!("{e}");
                    telemetry::log(
                        "error",
                        "queue save failed after download",
                        &[("remaining", &queue.items.len().to_string())],
                    );
                    return 1;
                }
                done = true;
                break;
            }
            if attempt < attempts {
                let attempt_s = attempt.to_string();
                let remaining_s = queue.items.len().to_string();
                telemetry::log(
                    "warn",
                    "queue item failed; pausing before retry",
                    &[("attempt", &attempt_s), ("items_remaining", &remaining_s)],
                );
                println!(
                    "[queue] network/download failed — pausing {pause_secs}s before retry. \
                     Queue is saved; Ctrl+C and run `bulker-rs queue run` later to resume."
                );
                std::thread::sleep(Duration::from_secs(pause_secs));
            }
        }
        let status = if done { "ok" } else { "failed" };
        telemetry::metric(
            "queue.item.duration_ms",
            item_started.elapsed().as_secs_f64() * 1000.0,
            "ms",
            &[("status", status)],
        );
        if !done {
            telemetry::log(
                "error",
                "queue item failed after attempts",
                &[("items_remaining", &queue.items.len().to_string())],
            );
            println!(
                "[queue] {url} failed after {attempts} attempt(s). It stays at the front of the queue."
            );
            println!("Resume later with: bulker-rs queue run");
            return 1;
        }
        let delay = cfg.request_delay_ms;
        if delay > 0 && !queue.items.is_empty() {
            // Gentle pacing between items to avoid request bursts.
            std::thread::sleep(Duration::from_millis(delay));
        }
    }
}
