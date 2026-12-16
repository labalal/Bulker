//! `bulker wrapper`: control gamdl + the wrapper-v2 Docker container.
//!
//! wrapper-v2 is what makes Apple Music lossless (ALAC) possible: gamdl gets
//! FairPlay/Temari decryption contexts from a local wrapper-v2 server running
//! in Docker (default http://127.0.0.1:8080, see `wrapper_url` in
//! ~/.gamdl/config.yml). AAC works without it; ALAC does not.
//!
//! Discovery, in order:
//!   1. endpoint: $WRAPPER_URL, else gamdl's wrapper_url, else 127.0.0.1:8080
//!   2. compose dir: $WRAPPER_V2_DIR/$WRAPPER_DIR, ~/wrapper-v2,
//!      ~/Projects/wrapper-v2, ~/wrapper, ~/Projects/wrapper, or the
//!      com.docker.compose.project.working_dir label of the container itself
//!   3. container/image: `docker ps -a` / `docker images` filtered on "wrapper"
//!
//! Actions shell out to fixed `docker compose` / `docker` argv (no shell
//! interpolation). Stop uses `compose stop`, never `down -v`: the named
//! wrapper_data volume holds the Apple session and must survive.

use std::net::ToSocketAddrs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::music::{
    gamdl_config, gamdl_ready, home_dir, read_line, which, wrapper_configured, wrapper_host_port,
};

const DEFAULT_WRAPPER_URL: &str = "http://127.0.0.1:8080";
const COMPOSE_FILES: &[&str] = &[
    "compose.yaml",
    "compose.yml",
    "docker-compose.yaml",
    "docker-compose.yml",
];

#[derive(Debug, Clone)]
pub struct ContainerInfo {
    pub name: String,
    pub image: String,
    pub status: String,
    pub ports: String,
    pub running: bool,
}

#[derive(Debug, Clone)]
pub struct WrapperStatus {
    pub gamdl_installed: bool,
    pub gamdl_version: Option<String>,
    /// gamdl_ready(): installed AND (media token / cookies / wrapper_url set).
    pub gamdl_auth_ok: bool,
    pub gamdl_auth_error: Option<String>,
    pub wrapper_configured: bool,
    pub docker_installed: bool,
    /// docker CLI present but `docker ps` failed (daemon down).
    pub docker_daemon_down: bool,
    pub compose_file: Option<PathBuf>,
    pub image_present: bool,
    pub container: Option<ContainerInfo>,
    pub endpoint_url: String,
    pub endpoint_up: bool,
    /// Apple session state inside the wrapper (`GET /session` → `state`):
    /// "logged_in" / "logged_out" / None when unknown or unreachable.
    /// A running container can still be logged_out — that is exactly the
    /// HTTP 502 `session_validation_failed` gamdl hits for ALAC.
    pub session_state: Option<String>,
    pub session_storefront: Option<String>,
}

impl WrapperStatus {
    /// Fix hint when ALAC would fail because nobody is logged into the
    /// wrapper's Apple session. None when not applicable.
    pub fn session_fix_hint(&self) -> Option<String> {
        if self.session_state.as_deref() == Some("logged_out") {
            Some(
                "wrapper Apple session is logged_out — ALAC fails with \
                 `Session: Apple Music or wrapper request failed (HTTP 502)`. \
                 Fix: run `gamdl auth`, choose wrapper auth, and complete the \
                 Apple ID + 2FA login through the wrapper"
                    .to_string(),
            )
        } else {
            None
        }
    }
}

impl WrapperStatus {
    pub fn is_running(&self) -> bool {
        self.container.as_ref().is_some_and(|c| c.running)
    }

    /// One-line summary for menus, e.g. "● running (http://127.0.0.1:8080)".
    pub fn summary(&self) -> String {
        if !self.docker_installed {
            return "docker not installed — see `bulker wrapper`".into();
        }
        if self.docker_daemon_down {
            return "docker daemon unreachable — start docker first".into();
        }
        match &self.container {
            Some(c) if c.running => format!(
                "● running — {} ({}){}{}",
                c.name,
                c.ports,
                if self.endpoint_up {
                    format!(" at {}", self.endpoint_url)
                } else {
                    " (port not answering yet)".into()
                },
                if self.session_state.as_deref() == Some("logged_out") {
                    " — ⚠ Apple session logged_out (`gamdl auth` to fix)"
                } else {
                    ""
                }
            ),
            Some(c) => format!(
                "○ stopped — {} ({}) — start with `bulker wrapper start`",
                c.name, c.status
            ),
            None if self.image_present || self.compose_file.is_some() => {
                "○ no container — start with `bulker wrapper start`".into()
            }
            None => "? not found — `bulker wrapper` shows the setup steps".into(),
        }
    }
}

/// One line for the main TUI menu next to the wrapper entry.
pub fn status_line() -> String {
    probe().summary()
}

// --- small command helpers ---------------------------------------------------

fn capture(prog: &str, args: &[&str], cwd: Option<&Path>) -> Option<(bool, String)> {
    let mut cmd = Command::new(prog);
    cmd.args(args);
    if let Some(d) = cwd {
        cmd.current_dir(d);
    }
    let out = cmd.output().ok()?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Some((out.status.success(), text))
}

fn inherit(prog: &str, args: &[&str], cwd: Option<&Path>) -> i32 {
    let mut cmd = Command::new(prog);
    cmd.args(args);
    if let Some(d) = cwd {
        cmd.current_dir(d);
    }
    match cmd.status() {
        Ok(s) if s.success() => 0,
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            eprintln!("could not run {prog} {}: {e}", args.join(" "));
            1
        }
    }
}

// --- discovery ---------------------------------------------------------------

fn endpoint_url(gamdl_text: &str) -> String {
    let raw = std::env::var("WRAPPER_URL")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            crate::config::try_config()
                .and_then(|c| c.wrapper_url.clone())
                .filter(|v| !v.trim().is_empty())
        })
        .or_else(|| {
            crate::music::config_value(gamdl_text, &["wrapper_url", "wrapper-url"])
                .filter(|v| !v.trim().is_empty() && v != "null")
        });
    match raw {
        Some(v) => normalize_url(&v),
        None => DEFAULT_WRAPPER_URL.to_string(),
    }
}

fn normalize_url(raw: &str) -> String {
    let v = raw.trim().trim_end_matches('/');
    if v.contains("://") {
        v.to_string()
    } else {
        format!("http://{v}")
    }
}

fn endpoint_up(gamdl_text: &str) -> bool {
    // Probe the same (host, port) gamdl would use; fall back to the default.
    let (host, port) = wrapper_host_port(gamdl_text)
        .or_else(|| crate::music::parse_wrapper_url(DEFAULT_WRAPPER_URL))
        .unwrap_or_else(|| ("127.0.0.1".into(), 8080));
    format!("{host}:{port}")
        .to_socket_addrs()
        .is_ok_and(|addrs| {
            addrs.into_iter().any(|a| {
                std::net::TcpStream::connect_timeout(&a, std::time::Duration::from_millis(800))
                    .is_ok()
            })
        })
}

pub(crate) fn compose_file_in(dir: &Path) -> Option<PathBuf> {
    COMPOSE_FILES
        .iter()
        .map(|f| dir.join(f))
        .find(|p| p.is_file())
}

fn compose_candidates() -> Vec<PathBuf> {
    let home = home_dir();
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if !out.contains(&p) {
            out.push(p);
        }
    };
    for key in ["WRAPPER_V2_DIR", "WRAPPER_DIR"] {
        if let Ok(v) = std::env::var(key) {
            if !v.trim().is_empty() {
                let p = PathBuf::from(v.trim());
                let p = if p.is_absolute() { p } else { home.join(p) };
                push(p);
            }
        }
    }
    if let Some(cfg) = crate::config::try_config() {
        if let Some(d) = &cfg.wrapper_dir {
            push(PathBuf::from(d));
        }
    }
    push(home.join("wrapper-v2"));
    push(home.join("Projects").join("wrapper-v2"));
    push(home.join("wrapper"));
    push(home.join("Projects").join("wrapper"));
    out
}

fn discover_compose_file() -> Option<PathBuf> {
    compose_candidates().iter().find_map(|d| compose_file_in(d))
}

/// A container/image counts as "the wrapper" when its name or image says so.
pub(crate) fn is_wrapper_container(name: &str, image: &str) -> bool {
    let n = name.to_lowercase();
    let i = image.to_lowercase();
    n.contains("wrapper") || i.contains("wrapper")
}

fn parse_container_line(line: &str) -> Option<ContainerInfo> {
    let mut it = line.split('\t');
    let name = it.next()?.trim().to_string();
    let image = it.next()?.trim().to_string();
    let status = it.next()?.trim().to_string();
    let ports = it.next().unwrap_or("").trim().to_string();
    if name.is_empty() || !is_wrapper_container(&name, &image) {
        return None;
    }
    Some(ContainerInfo {
        running: status.starts_with("Up"),
        name,
        image,
        status,
        ports,
    })
}

fn find_container() -> Option<(ContainerInfo, bool)> {
    // (container, docker_ok): docker_ok=false means the daemon didn't answer.
    let Some((ok, text)) = capture(
        "docker",
        &[
            "ps",
            "-a",
            "--format",
            "{{.Names}}\t{{.Image}}\t{{.Status}}\t{{.Ports}}",
        ],
        None,
    ) else {
        return None;
    };
    if !ok {
        return None;
    }
    text.lines()
        .filter_map(parse_container_line)
        .next()
        .map(|c| (c, true))
}

fn compose_dir_from_container(name: &str) -> Option<PathBuf> {
    let fmt = "{{index .Config.Labels \"com.docker.compose.project.working_dir\"}}";
    let (ok, out) = capture("docker", &["inspect", name, "--format", fmt], None)?;
    let dir = if ok {
        out.trim().to_string()
    } else {
        String::new()
    };
    (!dir.is_empty() && dir != "<no value>").then(|| PathBuf::from(dir))
}

fn image_present() -> bool {
    capture(
        "docker",
        &["images", "--format", "{{.Repository}}:{{.Tag}}"],
        None,
    )
    .is_some_and(|(ok, text)| {
        ok && text
            .lines()
            .any(|l| l.trim().to_lowercase().starts_with("wrapper"))
    })
}

fn gamdl_version() -> Option<String> {
    capture("gamdl", &["--version"], None).and_then(|(_, text)| {
        text.lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(|l| l.to_string())
    })
}

/// Full probe: gamdl + docker + container + image + endpoint reachability.
pub fn probe() -> WrapperStatus {
    let gtext = gamdl_config();
    let docker_installed = which("docker");
    let (container, daemon_down) = if docker_installed {
        match find_container() {
            Some((c, _)) => (Some(c), false),
            None => {
                // No wrapper container matched (or daemon down) — tell apart
                // by asking docker itself.
                let daemon_ok = capture("docker", &["ps", "-q"], None).is_some_and(|(ok, _)| ok);
                (None, !daemon_ok)
            }
        }
    } else {
        (None, false)
    };
    let compose_file = discover_compose_file().or_else(|| {
        container
            .as_ref()
            .and_then(|c| compose_dir_from_container(&c.name))
            .and_then(|d| compose_file_in(&d))
    });
    let (auth_ok, auth_err) = match gamdl_ready() {
        Ok(()) => (true, None),
        Err(e) => (false, Some(e)),
    };
    let url = endpoint_url(&gtext);
    let up = endpoint_up(&gtext);
    let (session_state, session_storefront) = if up {
        fetch_session_state(&url)
    } else {
        (None, None)
    };
    WrapperStatus {
        gamdl_installed: which("gamdl"),
        gamdl_version: if which("gamdl") {
            gamdl_version()
        } else {
            None
        },
        gamdl_auth_ok: auth_ok,
        gamdl_auth_error: auth_err,
        wrapper_configured: wrapper_configured(&gtext),
        docker_installed,
        docker_daemon_down: daemon_down,
        compose_file,
        image_present: docker_installed && !daemon_down && image_present(),
        container,
        endpoint_url: url,
        endpoint_up: up,
        session_state,
        session_storefront,
    }
}

/// `GET {endpoint}/session` → (state, storefront). The wrapper has no auth
/// of its own; state is e.g. "logged_in"/"logged_out". A just-started
/// worker may take a few seconds to answer the first call — failures are
/// reported as unknown (None), never as logged_out.
fn fetch_session_state(endpoint: &str) -> (Option<String>, Option<String>) {
    let url = format!("{}/session", endpoint.trim_end_matches('/'));
    let resp = ureq::get(&url)
        .timeout(std::time::Duration::from_secs(3))
        .call();
    let Ok(resp) = resp else {
        return (None, None);
    };
    let Ok(v) = resp.into_json::<serde_json::Value>() else {
        return (None, None);
    };
    (
        v.get("state").and_then(|s| s.as_str()).map(str::to_string),
        v.get("storefront")
            .and_then(|s| s.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string),
    )
}

// --- actions -----------------------------------------------------------------

fn compose_base(st: &WrapperStatus) -> Option<(Vec<String>, PathBuf)> {
    // (argv prefix, cwd) for docker compose against the discovered file.
    let file = st.compose_file.as_ref()?;
    let dir = file.parent()?.to_path_buf();
    let prefix = if which("docker")
        && capture("docker", &["compose", "version"], None).is_some_and(|(ok, _)| ok)
    {
        vec!["docker".to_string(), "compose".to_string()]
    } else if which("docker-compose") {
        vec!["docker-compose".to_string()]
    } else if which("docker") {
        vec!["docker".to_string(), "compose".to_string()]
    } else {
        return None;
    };
    Some((prefix, dir))
}

/// Run a compose subcommand (or the plain-docker fallback), inheriting stdio.
fn compose_or_docker(
    st: &WrapperStatus,
    compose_args: &[&str],
    docker_args: Option<&[&str]>,
) -> i32 {
    if let Some((prefix, dir)) = compose_base(st) {
        let args: Vec<&str> = prefix
            .iter()
            .map(String::as_str)
            .chain(compose_args.iter().copied())
            .collect();
        println!("$ {} (in {})", args.join(" "), dir.display());
        return inherit(&args[0], &args[1..], Some(&dir));
    }
    match docker_args {
        Some(args) => {
            println!("$ docker {}", args.join(" "));
            inherit("docker", args, None)
        }
        None => {
            eprintln!("no wrapper-v2 compose file found — see `bulker wrapper status` for setup");
            1
        }
    }
}

fn wait_until_up() -> bool {
    for _ in 0..40 {
        let st = probe();
        if st.endpoint_up || st.is_running() {
            // Endpoint is the real test gamdl cares about; a just-started
            // container can report Up before it listens, so prefer it,
            // but don't fail the wait if the port probe lags one cycle.
            if st.endpoint_up {
                return true;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    probe().endpoint_up
}

fn action_start(st: &WrapperStatus) -> i32 {
    if !st.docker_installed {
        eprintln!("docker is not installed — install Docker Engine / Docker Desktop, then rerun");
        return 1;
    }
    if st.docker_daemon_down {
        eprintln!("docker daemon is not responding — start Docker first (e.g. `sudo systemctl start docker`)");
        return 1;
    }
    if st.is_running() && st.endpoint_up {
        println!("wrapper-v2 is already running at {}", st.endpoint_url);
        return 0;
    }
    let container_name = st.container.as_ref().map(|c| c.name.clone());
    let code = if st.compose_file.is_some() {
        compose_or_docker(st, &["up", "-d"], None)
    } else if let Some(name) = &container_name {
        // Container exists (stopped) but no compose file: plain docker start.
        println!("$ docker start {name}");
        inherit("docker", &["start", name], None)
    } else {
        eprintln!(
            "cannot start wrapper-v2: no compose file and no existing container found.\n\
             Setup (one time):\n  \
             git clone https://github.com/glomatico/wrapper-v2 ~/wrapper-v2   # or your existing checkout\n  \
             cd ~/wrapper-v2 && ./tools/build-docker.sh \"<Apple Music 3.6.0-beta build 1109 .apk>\" --arch x86_64\n  \
             docker compose up -d\n\
             Then point gamdl at it (wrapper_url in ~/.gamdl/config.yml, e.g. http://127.0.0.1:8080)\n\
             and Bulker will find it at ~/wrapper-v2 (or set WRAPPER_V2_DIR)."
        );
        return 1;
    };
    if code != 0 {
        eprintln!("failed to start wrapper-v2 (exit {code}) — try `bulker wrapper logs`");
        return code;
    }
    println!(
        "starting wrapper-v2, waiting for {} ...",
        probe().endpoint_url
    );
    if wait_until_up() {
        println!("wrapper-v2 is up at {}", st.endpoint_url);
        0
    } else {
        println!("wrapper-v2 container started but {} is not answering yet — check `bulker wrapper logs`", st.endpoint_url);
        1
    }
}

fn action_stop(st: &WrapperStatus) -> i32 {
    if !st.is_running() && st.container.is_none() {
        println!("wrapper-v2 is not running (no container found) — nothing to stop");
        return 0;
    }
    // `stop`, not `down`: keeps the container and the wrapper_data volume.
    let fallback: Vec<String> = match &st.container {
        Some(c) => vec!["stop".into(), c.name.clone()],
        None => Vec::new(),
    };
    let fallback_refs: Vec<&str> = fallback.iter().map(String::as_str).collect();
    let code = if st.compose_file.is_some() {
        compose_or_docker(st, &["stop"], Some(&fallback_refs))
    } else {
        compose_or_docker(st, &[], Some(&fallback_refs))
    };
    if code == 0 {
        println!("wrapper-v2 stopped (container + data volume kept; `bulker wrapper start` brings it back)");
    }
    code
}

fn action_restart(st: &WrapperStatus) -> i32 {
    if !st.docker_installed {
        eprintln!("docker is not installed — nothing to restart");
        return 1;
    }
    if st.compose_file.is_none() && st.container.is_none() {
        return action_start(st);
    }
    let fallback: Vec<String> = match &st.container {
        Some(c) => vec!["restart".into(), c.name.clone()],
        None => Vec::new(),
    };
    let fallback_refs: Vec<&str> = fallback.iter().map(String::as_str).collect();
    let code = if st.compose_file.is_some() {
        compose_or_docker(st, &["restart"], Some(&fallback_refs))
    } else {
        compose_or_docker(st, &[], Some(&fallback_refs))
    };
    if code == 0 && wait_until_up() {
        println!("wrapper-v2 restarted and answering at {}", st.endpoint_url);
    }
    code
}

fn action_logs(st: &WrapperStatus, follow: bool, tail: &str) -> i32 {
    let mut compose_args = vec!["logs", "--tail", tail];
    if follow {
        compose_args.push("-f");
    }
    let mut docker_args = vec!["logs", "--tail", tail];
    if follow {
        docker_args.push("-f");
    }
    if let Some(c) = &st.container {
        docker_args.push(&c.name);
    }
    if st.compose_file.is_some() {
        compose_or_docker(st, &compose_args, Some(&docker_args))
    } else if st.container.is_some() {
        compose_or_docker(st, &[], Some(&docker_args))
    } else {
        eprintln!("no wrapper-v2 container found — nothing to show logs for");
        1
    }
}

fn opener() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "open"
    }
    #[cfg(not(target_os = "macos"))]
    {
        "xdg-open"
    }
}

fn action_open(st: &WrapperStatus, print_only: bool) -> i32 {
    println!("wrapper-v2 endpoint: {}", st.endpoint_url);
    if let Some(c) = &st.container {
        println!("container: {} ({}, {})", c.name, c.image, c.status);
    }
    if !st.endpoint_up {
        eprintln!(
            "warning: {} is not answering — wrapper-v2 may be stopped (`bulker wrapper start`). \
             Opening the URL anyway; expect a connection error until it is up.",
            st.endpoint_url
        );
    }
    if print_only {
        return 0;
    }
    let prog = opener();
    match Command::new(prog).arg(&st.endpoint_url).spawn() {
        Ok(_) => {
            println!("opened {} in your browser (via {prog})", st.endpoint_url);
            0
        }
        Err(e) => {
            eprintln!(
                "could not launch {prog} ({e}) — open {} manually in your browser",
                st.endpoint_url
            );
            1
        }
    }
}

pub fn print_status(st: &WrapperStatus) {
    println!("gamdl + wrapper-v2");
    match &st.gamdl_version {
        Some(v) => println!(
            "  gamdl:      {v} ({})",
            if st.gamdl_auth_ok {
                "authenticated"
            } else {
                "installed"
            }
        ),
        None if st.gamdl_installed => println!("  gamdl:      installed (version check failed)"),
        None => println!(
            "  gamdl:      NOT installed — fix: uv tool install \"gamdl[widevine]\" && gamdl auth"
        ),
    }
    if !st.gamdl_auth_ok {
        if let Some(e) = &st.gamdl_auth_error {
            if st.gamdl_installed {
                println!("  gamdl auth: {e}");
            }
        }
    }
    println!(
        "  wrapper_url in ~/.gamdl/config.yml: {}",
        if st.wrapper_configured {
            "set"
        } else {
            "not set (ALAC lossless needs it)"
        }
    );
    println!(
        "  endpoint:   {} ({})",
        st.endpoint_url,
        if st.endpoint_up {
            "answering"
        } else {
            "not answering"
        }
    );
    match &st.session_state {
        Some(s) if s == "logged_out" => println!(
            "  session:    logged_out{} — ⚠ ALAC will fail (HTTP 502 session_validation_failed)",
            st.session_storefront
                .as_ref()
                .map(|sf| format!(" (storefront {sf})"))
                .unwrap_or_default()
        ),
        Some(s) => println!(
            "  session:    {}{}",
            s,
            st.session_storefront
                .as_ref()
                .map(|sf| format!(" (storefront {sf})"))
                .unwrap_or_default()
        ),
        None => println!("  session:    unknown (no answer from GET /session)"),
    }
    if let Some(hint) = st.session_fix_hint() {
        println!("  fix:        {hint}");
    }
    if !st.docker_installed {
        println!(
            "  docker:     NOT installed — install Docker Engine, then `bulker wrapper start`"
        );
        return;
    }
    if st.docker_daemon_down {
        println!("  docker:     daemon not responding — start Docker (e.g. `sudo systemctl start docker`)");
        return;
    }
    println!("  docker:     present (daemon answering)");
    match &st.compose_file {
        Some(f) => println!("  compose:    {}", f.display()),
        None => println!("  compose:    not found (looked in ~/wrapper-v2, ~/Projects/wrapper-v2, $WRAPPER_V2_DIR, container labels)"),
    }
    println!(
        "  image:      {}",
        if st.image_present {
            "wrapper-v2 image present"
        } else {
            "no wrapper-v2 image built yet"
        }
    );
    match &st.container {
        Some(c) => println!(
            "  container:  {} — {} [{}]{}",
            c.name,
            c.status,
            c.image,
            if c.ports.is_empty() {
                String::new()
            } else {
                format!(" ports: {}", c.ports)
            }
        ),
        None => println!("  container:  none found"),
    }
    println!("  status:     {}", st.summary());
}

// --- CLI ---------------------------------------------------------------------

const USAGE: &str = "usage: bulker wrapper [status|start|stop|restart|toggle|logs [--follow] [--tail N]|open [--print]|url]\n  \
    status  show gamdl + wrapper-v2 docker state (default)\n  \
    start   docker compose up -d (or docker start) and wait until it answers\n  \
    stop    docker compose stop (keeps container + data volume)\n  \
    restart restart the wrapper container\n  \
    toggle  start when stopped, stop when running\n  \
    logs    last 100 log lines (-f/--follow to stream, Ctrl-C to exit)\n  \
    open    open the wrapper endpoint in your browser (--print: just print it)\n  \
    url     print only the wrapper endpoint URL";

pub fn run_wrapper(args: &[String]) -> i32 {
    crate::config::init();
    let mut follow = false;
    let mut tail = "100".to_string();
    let mut print_only = false;
    let mut action = "status";
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "status" | "start" | "up" | "stop" | "down-stop" | "restart" | "toggle" | "logs"
            | "open" | "url" => {
                action = match args[i].as_str() {
                    "up" => "start",
                    "down-stop" => "stop",
                    other => other,
                }
            }
            "-f" | "--follow" | "follow" => follow = true,
            "--tail" | "-n" => {
                i += 1;
                match args.get(i) {
                    Some(v) => tail = v.clone(),
                    None => {
                        eprintln!("--tail needs a number\n{USAGE}");
                        return 2;
                    }
                }
            }
            s if s.starts_with("--tail=") => tail = s["--tail=".len()..].to_string(),
            "--print" | "print" => print_only = true,
            "-h" | "--help" | "help" => {
                println!("{USAGE}");
                return 0;
            }
            other => {
                eprintln!("unknown wrapper command '{other}'\n{USAGE}");
                return 2;
            }
        }
        i += 1;
    }

    match action {
        "url" => {
            println!("{}", endpoint_url(&gamdl_config()));
            0
        }
        "status" => {
            print_status(&probe());
            0
        }
        "toggle" => {
            let st = probe();
            if st.is_running() {
                action_stop(&st)
            } else {
                action_start(&st)
            }
        }
        "start" => action_start(&probe()),
        "stop" => action_stop(&probe()),
        "restart" => action_restart(&probe()),
        "logs" => action_logs(&probe(), follow, &tail),
        "open" => action_open(&probe(), print_only),
        _ => unreachable!(),
    }
}

/// TUI submenu (main menu item 6): live status + control actions.
/// gamdl itself is a CLI (`gamdl auth`) — here we only report its state and
/// control the wrapper container it depends on for ALAC.
pub fn run_wrapper_menu() {
    loop {
        let st = probe();
        println!();
        print_status(&st);
        println!("  1) Start wrapper-v2");
        println!("  2) Stop wrapper-v2");
        println!("  3) Restart wrapper-v2");
        println!("  4) Toggle start/stop");
        println!("  5) Logs (last 100 lines)");
        println!("  6) Logs (follow — Ctrl-C to stop streaming)");
        println!("  7) Open wrapper in browser ({})", st.endpoint_url);
        println!("  0) Back");
        match read_line("Choose 0-7: ").as_deref() {
            None | Some("0") | Some("q") => return,
            Some("1") => {
                action_start(&probe());
            }
            Some("2") => {
                let s = probe();
                if s.is_running()
                    && !matches!(
                        read_line(
                            "stop wrapper-v2? ALAC downloads will fail until restarted [y/N] "
                        )
                        .as_deref(),
                        Some("y" | "Y" | "yes" | "YES")
                    )
                {
                    println!("  left running.");
                } else {
                    action_stop(&s);
                }
            }
            Some("3") => {
                action_restart(&probe());
            }
            Some("4") => {
                let s = probe();
                if s.is_running() {
                    action_stop(&s);
                } else {
                    action_start(&s);
                }
            }
            Some("5") => {
                action_logs(&probe(), false, "100");
            }
            Some("6") => {
                println!("  streaming logs — press Ctrl-C to return");
                action_logs(&probe(), true, "100");
            }
            Some("7") => {
                action_open(&probe(), false);
            }
            Some("8") => {} // refresh: loop re-probes and reprints status
            Some(other) => println!("  '{other}' is not 0-7, try again."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_docker_ps_lines() {
        let c = parse_container_line(
            "wrapper-v2-wrapper-1\twrapper-v2:local\tUp 3 hours\t127.0.0.1:8080->80/tcp",
        )
        .expect("wrapper container");
        assert!(c.running);
        assert_eq!(c.name, "wrapper-v2-wrapper-1");
        assert_eq!(c.image, "wrapper-v2:local");

        let c = parse_container_line(
            "wrapper-v2-wrapper-1\twrapper-v2:local\tExited (0) 2 hours ago\t",
        )
        .expect("stopped wrapper");
        assert!(!c.running);

        assert!(parse_container_line("other-app\tnginx:latest\tUp 1 hour\t80/tcp").is_none());
        assert!(is_wrapper_container("foo", "wrapper-v2:local"));
        assert!(is_wrapper_container("my-wrapper", "img"));
    }

    #[test]
    fn endpoint_url_normalization() {
        assert_eq!(normalize_url("127.0.0.1:8080"), "http://127.0.0.1:8080");
        assert_eq!(
            normalize_url("http://127.0.0.1:8080/"),
            "http://127.0.0.1:8080"
        );
        assert_eq!(
            normalize_url("https://example.test:8443/"),
            "https://example.test:8443"
        );
    }

    #[test]
    fn compose_file_discovery() {
        let dir = std::env::temp_dir().join(format!("bulker-wrapper-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(compose_file_in(&dir).is_none());
        std::fs::write(dir.join("compose.yaml"), "services: {}\n").unwrap();
        assert_eq!(compose_file_in(&dir), Some(dir.join("compose.yaml")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
