//! Local-only telemetry. There is no network code in this module.
//!
//! Spans, metrics, and logs use OpenTelemetry-style field names and are
//! written as JSON Lines to `telemetry.jsonl` next to `config.toml`. The file
//! is for the local user to debug and profile. Turn it off with
//! `bulker-rs config set telemetry false` or `BULKER_TELEMETRY=0`.

use crate::config::{self, Config};
use std::cell::RefCell;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const DEFAULT_MAX_BYTES: u64 = 5 * 1024 * 1024;

thread_local! {
    static SPAN_STACK: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

struct State {
    enabled: bool,
    path: PathBuf,
    max_bytes: u64,
    trace_id: String,
    seed: u64,
    next_id: AtomicU64,
}

static STATE: OnceLock<State> = OnceLock::new();

fn now_unix_ns() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn state() -> &'static State {
    STATE.get_or_init(|| {
        let cfg = Config::load().0;
        let enabled = match std::env::var("BULKER_TELEMETRY") {
            Ok(v) => matches!(
                v.trim().to_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            ),
            Err(_) => cfg.telemetry,
        };
        let max_bytes = if cfg.telemetry_max_bytes == 0 {
            DEFAULT_MAX_BYTES
        } else {
            cfg.telemetry_max_bytes
        };
        let seed = (now_unix_ns() as u64) ^ ((std::process::id() as u64) << 32);
        let trace_id = format!(
            "{:016x}{:016x}",
            splitmix64(seed ^ 0x1111_1111),
            splitmix64(seed ^ 0x2222_2222)
        );
        State {
            enabled,
            path: config::telemetry_path(),
            max_bytes,
            trace_id,
            seed,
            next_id: AtomicU64::new(1),
        }
    })
}

fn next_id(st: &State) -> String {
    let n = st.next_id.fetch_add(1, Ordering::Relaxed);
    format!("{:016x}", splitmix64(st.seed ^ n))
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn attrs_json(attrs: &[(&str, &str)]) -> String {
    let mut out = String::from("{");
    for (i, (k, v)) in attrs.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('"');
        out.push_str(&esc(k));
        out.push_str("\":\"");
        out.push_str(&esc(v));
        out.push('"');
    }
    out.push('}');
    out
}

fn write_line(st: &State, line: &str) {
    if !st.enabled {
        return;
    }
    if let Some(parent) = st.path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(meta) = fs::metadata(&st.path) {
        if meta.len() >= st.max_bytes {
            let mut backup = st.path.clone().into_os_string();
            backup.push(".1");
            let backup = PathBuf::from(backup);
            let _ = fs::remove_file(&backup);
            let _ = fs::rename(&st.path, &backup);
        }
    }
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let _ = opts.open(&st.path).and_then(|mut f| {
        f.write_all(line.as_bytes())
            .and_then(|_| f.write_all(b"\n"))
    });
}

/// One timed operation. Finishing drops the span and records its parent.
pub struct Span {
    name: String,
    start: Instant,
    start_ns: u128,
    trace_id: String,
    span_id: String,
    parent: Option<String>,
    attrs: Vec<(String, String)>,
    finished: bool,
}

impl Span {
    pub fn new(name: &str) -> Self {
        let st = state();
        let span_id = next_id(st);
        let parent = SPAN_STACK.with(|s| s.borrow().last().cloned());
        SPAN_STACK.with(|s| s.borrow_mut().push(span_id.clone()));
        Self {
            name: name.to_string(),
            start: Instant::now(),
            start_ns: now_unix_ns(),
            trace_id: st.trace_id.clone(),
            span_id,
            parent,
            attrs: Vec::new(),
            finished: false,
        }
    }

    pub fn attr(mut self, key: &str, value: impl Into<String>) -> Self {
        self.attrs.push((key.to_string(), value.into()));
        self
    }

    pub fn finish(mut self, status: &str) {
        self.emit(status);
        self.finished = true;
    }

    fn emit(&self, status: &str) {
        if self.finished {
            return;
        }
        let st = state();
        SPAN_STACK.with(|s| {
            let mut stack = s.borrow_mut();
            if let Some(pos) = stack.iter().rposition(|id| id == &self.span_id) {
                stack.remove(pos);
            }
        });
        let end_ns = now_unix_ns();
        let duration_ms = self.start.elapsed().as_secs_f64() * 1000.0;
        let pairs: Vec<(&str, &str)> = self
            .attrs
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let parent = match &self.parent {
            Some(p) => format!("\"{p}\""),
            None => "null".to_string(),
        };
        let line = format!(
            "{{\"kind\":\"span\",\"trace_id\":\"{}\",\"span_id\":\"{}\",\"parent_span_id\":{},\"name\":\"{}\",\"start_time_unix_nano\":{},\"end_time_unix_nano\":{},\"duration_ms\":{:.3},\"status\":\"{}\",\"attributes\":{}}}",
            self.trace_id,
            self.span_id,
            parent,
            esc(&self.name),
            self.start_ns,
            end_ns,
            duration_ms,
            esc(status),
            attrs_json(&pairs)
        );
        write_line(st, &line);
    }
}

impl Drop for Span {
    fn drop(&mut self) {
        if !self.finished {
            self.emit("unfinished");
        }
    }
}

/// Append a local log record. Do not pass cookies, tokens, or full URLs.
pub fn log(severity: &str, message: &str, attrs: &[(&str, &str)]) {
    let st = state();
    if !st.enabled {
        return;
    }
    let span_id = SPAN_STACK.with(|s| s.borrow().last().cloned());
    let span = match span_id {
        Some(id) => format!("\"{id}\""),
        None => "null".to_string(),
    };
    let line = format!(
        "{{\"kind\":\"log\",\"time_unix_nano\":{},\"trace_id\":\"{}\",\"span_id\":{},\"severity\":\"{}\",\"message\":\"{}\",\"attributes\":{}}}",
        now_unix_ns(),
        st.trace_id,
        span,
        esc(severity),
        esc(message),
        attrs_json(attrs)
    );
    write_line(st, &line);
}

/// Append a local metric record.
pub fn metric(name: &str, value: f64, unit: &str, attrs: &[(&str, &str)]) {
    let st = state();
    if !st.enabled {
        return;
    }
    let span_id = SPAN_STACK.with(|s| s.borrow().last().cloned());
    let span = match span_id {
        Some(id) => format!("\"{id}\""),
        None => "null".to_string(),
    };
    let line = format!(
        "{{\"kind\":\"metric\",\"time_unix_nano\":{},\"trace_id\":\"{}\",\"span_id\":{},\"name\":\"{}\",\"value\":{},\"unit\":\"{}\",\"attributes\":{}}}",
        now_unix_ns(),
        st.trace_id,
        span,
        esc(name),
        value,
        esc(unit),
        attrs_json(attrs)
    );
    write_line(st, &line);
}

pub fn path() -> PathBuf {
    state().path.clone()
}

pub fn tail(n: usize) -> Vec<String> {
    let text = fs::read_to_string(&state().path).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(n);
    lines[start..].iter().map(|s| (*s).to_string()).collect()
}

pub fn clear() -> Result<(), String> {
    let st = state();
    for p in [st.path.clone(), {
        let mut backup = st.path.clone().into_os_string();
        backup.push(".1");
        PathBuf::from(backup)
    }] {
        if p.exists() {
            fs::remove_file(&p).map_err(|e| format!("cannot remove {}: {e}", p.display()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_json_strings() {
        assert_eq!(esc("a\"b\\c\nd"), "a\\\"b\\\\c\\nd");
    }
}
