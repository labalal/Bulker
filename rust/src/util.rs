//! Small shared helpers. No shell, no third-party process wrappers.

use crate::telemetry;
use std::ffi::OsStr;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// True when `prog` is executable on PATH. Handles Windows extensions.
pub fn which(prog: &str) -> bool {
    find_bin(prog).is_some()
}

pub fn find_bin(prog: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into())
            .split(';')
            .filter(|s| !s.is_empty())
            .map(|s| s.to_lowercase())
            .collect()
    } else {
        vec![String::new()]
    };
    for dir in std::env::split_paths(&path) {
        for ext in &exts {
            let mut name = prog.to_string();
            if !ext.is_empty() && !name.to_lowercase().ends_with(ext) {
                name.push_str(ext);
            }
            let p = dir.join(&name);
            if is_executable(&p) {
                return Some(p);
            }
        }
    }
    None
}

fn is_executable(p: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(p) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub fn read_line(prompt: &str) -> Option<String> {
    print!("{prompt}");
    let _ = std::io::stdout().flush();
    let mut s = String::new();
    match std::io::stdin().lock().read_line(&mut s) {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(s.trim().to_string()),
    }
}

/// Read a secret without echoing it on Unix terminals. The value is never logged.
pub fn read_secret(prompt: &str) -> Option<String> {
    #[cfg(unix)]
    {
        use std::io::IsTerminal;
        if std::io::stdin().is_terminal() && which("stty") {
            let _ = Command::new("stty").arg("-echo").status();
            print!("{prompt}");
            let _ = std::io::stdout().flush();
            let mut s = String::new();
            let read = std::io::stdin().lock().read_line(&mut s);
            let _ = Command::new("stty").arg("echo").status();
            println!();
            return match read {
                Ok(0) | Err(_) => None,
                Ok(_) => Some(s.trim_end_matches(['\r', '\n']).to_string()),
            };
        }
    }
    read_line(prompt)
}

pub fn ask_yes(prompt: &str) -> bool {
    matches!(
        read_line(&format!("{prompt} [y/N] ")).as_deref(),
        Some("y" | "Y" | "yes" | "YES")
    )
}

pub fn valid_url(u: &str) -> bool {
    !u.starts_with('-') && u.contains("://") && u.bytes().all(|b| b >= 0x20 && b != 0x7f)
}

pub fn is_audio(p: &Path) -> bool {
    const EXTS: &[&str] = &[
        "m4a", "aac", "alac", "flac", "opus", "mp3", "ogg", "wav", "aiff", "mka", "wv", "ape",
        "tta", "thd", "mlp",
    ];
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTS.iter().any(|a| a.eq_ignore_ascii_case(e)))
}

/// All audio files under `dir`, sorted.
pub fn collect_audio(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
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

/// Run a command with inherited stdio and record one local telemetry span.
/// The span stores only the program name and argument count, never arguments.
pub fn run_inherit(prog: &str, args: &[String]) -> Result<(), String> {
    let span = telemetry::Span::new("process.exec")
        .attr("program", prog)
        .attr("args.count", args.len().to_string());
    match Command::new(prog).args(args).status() {
        Ok(status) if status.success() => {
            span.finish("ok");
            Ok(())
        }
        Ok(status) => {
            let msg = format!("{prog} failed ({status})");
            telemetry::log("error", &msg, &[("program", prog)]);
            span.finish("error");
            Err(msg)
        }
        Err(e) => {
            let msg = format!("cannot start {prog}: {e}");
            telemetry::log("error", &msg, &[("program", prog)]);
            span.finish("error");
            Err(msg)
        }
    }
}

/// Run a command and capture stdout/stderr, with one local telemetry span.
pub fn run_output<S: AsRef<OsStr>>(prog: &str, args: &[S]) -> Result<Output, String> {
    let span = telemetry::Span::new("process.exec")
        .attr("program", prog)
        .attr("args.count", args.len().to_string());
    match Command::new(prog).args(args).output() {
        Ok(out) => {
            span.finish(if out.status.success() { "ok" } else { "error" });
            Ok(out)
        }
        Err(e) => {
            let msg = format!("cannot start {prog}: {e}");
            telemetry::log("error", &msg, &[("program", prog)]);
            span.finish("error");
            Err(msg)
        }
    }
}

/// Single-quote a value for a POSIX shell (used only inside `adb shell`).
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}
