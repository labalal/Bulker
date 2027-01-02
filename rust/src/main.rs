//! Bulker — a small, cross-platform CLI/TUI wrapper around external
//! engines: yt-dlp (YouTube), gamdl + wrapper-v2 (Apple Music), ffmpeg
//! (lossless transcode), aria2c (optional downloader), adb (optional push).
#![forbid(unsafe_code)]

mod app;
mod apple;
mod audio;
mod config;
mod engine;
mod login;
mod push;
mod queue;
mod setup;
mod telemetry;
mod tui;
mod util;
mod wrapper;
mod youtube;

use config::Config;
use mimalloc::MiMalloc;

#[global_allocator]
static GLOBAL: MiMalloc = MiMalloc;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage() {
    println!(
        "bulker-rs {VERSION} — music downloader wrapper\n\n\
usage: bulker-rs [command]\n\n\
  (no command)                 open the TUI app (line menu if BULKER_TUI=0 / not a TTY)\n\
  setup                        walkthrough: browser cookies, Apple wrapper, quality\n\
  login [youtube|apple] [--line]  login screen: YouTube cookies / Apple Music (wrapper-v2 + gamdl)\n\
  doctor [--online]            check tools, auth, wrapper-v2\n\
  music [options] [URL ...]    download Apple Music (gamdl) / YouTube (yt-dlp)\n\
      --format opus|flac|mp3|m4a\n\
      --apple-codec aac|alac|alac-lossless|alac-hires|atmos\n\
      --apple-priority alac-hires,alac-lossless,alac,aac\n\
      --to-flac                lossless transcode of new Apple .m4a files only\n\
      --aria2c | --no-aria2c   route through aria2c if installed\n\
      --allow-duplicates      re-download / overwrite existing files\n\
      --dir DIR\n\
  queue add URL... | list | remove N... | clear\n\
  queue run [--attempts N] [--pause SECS] [download options]\n\
  convert [--replace] PATH...  lossless ALAC/M4A/TrueHD -> FLAC (refuses lossy)\n\
  wrapper [status|start|stop|logs|auth]   control wrapper-v2 (Apple ALAC)\n\
      auth                     relogin: Apple ID + 2FA through wrapper-v2 JSON API\n\
  push [options] [DIR]         push downloads to an adb phone\n\
      --device SERIAL  --dest DIR  --dry-run\n\
  config [show|path|set KEY VALUE]\n\
  telemetry [path|tail [N]|clear]   local OpenTelemetry-style logs (no network)\n\
  menu                         open the menu\n\
  help | --version"
    );
}

fn read_urls() -> Vec<String> {
    let mut urls = Vec::new();
    println!("Paste URL(s), one per line. Empty line finishes.");
    loop {
        match util::read_line("URL: ") {
            None => break,
            Some(s) if s.is_empty() => break,
            Some(s) => urls.push(s),
        }
    }
    urls
}

fn run_telemetry(args: &[String]) -> i32 {
    match args.first().map(String::as_str).unwrap_or("tail") {
        "path" => {
            println!("{}", telemetry::path().display());
            0
        }
        "tail" => {
            let n = args
                .get(1)
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(20);
            let lines = telemetry::tail(n);
            if lines.is_empty() {
                println!("No telemetry records at {}", telemetry::path().display());
            } else {
                for line in lines {
                    println!("{line}");
                }
            }
            0
        }
        "clear" => match telemetry::clear() {
            Ok(()) => {
                println!("Telemetry cleared.");
                0
            }
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        "-h" | "--help" | "help" => {
            println!("usage: bulker-rs telemetry [path | tail [N] | clear]");
            println!("Local only: OpenTelemetry-style span/metric/log JSONL, never sent anywhere.");
            0
        }
        other => {
            eprintln!("unknown telemetry action '{other}' (path|tail|clear)");
            2
        }
    }
}

fn run_music(args: &[String]) -> i32 {
    let (mut cfg, path, existed) = Config::load();
    if !existed && util::read_line("First run: set up Bulker now? [Y/n] ").as_deref() != Some("n") {
        if let Err(e) = setup::run_setup(&mut cfg, &path) {
            eprintln!("setup failed: {e}");
            return 1;
        }
    }
    let (opts, mut urls) = match engine::parse_args(args) {
        Ok(v) => v,
        Err(e) if e == "help" => {
            usage();
            return 0;
        }
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    if urls.is_empty() {
        urls = read_urls();
    }
    if urls.is_empty() {
        eprintln!("No URLs.");
        return 2;
    }
    if engine::download_all(&urls, &cfg, &opts) {
        0
    } else {
        1
    }
}

fn run_menu() -> i32 {
    let (mut cfg, path, existed) = Config::load();
    // Ratatui TUI app on a real terminal; line menu below is the fallback
    // (BULKER_TUI=0, NO_COLOR, TERM=dumb, pipes, or TUI start failure).
    // On a first run, open the in-TUI setup screen instead of the line
    // wizard. It saves config.toml when you finish, so later sessions go
    // straight to the menu.
    if app::tui_enabled() {
        let initial = if existed {
            app::Initial::Menu
        } else {
            app::Initial::Setup
        };
        match app::run(cfg.clone(), path.clone(), initial) {
            Ok((_, code)) => return code,
            Err(e) => eprintln!("TUI failed to start ({e}); falling back to the line menu."),
        }
    }
    if !existed {
        if let Err(e) = setup::run_setup(&mut cfg, &path) {
            eprintln!("setup failed: {e}");
            return 1;
        }
    }
    loop {
        let theme = tui::theme_from_config(&cfg.theme, cfg.add_apple_codec());
        let pal = tui::palette(theme);
        tui::header(VERSION, &pal, "music downloader");
        tui::item("1", "Download music", "best source quality", &pal);
        tui::item("2", "Queue", "resume after network loss", &pal);
        tui::item("3", "Convert", "lossless ALAC/M4A to FLAC", &pal);
        tui::item("4", "Wrapper-v2", "Apple ALAC / Hi-Res Lossless", &pal);
        tui::item("5", "Doctor", "check tools and auth", &pal);
        tui::item("6", "Setup", "guided setup", &pal);
        tui::item(
            "7",
            "Theme",
            &format!("{} (auto|apple|youtube)", pal.name),
            &pal,
        );
        tui::item("8", "Login", "YouTube cookies / Apple Music", &pal);
        tui::item("0", "Quit", "leave Bulker", &pal);
        match util::read_line("Choose 0-8: ").as_deref() {
            None | Some("0") | Some("q") => return 0,
            Some("1") => {
                let urls = read_urls();
                if !urls.is_empty() {
                    let _ = run_music(&urls);
                }
            }
            Some("2") => {
                queue::run(&["list".to_string()], &cfg);
                let cmd = util::read_line("Add URL (a), run (r), clear (c), Enter to go back: ")
                    .unwrap_or_default();
                match cmd.as_str() {
                    "a" => {
                        let urls = read_urls();
                        if !urls.is_empty() {
                            let mut args = vec!["add".to_string()];
                            args.extend(urls);
                            queue::run(&args, &cfg);
                        }
                    }
                    "r" => {
                        queue::run(&["run".to_string()], &cfg);
                    }
                    "c" => {
                        queue::run(&["clear".to_string()], &cfg);
                    }
                    _ => {}
                }
            }
            Some("3") => {
                let p = util::read_line("File or folder: ").unwrap_or_default();
                if !p.is_empty() {
                    audio::run_convert(&[p]);
                }
            }
            Some("4") => {
                wrapper::print_status(&cfg);
                let action = util::read_line(
                    "start (s), stop (x), logs (l), relogin (a), Enter to go back: ",
                )
                .unwrap_or_default();
                let cmd = match action.as_str() {
                    "s" => Some("start"),
                    "x" => Some("stop"),
                    "l" => Some("logs"),
                    "a" => Some("auth"),
                    _ => None,
                };
                if let Some(c) = cmd {
                    if c == "auth" {
                        // Apple login lives in the login screen now;
                        // `bulker-rs wrapper auth` remains the CLI form.
                        let _ = login::run(&["apple".to_string()], &mut cfg, &path);
                    } else {
                        let _ = wrapper::run(&[c.to_string()], &cfg);
                    }
                }
            }
            Some("5") => {
                setup::run_doctor(&cfg, false);
            }
            Some("6") => {
                let (mut fresh, p, _) = Config::load();
                if setup::run_setup(&mut fresh, &p).is_ok() {
                    cfg = fresh;
                }
            }
            Some("7") => {
                let cur = cfg.theme.clone();
                let next = match cur.as_str() {
                    "apple" => "youtube",
                    "youtube" => "auto",
                    _ => "apple",
                };
                cfg.theme = next.to_string();
                match cfg.save(&path) {
                    Ok(()) => println!("  Theme set to {next}."),
                    Err(e) => eprintln!("  Could not save theme: {e}"),
                }
            }
            Some("8") => {
                let _ = login::run(&[], &mut cfg, &path);
            }
            Some(other) => println!("  '{other}' is not 0-8, try again."),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first().map(String::as_str).unwrap_or("menu");
    let root = if matches!(
        command,
        "help" | "-h" | "--help" | "version" | "-V" | "--version"
    ) {
        None
    } else {
        Some(telemetry::Span::new("cli.command").attr("command", command))
    };
    if args.is_empty() {
        let code = run_menu();
        if let Some(span) = root {
            span.finish(if code == 0 { "ok" } else { "error" });
        }
        std::process::exit(code);
    }
    let code = match args[0].as_str() {
        "menu" => run_menu(),
        "setup" => {
            let (mut cfg, path, _) = Config::load();
            match setup::run_setup(&mut cfg, &path) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("setup failed: {e}");
                    1
                }
            }
        }
        "login" => {
            let (mut cfg, path, _) = Config::load();
            let line = args.iter().any(|a| a == "--line");
            let target = args.get(1).map(String::as_str).unwrap_or("");
            let tab = match target {
                "" | "youtube" | "yt" | "ytm" => Some(login::Tab::Youtube),
                "apple" | "apple-music" | "gamdl" => Some(login::Tab::Apple),
                _ => None,
            };
            if !line && app::tui_enabled() {
                if let Some(tab) = tab {
                    match app::run(cfg.clone(), path.clone(), app::Initial::Login(tab)) {
                        Ok((_, code)) => code,
                        Err(e) => {
                            eprintln!("TUI failed to start ({e}); falling back to the line login.");
                            let filtered: Vec<String> = args[1..]
                                .iter()
                                .filter(|a| *a != "--line")
                                .cloned()
                                .collect();
                            login::run(&filtered, &mut cfg, &path)
                        }
                    }
                } else {
                    login::run(&args[1..], &mut cfg, &path)
                }
            } else {
                let filtered: Vec<String> = args[1..]
                    .iter()
                    .filter(|a| *a != "--line")
                    .cloned()
                    .collect();
                login::run(&filtered, &mut cfg, &path)
            }
        }
        "doctor" => {
            let (cfg, _, _) = Config::load();
            let online = args.iter().any(|a| a == "--online");
            setup::run_doctor(&cfg, online)
        }
        "music" | "download" => run_music(&args[1..]),
        "queue" => {
            let (cfg, _, _) = Config::load();
            queue::run(&args[1..], &cfg)
        }
        "convert" => audio::run_convert(&args[1..]),
        "telemetry" => run_telemetry(&args[1..]),
        "wrapper" => {
            let (cfg, _, _) = Config::load();
            wrapper::run(&args[1..], &cfg)
        }
        "push" => {
            let (cfg, _, _) = Config::load();
            push::run_push(&args[1..], &cfg)
        }
        "config" => {
            let (mut cfg, path, _) = Config::load();
            match args.get(1).map(String::as_str).unwrap_or("show") {
                "show" => {
                    setup::print_config(&cfg);
                    0
                }
                "path" => {
                    println!("{}", path.display());
                    0
                }
                "set" => {
                    if args.get(2).is_none() {
                        eprintln!("usage: bulker-rs config set KEY VALUE");
                        2
                    } else {
                        let key = args.get(2).map(String::as_str).unwrap_or("");
                        let value = args.get(3).map(String::as_str).unwrap_or("");
                        match setup::set_config(&mut cfg, key, value) {
                            Ok(()) => match cfg.save(&path) {
                                Ok(()) => {
                                    println!("saved {key} = {value}");
                                    0
                                }
                                Err(e) => {
                                    eprintln!("{e}");
                                    1
                                }
                            },
                            Err(e) => {
                                eprintln!("{e}");
                                2
                            }
                        }
                    }
                }
                other => {
                    eprintln!("unknown config action '{other}' (show|path|set)");
                    2
                }
            }
        }
        "help" | "-h" | "--help" => {
            usage();
            0
        }
        "version" | "-V" | "--version" => {
            println!("bulker-rs {VERSION}");
            0
        }
        other => {
            eprintln!("unknown command '{other}'\n");
            usage();
            2
        }
    };
    if let Some(span) = root {
        span.finish(if code == 0 { "ok" } else { "error" });
    }
    std::process::exit(code);
}
