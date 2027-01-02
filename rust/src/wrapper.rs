//! wrapper-v2 control. wrapper-v2 is the local Docker service that gives
//! gamdl FairPlay/Temari contexts for Apple Music lossless (ALAC).
//! Its HTTP API has no auth, so only loopback endpoints are allowed.

use crate::config::{self, Config};
use crate::util;
use std::io::{IsTerminal, Read, Write};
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

struct HttpReply {
    status: u16,
    body: String,
}

fn parse_http_response(raw: &str) -> Option<HttpReply> {
    let status = raw
        .lines()
        .next()?
        .split_whitespace()
        .nth(1)?
        .parse::<u16>()
        .ok()?;
    let body = raw.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
    Some(HttpReply { status, body })
}

fn http_request(
    url: &str,
    method: &str,
    path: &str,
    body: Option<&str>,
    timeout: Duration,
) -> Option<HttpReply> {
    let (host, port) = host_port(url)?;
    let mut stream = connect(&host, port, Duration::from_millis(1200))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let mut request =
        format!("{method} {path} HTTP/1.0\r\nHost: {host}:{port}\r\nConnection: close\r\n");
    if let Some(b) = body {
        request.push_str("Content-Type: application/json\r\n");
        request.push_str(&format!("Content-Length: {}\r\n", b.len()));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).ok()?;
    if let Some(b) = body {
        stream.write_all(b.as_bytes()).ok()?;
    }
    let mut raw = String::new();
    let mut buf = [0u8; 4096];
    loop {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                raw.push_str(&String::from_utf8_lossy(&buf[..n]));
                if raw.len() > 65_536 {
                    break;
                }
            }
        }
    }
    parse_http_response(&raw)
}

fn http_get(url: &str, path: &str) -> Option<String> {
    http_request(url, "GET", path, None, Duration::from_millis(1200)).map(|r| r.body)
}

fn json_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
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

fn describe_api_error(body: &str) -> String {
    let code = json_string_field(body, "code").unwrap_or_else(|| "request_failed".into());
    let reason = match code.as_str() {
        "worker_busy" => {
            "wrapper worker is busy; a login or 2FA challenge is already running. Finish it or wait."
        }
        "authentication_failed" => {
            "wrapper-v2 could not finish Apple login. Check the wrapper log for `session.auth_diagnostic` (`unhandled_dialog` means Apple showed a dialog the wrapper does not handle). The Apple ID, password, or 2FA code may also be wrong."
        }
        "invalid_auth_code" => "The 2FA code must be exactly 6 digits.",
        "invalid_challenge" | "no_pending_challenge" | "challenge_expired" => {
            "The 2FA challenge is missing or expired. Run `bulker-rs wrapper auth` again."
        }
        "invalid_params" | "invalid_json" => "wrapper rejected the login fields.",
        "session_expired" | "authentication_required" | "not_authenticated" => {
            "The Apple session expired. Run `bulker-rs wrapper auth` again."
        }
        "already_authenticated" => "The Apple session is already authenticated.",
        "worker_timeout" | "worker_unavailable" | "login_worker_closed" => {
            "wrapper-v2 worker stopped or timed out. Check the wrapper log and run `bulker-rs wrapper auth` again."
        }
        _ => "wrapper-v2 request failed.",
    };
    format!("{reason} ({code})")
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
        if pending_challenge_id(&url).is_some() {
            // While a challenge is pending the single native worker is
            // blocked waiting for the code, so /session replies worker_busy.
            println!("  [WARN] Apple session: 2FA login pending — run `bulker-rs wrapper auth` and enter the 6-digit code");
        } else {
            match session_state(&url) {
                Some(s) if s == "logged_out" => {
                    println!("  [WARN] Apple session: logged_out — run `bulker-rs login apple` (or `bulker-rs wrapper auth`) and sign in through the wrapper (needed for ALAC)")
                }
                Some(s) => println!("  [PASS] Apple session: {s}"),
                None => println!("  Apple session: unknown (no /session response)"),
            }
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

/// Challenge id of a login already in progress (2FA waiting), if any.
/// While one is pending, `/session` replies `worker_busy`, so callers
/// must check this before reading the session state.
pub fn pending_challenge_id(url: &str) -> Option<String> {
    let reply = http_request(
        url,
        "GET",
        "/session/challenge",
        None,
        Duration::from_millis(1500),
    )?;
    if reply.status == 202 {
        json_string_field(&reply.body, "challenge_id")
    } else {
        None
    }
}

/// Outcome of `POST /session/login`: signed in, or Apple wants a 2FA code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoginOutcome {
    Authenticated,
    Challenge(String),
}

/// Outcome of `POST /session/challenge`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChallengeOutcome {
    Authenticated,
    NextChallenge(String),
    /// Wrong/expired code shape: same challenge, the caller may retry.
    Retry(String),
}

fn login_outcome_from(status: u16, body: &str) -> Result<LoginOutcome, String> {
    match status {
        200 => Ok(LoginOutcome::Authenticated),
        202 => json_string_field(body, "challenge_id")
            .map(LoginOutcome::Challenge)
            .ok_or_else(|| "wrapper-v2 asked for 2FA but sent no challenge id.".to_string()),
        _ => Err(describe_api_error(body)),
    }
}

fn challenge_outcome_from(status: u16, body: &str) -> Result<ChallengeOutcome, String> {
    match status {
        200 => Ok(ChallengeOutcome::Authenticated),
        202 => json_string_field(body, "challenge_id")
            .map(ChallengeOutcome::NextChallenge)
            .ok_or_else(|| {
                "wrapper-v2 asked for another 2FA code but sent no challenge id.".to_string()
            }),
        400 if json_string_field(body, "code").as_deref() == Some("invalid_auth_code") => {
            Ok(ChallengeOutcome::Retry(describe_api_error(body)))
        }
        _ => Err(describe_api_error(body)),
    }
}

/// Sign in to wrapper-v2 with an Apple ID. The password is only sent to
/// the loopback wrapper and is never stored by Bulker.
pub fn login_with_credentials(
    url: &str,
    username: &str,
    password: &str,
) -> Result<LoginOutcome, String> {
    let body = format!(
        "{{\"username\":\"{}\",\"password\":\"{}\"}}",
        json_escape(username),
        json_escape(password)
    );
    let reply = http_request(
        url,
        "POST",
        "/session/login",
        Some(&body),
        Duration::from_secs(30),
    )
    .ok_or_else(|| format!("wrapper-v2 did not answer at {url}."))?;
    let mut outcome = login_outcome_from(reply.status, &reply.body);
    // A stale 2FA challenge from an earlier attempt keeps the single worker
    // busy (`worker_busy`). Cancel it and retry once so a fresh code is sent.
    if matches!(&outcome, Err(e) if e.contains("worker_busy")) {
        if let Some(id) = pending_challenge_id(url) {
            cancel_challenge(url, &id);
            let reply = http_request(
                url,
                "POST",
                "/session/login",
                Some(&body),
                Duration::from_secs(30),
            )
            .ok_or_else(|| format!("wrapper-v2 did not answer at {url}."))?;
            outcome = login_outcome_from(reply.status, &reply.body);
        }
    }
    drop(body);
    outcome
}

/// Submit a 6-digit 2FA code for a pending challenge.
pub fn submit_challenge_code(
    url: &str,
    challenge_id: &str,
    code: &str,
) -> Result<ChallengeOutcome, String> {
    let body = format!(
        "{{\"challenge_id\":\"{}\",\"code\":\"{}\"}}",
        json_escape(challenge_id),
        json_escape(code)
    );
    let reply = http_request(
        url,
        "POST",
        "/session/challenge",
        Some(&body),
        Duration::from_secs(90),
    )
    .ok_or_else(|| "wrapper-v2 did not answer while submitting 2FA.".to_string())?;
    challenge_outcome_from(reply.status, &reply.body)
}

/// Cancel a pending challenge (empty code), as the old CLI prompt did.
pub fn cancel_challenge(url: &str, challenge_id: &str) {
    let body = format!(
        "{{\"challenge_id\":\"{}\",\"code\":\"\"}}",
        json_escape(challenge_id)
    );
    let _ = http_request(
        url,
        "POST",
        "/session/challenge",
        Some(&body),
        Duration::from_secs(30),
    );
}

fn complete_challenge(url: &str, initial_id: &str) -> i32 {
    let mut challenge_id = initial_id.to_string();
    println!("Apple 2FA challenge is pending.");
    loop {
        let code = util::read_line("6-digit 2FA code (empty cancels): ").unwrap_or_default();
        let code = code.trim();
        if code.is_empty() {
            cancel_challenge(url, &challenge_id);
            println!("Login cancelled.");
            return 1;
        }
        if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
            println!("Enter exactly 6 digits.");
            continue;
        }
        match submit_challenge_code(url, &challenge_id, code) {
            Ok(ChallengeOutcome::Authenticated) => {
                println!("[PASS] Apple session: authenticated");
                return 0;
            }
            Ok(ChallengeOutcome::NextChallenge(next)) => {
                println!("Apple asked for another 2FA code.");
                challenge_id = next;
            }
            Ok(ChallengeOutcome::Retry(msg)) => eprintln!("{msg}"),
            Err(e) => {
                eprintln!("Login failed: {e}");
                return 1;
            }
        }
    }
}

fn relogin(cfg: &Config) -> i32 {
    let url = endpoint_url(cfg);
    if !tcp_up(&url) {
        eprintln!(
            "wrapper-v2 is not reachable at {url}. Start it with `bulker-rs wrapper start` first."
        );
        return 1;
    }
    if !std::io::stdin().is_terminal() {
        eprintln!("wrapper auth needs an interactive terminal for the Apple ID and 2FA prompt.");
        return 1;
    }
    if let Some(id) = pending_challenge_id(&url) {
        println!("Finishing the pending wrapper-v2 login.");
        return complete_challenge(&url, &id);
    }
    match session_state(&url).as_deref() {
        Some("authenticated") => {
            if !util::ask_yes("Apple session is authenticated. Start a new login?") {
                println!("[PASS] Apple session: authenticated");
                return 0;
            }
        }
        Some("logged_out") | None => {}
        Some(other) => println!("Apple session: {other}"),
    }
    let username = match util::read_line("Apple ID email: ") {
        Some(v) if !v.trim().is_empty() => v.trim().to_string(),
        _ => {
            eprintln!("Cancelled.");
            return 1;
        }
    };
    let password = match util::read_secret("Apple ID password: ") {
        Some(v) if !v.is_empty() => v,
        _ => {
            eprintln!("Cancelled.");
            return 1;
        }
    };
    println!("Signing in through wrapper-v2. The password is not saved by Bulker.");
    let outcome = login_with_credentials(&url, &username, &password);
    drop(password);
    match outcome {
        Ok(LoginOutcome::Authenticated) => {
            println!("[PASS] Apple session: authenticated");
            println!("gamdl can now use wrapper-v2 for Apple Music ALAC.");
            0
        }
        Ok(LoginOutcome::Challenge(id)) => complete_challenge(&url, &id),
        Err(e) => {
            eprintln!("Login failed: {e}");
            1
        }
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
        "restart" => {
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
                "restart".to_string(),
            ];
            if util::run_inherit("docker", &args).is_err() {
                eprintln!("docker compose restart failed");
                return 1;
            }
            let url = endpoint_url(cfg);
            for _ in 0..20 {
                if tcp_up(&url) {
                    println!("wrapper-v2 restarted and reachable at {url}");
                    return 0;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            eprintln!("wrapper-v2 restarted but {url} is not answering yet. Check logs.");
            1
        }
        "auth" | "login" | "relogin" => relogin(cfg),
        "-h" | "--help" | "help" => {
            println!("usage: bulker-rs wrapper [status|start|stop|restart|logs|auth]");
            println!(
                "  auth (aliases: login, relogin)  Apple ID + 2FA JSON login through wrapper-v2"
            );
            0
        }
        other => {
            eprintln!("unknown wrapper action '{other}' (status|start|stop|restart|logs|auth)");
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

    #[test]
    fn escapes_login_json() {
        assert_eq!(json_escape("a\"b\\c\n"), "a\\\"b\\\\c\\n");
    }

    #[test]
    fn parses_wrapper_http_status_and_error() {
        let raw = "HTTP/1.1 202 Accepted\r\nContent-Type: application/json\r\n\r\n{\"challenge_id\":\"1\",\"kind\":\"two_factor\",\"status\":\"challenge\"}";
        let reply = parse_http_response(raw).unwrap();
        assert_eq!(reply.status, 202);
        assert_eq!(
            json_string_field(&reply.body, "challenge_id").as_deref(),
            Some("1")
        );
        let err = describe_api_error(r#"{"error":{"code":"worker_busy"}}"#);
        assert!(err.contains("worker_busy"));
    }

    #[test]
    fn maps_login_and_challenge_outcomes() {
        assert_eq!(
            login_outcome_from(200, "{}").unwrap(),
            LoginOutcome::Authenticated
        );
        assert_eq!(
            login_outcome_from(202, r#"{"challenge_id":"7"}"#).unwrap(),
            LoginOutcome::Challenge("7".into())
        );
        assert!(login_outcome_from(202, "{}").is_err());
        assert!(
            login_outcome_from(401, r#"{"error":{"code":"worker_busy"}}"#)
                .unwrap_err()
                .contains("worker_busy")
        );
        assert_eq!(
            challenge_outcome_from(200, "{}").unwrap(),
            ChallengeOutcome::Authenticated
        );
        assert_eq!(
            challenge_outcome_from(202, r#"{"challenge_id":"8"}"#).unwrap(),
            ChallengeOutcome::NextChallenge("8".into())
        );
        match challenge_outcome_from(400, r#"{"error":{"code":"invalid_auth_code"}}"#).unwrap() {
            ChallengeOutcome::Retry(m) => assert!(m.contains("invalid_auth_code"), "{m}"),
            other => panic!("expected Retry, got {other:?}"),
        }
        assert!(challenge_outcome_from(400, r#"{"error":{"code":"worker_busy"}}"#).is_err());
    }

    #[test]
    fn parses_repeated_challenge_and_auth_failure() {
        let raw = "HTTP/1.1 202 Accepted\r\nContent-Type: application/json\r\n\r\n{\"status\":\"challenge\",\"kind\":\"two_factor\",\"challenge_id\":\"2\"}";
        let reply = parse_http_response(raw).unwrap();
        assert_eq!(reply.status, 202);
        assert_eq!(
            json_string_field(&reply.body, "challenge_id").as_deref(),
            Some("2")
        );
        let err = describe_api_error(
            r#"{"error":{"code":"authentication_failed","restart_required":false,"retryable":false}}"#,
        );
        assert!(err.contains("authentication_failed"));
        assert!(err.contains("unhandled_dialog"));
    }
}
