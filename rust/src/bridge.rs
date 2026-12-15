//! Local browser bridge: the Bulker userscript (extensions/) talks to this
//! binary on 127.0.0.1:<port> so it can hand over the two auth artifacts that
//! used to be manual exports:
//!   POST /cookies      YouTube session cookies  -> cookies.txt (Netscape)
//!   POST /apple-token  Apple media-user-token   -> ~/.gamdl/config.yml
//!   GET  /health       liveness probe
//! Every response names the part that handled it; failures return
//! {"ok":false,"part":"...","error":"..."} so the extension toast can show it.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;

pub const DEFAULT_PORT: u16 = 37645;
const MAX_BODY: usize = 1_048_576;

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// One cookie as sent by the extension -> one Netscape cookies.txt line.
/// Returns Err(part-specific message) for cookies we must not write.
fn netscape_line(c: &serde_json::Value) -> Result<String, String> {
    let s = |k: &str| c.get(k).and_then(|v| v.as_str()).unwrap_or("");
    let (name, value, domain) = (s("name"), s("value"), s("domain"));
    if name.is_empty() || domain.is_empty() {
        return Err("cookie without name/domain".into());
    }
    if !(domain.ends_with("youtube.com") || domain.ends_with("google.com")) {
        return Err(format!("refusing non-YouTube cookie domain '{domain}'"));
    }
    let host_only = !domain.starts_with('.');
    let path = if s("path").is_empty() { "/" } else { s("path") };
    let secure = c.get("secure").and_then(|v| v.as_bool()).unwrap_or(false);
    let http_only = c.get("httpOnly").and_then(|v| v.as_bool()).unwrap_or(false);
    let expiry = c
        .get("expirationDate")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let prefix = if http_only { "#HttpOnly_" } else { "" };
    let up = |b: bool| if b { "TRUE" } else { "FALSE" };
    Ok(format!(
        "{prefix}{domain}\t{}\t{path}\t{}\t{expiry}\t{name}\t{value}\n",
        up(!host_only),
        up(secure)
    ))
}

fn cookies_to_netscape(body: &serde_json::Value) -> Result<String, String> {
    let list = body
        .get("cookies")
        .and_then(|v| v.as_array())
        .ok_or("payload must contain a cookies array")?;
    if list.is_empty() {
        return Err(
            "cookies array is empty — are you signed in to YouTube Music in this browser profile?"
                .into(),
        );
    }
    let mut out = String::from("# Netscape HTTP Cookie File\n# written by bulker-bridge\n");
    for c in list {
        out.push_str(&netscape_line(c)?);
    }
    Ok(out)
}

/// Insert/replace media_user_token in gamdl's YAML without touching anything else.
fn gamdl_config_with_token(config_text: &str, token: &str) -> String {
    if let Some(pos) = config_text
        .lines()
        .position(|l| l.trim_start().starts_with("media_user_token:"))
    {
        let lines: Vec<&str> = config_text.lines().collect();
        let indent: String = lines[pos].chars().take_while(|c| *c == ' ').collect();
        let mut out: Vec<String> = lines.iter().map(|s| s.to_string()).collect();
        out[pos] = format!("{indent}media_user_token: {token}");
        let mut joined = out.join("\n");
        joined.push('\n');
        return joined;
    }
    if let Some(pos) = config_text.lines().position(|l| l.trim() == "auth:") {
        let mut out: Vec<String> = config_text.lines().map(|s| s.to_string()).collect();
        out.insert(pos + 1, format!("  media_user_token: {token}"));
        let mut joined = out.join("\n");
        joined.push('\n');
        return joined;
    }
    format!("auth:\n  media_user_token: {token}\n")
}

/// DNS-rebinding / drive-by protection: only requests addressed to our own
/// loopback listener are served. The browser extension always connects to
/// `127.0.0.1:<port>`; browser JavaScript cannot forge the `Host` header,
/// so requiring it blocks malicious websites from POSTing forged
/// cookies/tokens to a bridge the user happens to be running.
fn host_ok(head: &str, port: u16) -> bool {
    let h1 = format!("127.0.0.1:{port}");
    let h2 = format!("localhost:{port}");
    head.lines().any(|l| {
        let Some((k, v)) = l.split_once(':') else {
            return false;
        };
        k.trim().eq_ignore_ascii_case("host") && (v.trim() == h1 || v.trim() == h2)
    })
}

fn respond(mut stream: std::net::TcpStream, status: u16, json: &str) {
    let body = json.as_bytes();
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn handle(method: &str, path: &str, body: &[u8]) -> (u16, serde_json::Value) {
    let err = |part: &str, msg: String| {
        (
            400,
            serde_json::json!({"ok": false, "part": part, "error": msg}),
        )
    };
    match (method, path) {
        // Friendly root: browsers/extensions inevitably probe `/` when the
        // user opens http://127.0.0.1:<port> by hand — answer 200 with how
        // the pairing flow works instead of an alarming error log.
        ("GET", "/") => (
            200,
            serde_json::json!({"ok": true, "part": "bridge", "service": "bulker-bridge",
                   "howto": "Install the Bulker browser extension, sign in to YouTube Music / Apple Music, then click Send cookies / Send Apple token.",
                   "endpoints": ["GET /health", "POST /cookies", "POST /apple-token"]}),
        ),
        // Browser favicon probe: 404, and the run loop suppresses its log.
        ("GET", "/favicon.ico") => (
            404,
            serde_json::json!({"ok": false, "part": "route", "error": "no favicon"}),
        ),
        ("GET", "/health") => (
            200,
            serde_json::json!({"ok": true, "part": "bridge", "service": "bulker-bridge"}),
        ),
        ("POST", "/cookies") => {
            let v: serde_json::Value = match serde_json::from_slice(body) {
                Ok(v) => v,
                Err(e) => return err("youtube-cookies", format!("invalid JSON payload: {e}")),
            };
            match cookies_to_netscape(&v) {
                Err(e) => err("youtube-cookies", e),
                Ok(text) => {
                    let dest = crate::config::try_config()
                        .map(|c| PathBuf::from(&c.cookies_file))
                        .unwrap_or_else(|| home_dir().join("cookies.txt"));
                    if let Some(parent) = dest.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    match std::fs::write(&dest, text) {
                        Ok(()) => {
                            let n = v["cookies"].as_array().map(|a| a.len()).unwrap_or(0);
                            println!(
                                "[bridge] youtube-cookies: wrote {n} cookies -> {}",
                                dest.display()
                            );
                            (
                                200,
                                serde_json::json!({"ok": true, "part": "youtube-cookies", "wrote": dest.display().to_string(), "count": n}),
                            )
                        }
                        Err(e) => err(
                            "youtube-cookies",
                            format!("cannot write {}: {e}", dest.display()),
                        ),
                    }
                }
            }
        }
        ("POST", "/apple-token") => {
            let v: serde_json::Value = match serde_json::from_slice(body) {
                Ok(v) => v,
                Err(e) => return err("apple-token", format!("invalid JSON payload: {e}")),
            };
            let token = v.get("token").and_then(|t| t.as_str()).unwrap_or("").trim();
            if token.is_empty() {
                return err(
                    "apple-token",
                    "empty token — sign in to music.apple.com in this browser profile, then try again".into(),
                );
            }
            let cfg = home_dir().join(".gamdl/config.yml");
            let existing = std::fs::read_to_string(&cfg).unwrap_or_default();
            let updated = gamdl_config_with_token(&existing, token);
            match std::fs::write(&cfg, updated) {
                Ok(()) => {
                    println!("[bridge] apple-token: updated {}", cfg.display());
                    (
                        200,
                        serde_json::json!({"ok": true, "part": "apple-token", "wrote": cfg.display().to_string()}),
                    )
                }
                Err(e) => err(
                    "apple-token",
                    format!("cannot write {}: {e}", cfg.display()),
                ),
            }
        }
        _ => err(
            "route",
            format!(
                "unknown route {method} {path} (try GET /health, POST /cookies, POST /apple-token)"
            ),
        ),
    }
}

pub fn run(args: &[String]) -> i32 {
    crate::config::init();
    let mut port = DEFAULT_PORT;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--port" => match it.next().and_then(|p| p.parse().ok()) {
                Some(p) => port = p,
                None => {
                    eprintln!("[bridge] ERROR part=cli: --port needs a number, e.g. --port {DEFAULT_PORT}");
                    return 2;
                }
            },
            "-h" | "--help" => {
                println!("usage: bulker-rs bridge [--port {DEFAULT_PORT}]  (127.0.0.1 only; Ctrl+C to stop)");
                return 0;
            }
            other => {
                eprintln!("[bridge] ERROR part=cli: unknown argument '{other}'");
                return 2;
            }
        }
    }
    let listener = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("[bridge] ERROR part=listen: cannot bind 127.0.0.1:{port}: {e} (is another bulker bridge already running?)");
            return 1;
        }
    };
    println!("[bridge] listening on http://127.0.0.1:{port} — use the Bulker browser extension, Ctrl+C to stop");
    for stream in listener.incoming() {
        let mut stream = match stream {
            Ok(s) => s,
            Err(e) => {
                eprintln!("[bridge] ERROR part=listen: accept failed: {e}");
                continue;
            }
        };
        let mut buf = Vec::new();
        let mut chunk = [0u8; 8192];
        let header_end;
        loop {
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        header_end = p + 4;
                        break;
                    }
                    if buf.len() > MAX_BODY {
                        break;
                    }
                }
            }
        }
        let Some(he) = buf.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4) else {
            respond(
                stream,
                400,
                "{\"ok\":false,\"part\":\"http\",\"error\":\"malformed request\"}",
            );
            continue;
        };
        let head = String::from_utf8_lossy(&buf[..he]).to_string();
        if !host_ok(&head, port) {
            respond(
                stream,
                403,
                "{\"ok\":false,\"part\":\"http\",\"error\":\"bad host header\"}",
            );
            continue;
        }
        let mut parts = head.split_whitespace();
        let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let content_len: usize = head
            .lines()
            .find_map(|l| {
                l.to_lowercase()
                    .strip_prefix("content-length:")?
                    .trim()
                    .parse()
                    .ok()
            })
            .unwrap_or(0);
        let mut body = buf[he..].to_vec();
        while body.len() < content_len && body.len() <= MAX_BODY {
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => body.extend_from_slice(&chunk[..n]),
            }
        }
        body.truncate(content_len.min(MAX_BODY));
        let (status, json) = handle(method, path, &body);
        if status >= 400 && path != "/favicon.ico" {
            eprintln!(
                "[bridge] ERROR part={} {} -> {json}",
                json["part"], json["error"]
            );
        }
        respond(stream, status, &json.to_string());
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn root_and_favicon_routes() {
        // Browsers probing the bridge root get a friendly 200, not an error.
        let (status, v) = handle("GET", "/", b"");
        assert_eq!(status, 200);
        assert_eq!(v["ok"], true);
        // Favicon probe: plain 404 (run loop suppresses its log line).
        let (status, _) = handle("GET", "/favicon.ico", b"");
        assert_eq!(status, 404);
        // Unknown routes still error.
        let (status, _) = handle("GET", "/nope", b"");
        assert_eq!(status, 400);
    }

    #[test]
    fn host_header_guard() {
        let ok = "GET /health HTTP/1.1\r\nHost: 127.0.0.1:37645\r\n\r\n";
        assert!(host_ok(ok, 37645));
        assert!(host_ok("Host: localhost:37645\r\n", 37645));
        assert!(host_ok("host: 127.0.0.1:37645\r\n", 37645)); // case-insensitive name
        // Forged/foreign host (drive-by site) and missing host are rejected.
        assert!(!host_ok("Host: evil.example.com\r\n", 37645));
        assert!(!host_ok("Host: 127.0.0.1:9999\r\n", 37645)); // wrong port
        assert!(!host_ok("GET /health HTTP/1.1\r\n\r\n", 37645)); // no Host at all
    }

    #[test]
    fn netscape_format_and_domain_guard() {
        let body = json!({"cookies": [
            {"name":"SAPISID","value":"abc","domain":".youtube.com","path":"/","secure":true,"httpOnly":true,"expirationDate":1893456000},
            {"name":"VISITOR_INFO1_LIVE","value":"x","domain":"music.youtube.com","path":"/"}
        ]});
        let text = cookies_to_netscape(&body).unwrap();
        assert!(text.contains("#HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t1893456000\tSAPISID\tabc\n"));
        assert!(text.contains("music.youtube.com\tFALSE\t/\tFALSE\t0\tVISITOR_INFO1_LIVE\tx\n"));
        let bad = json!({"cookies":[{"name":"a","value":"b","domain":"evil.com"}]});
        assert!(cookies_to_netscape(&bad)
            .unwrap_err()
            .contains("non-YouTube"));
        assert!(cookies_to_netscape(&json!({"cookies":[]}))
            .unwrap_err()
            .contains("empty"));
    }

    #[test]
    fn gamdl_token_insert_and_replace() {
        let cfg = "auth:\n  wrapper_url: http://127.0.0.1:8080\n";
        let out = gamdl_config_with_token(cfg, "tok123");
        assert!(out.contains("media_user_token: tok123"));
        assert!(out.contains("wrapper_url"));
        let out2 = gamdl_config_with_token(&out, "tok456");
        assert_eq!(out2.matches("media_user_token").count(), 1);
        assert!(out2.contains("tok456") && !out2.contains("tok123"));
    }
}
