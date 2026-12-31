//! wrapper-v2 control. wrapper-v2 is the local Docker service that gives
//! gamdl FairPlay/Temari contexts for Apple Music lossless (ALAC).
//! Its HTTP API has no auth, so only loopback endpoints are allowed.

use crate::config::{self, Config};
use crate::util;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::time::Duration;

const COMPOSE_FILES: &[&str] = &[
    "compose.yaml",
    "compose.yml",
    "docker-compose.yaml",
    "docker-compose.yml",
];

pub fn endpoint_url(cfg: &Config) -> String {
    let gamdl = std::fs::read_to_string(config::gamdl_config_path()).unwrap_or_default();
    let from_gamdl = config::yaml_value(&gamdl, &["wrapper_url", "wrapper-url"]);
    let raw = if !cfg.wrapper_url.trim().is_empty() {
        cfg.wrapper_url.trim().to_string()
    } else if let Some(v) = from_gamdl {
        v
    } else {
        config::DEFAULT_WRAPPER_URL.to_string()
    };
    normalize_url(&raw)
}

fn normalize_url(raw: &str) -> String {
    let raw = raw.trim().trim_end_matches('/');
    if raw.contains("://") {
        raw.to_string()
    } else {
        format!("http://{raw}")
    }
}

/// Parse `http://host:port/path` into (host, port).
pub fn host_port(url: &str) -> Option<(String, u16)> {
    let v = url.trim().trim_matches(['"', '\'']);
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

pub fn is_loopback(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

fn connect(host: &str, port: u16, timeout: Duration) -> Option<TcpStream> {
    let addrs = (host, port).to_socket_addrs().ok()?;
    for addr in addrs {
        if let Ok(stream) = TcpStream::connect_timeout(&addr, timeout) {
            return Some(stream);
        }
    }
    None
}

pub fn tcp_up(url: &str) -> bool {
    let Some((host, port)) = host_port(url) else {
        return false;
    };
    connect(&host, port, Duration::from_millis(800)).is_some()
}

fn http_get(url: &str, path: &str) -> Option<String> {
    let (host, port) = host_port(url)?;
    let mut stream = connect(&host, port, Duration::from_millis(800))?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1200)));
    let request =
        format!("GET {path} HTTP/1.0\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).ok()?;
    let mut raw = String::new();
    let mut buf = [0u8; 4096];
    loop {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                raw.push_str(&String::from_utf8_lossy(&buf[..n]));
                if raw.len() > 32_768 {
                    break;
                }
            }
        }
    }
    let body = raw.split("\r\n\r\n").nth(1).unwrap_or(&raw);
    Some(body.to_string())
}

fn json_string_field(body: &str, field: &str) -> Option<String> {
    let needle = format!("\"{field}\"");
    let start = body.find(&needle)? + needle.len();
    let after = &body[start..];
    let colon = after.find(':')?;
    let rest = after[colon + 1..].trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// Returns the wrapper's Apple session state (`logged_in`, `logged_out`, …).
pub fn session_state(url: &str) -> Option<String> {
    let body = http_get(url, "/session")?;
    json_string_field(&body, "state")
}

fn compose_file(cfg: &Config) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(dir) = std::env::var_os("BULKER_WRAPPER_DIR") {
        candidates.push(config::expand_path(&dir.to_string_lossy()));
    }
    if let Some(dir) = cfg.wrapper_dir.as_ref().filter(|d| !d.trim().is_empty()) {
        candidates.push(config::expand_path(dir));
    }
    let home = config::home_dir();
    for name in ["wrapper-v2", "wrapper"] {
        candidates.push(home.join(name));
        candidates.push(home.join("Projects").join(name));
    }
    for dir in candidates {
        if dir.is_file() {
            return Some(dir);
        }
        for f in COMPOSE_FILES {
            let p = dir.join(f);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn docker_containers() -> Vec<String> {
    if !util::which("docker") {
        return Vec::new();
    }
    let out = util::run_output(
        "docker",
        &[
            "ps",
            "-a",
            "--filter",
            "name=wrapper",
            "--format",
            "{{.Names}}\t{{.Status}}",
        ],
    );
    match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

pub fn print_status(cfg: &Config) {
    let url = endpoint_url(cfg);
    let up = tcp_up(&url);
    println!("wrapper-v2 endpoint: {url}");
    println!(
        "  port: {}",
        if up {
            "[PASS] reachable"
        } else {
            "[WARN] not reachable"
        }
    );
    if let Some((host, _)) = host_port(&url) {
        if !is_loopback(&host) {
            println!("  [WARN] {host} is not loopback — the wrapper API has no auth. Keep it on 127.0.0.1.");
        }
    }
    if up {
        match session_state(&url) {
            Some(s) if s == "logged_out" => {
                println!("  [WARN] Apple session: logged_out — run `gamdl auth` and sign in through the wrapper (needed for ALAC)")
            }
            Some(s) => println!("  [PASS] Apple session: {s}"),
            None => println!("  Apple session: unknown (no /session response)"),
        }
    }
    let containers = docker_containers();
    if containers.is_empty() {
        if !util::which("docker") {
            println!("  docker: not installed (only needed for Apple ALAC)");
        } else {
            println!("  docker: no wrapper container found");
        }
    } else {
        for c in containers {
            println!("  container: {c}");
        }
    }
    if let Some(f) = compose_file(cfg) {
        println!("  compose: {}", f.display());
    }
}

pub fn run(args: &[String], cfg: &Config) -> i32 {
    let action = args.first().map(String::as_str).unwrap_or("status");
    match action {
        "status" => {
            print_status(cfg);
            0
        }
        "start" => {
            let Some(file) = compose_file(cfg) else {
                eprintln!(
                    "wrapper-v2 compose file not found. Set wrapper_dir or BULKER_WRAPPER_DIR."
                );
                return 1;
            };
            let args = vec![
                "compose".to_string(),
                "-f".to_string(),
                file.to_string_lossy().into_owned(),
                "up".to_string(),
                "-d".to_string(),
            ];
            if util::run_inherit("docker", &args).is_err() {
                eprintln!("docker compose up failed");
                return 1;
            }
            let url = endpoint_url(cfg);
            for _ in 0..20 {
                if tcp_up(&url) {
                    println!("wrapper-v2 is reachable at {url}");
                    return 0;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            eprintln!("wrapper-v2 started but {url} is not answering yet. Check logs.");
            1
        }
        "stop" => {
            // Never `down -v`: the named volume holds the Apple session.
            let Some(file) = compose_file(cfg) else {
                eprintln!(
                    "wrapper-v2 compose file not found. Set wrapper_dir or BULKER_WRAPPER_DIR."
                );
                return 1;
            };
            let args = vec![
                "compose".to_string(),
                "-f".to_string(),
                file.to_string_lossy().into_owned(),
                "stop".to_string(),
            ];
            if util::run_inherit("docker", &args).is_ok() {
                0
            } else {
                1
            }
        }
        "logs" => {
            let Some(file) = compose_file(cfg) else {
                eprintln!("wrapper-v2 compose file not found.");
                return 1;
            };
            let args = vec![
                "compose".to_string(),
                "-f".to_string(),
                file.to_string_lossy().into_owned(),
                "logs".to_string(),
                "--tail".to_string(),
                "100".to_string(),
            ];
            if util::run_inherit("docker", &args).is_ok() {
                0
            } else {
                1
            }
        }
        "-h" | "--help" | "help" => {
            println!("usage: bulker-rs wrapper [status|start|stop|logs]");
            0
        }
        other => {
            eprintln!("unknown wrapper action '{other}' (status|start|stop|logs)");
            2
        }
    }
}

pub fn gamdl_config_text() -> String {
    std::fs::read_to_string(config::gamdl_config_path()).unwrap_or_default()
}

pub fn gamdl_token_or_wrapper_configured() -> bool {
    let text = gamdl_config_text();
    config::yaml_value(
        &text,
        &[
            "media_user_token",
            "media-user-token",
            "cookies_path",
            "wrapper_url",
            "wrapper-url",
        ],
    )
    .is_some()
}

pub fn wrapper_url_in_gamdl() -> bool {
    config::yaml_value(&gamdl_config_text(), &["wrapper_url", "wrapper-url"]).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_host_port() {
        assert_eq!(
            host_port("http://127.0.0.1:8080"),
            Some(("127.0.0.1".into(), 8080))
        );
        assert_eq!(host_port("localhost"), Some(("localhost".into(), 80)));
        assert_eq!(
            host_port("https://[::1]:9443/x"),
            Some(("::1".into(), 9443))
        );
        assert_eq!(host_port(""), None);
    }

    #[test]
    fn reads_json_state() {
        let body = r#"{"status":"ok","state":"logged_in","storefront":"US"}"#;
        assert_eq!(
            json_string_field(body, "state").as_deref(),
            Some("logged_in")
        );
    }
}
