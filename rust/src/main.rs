//! Bulker-rs: CLI/TUI music tool (formerly an axum web server; the HTTP
//! server and web UI were removed in favor of a simple terminal menu).
//! Same yt-dlp + aria2c + ffmpeg download engine (the reliability-critical
//! part deliberately NOT rewritten from scratch), SQLite queue/catalog.

mod config;
mod bridge;
mod music;
mod db;
mod log;
mod menu_tui;
mod organizer;
pub mod page_cache;
mod perf;
pub mod plugin;
mod queue_organizer;
pub mod security;
mod settings;
mod settings_tui;
mod sqlite;
mod tag;
mod tui;
mod wrapper;
mod ytdlp;


use rustc_hash::FxHashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use mimalloc::MiMalloc;


use crate::config::config;
use crate::db::{Db, DbConfig, HistoryEntry, Item};
use crate::queue_organizer::{OrganizerConfig, QueueOrganizer};
#[global_allocator]
static GLOBAL: MiMalloc = MiMalloc;

pub static STEPS: [&str; 5] = [
    "Download",
    "Extract Audio",
    "Thumbnail",
    "Metadata",
    "Archive",
];
type Steps = Vec<(String, String)>;

struct Settings {
    concurrency: usize,
    aria2_connections: i64,
    rate_limit_kibs: i64,
    thumbnail_max_dimension: i64,
}

struct AppState {
    db: Arc<Db>,
    plugin_manager: plugin::PluginManager,
    queue_organizer: QueueOrganizer,
    items: Mutex<FxHashMap<String, Item>>,
    order: Mutex<Vec<String>>,
    history: Mutex<Vec<HistoryEntry>>,
    steps: Mutex<FxHashMap<String, Steps>>,
    cancel_flags: Mutex<FxHashMap<String, Arc<AtomicBool>>>,
    settings: Mutex<Settings>,
    active_downloads: Mutex<usize>,
    active_large_downloads: Mutex<usize>,
}

static STATE: OnceLock<Arc<AppState>> = OnceLock::new();
fn state() -> &'static Arc<AppState> {
    STATE.get().expect("state initialized")
}

fn create_app_state(db_config: DbConfig, organizer_config: OrganizerConfig) -> Arc<AppState> {
    let db = Arc::new(Db::new(db_config).expect("Failed to create DB"));
    let plugin_manager = plugin::PluginManager::new(db.clone());
    plugin_manager.register(Arc::new(plugin::template::CustomTemplatePlugin::new()));
    let queue_organizer = QueueOrganizer::new(organizer_config);

    Arc::new(AppState {
        db,
        plugin_manager,
        queue_organizer,
        items: Mutex::new(FxHashMap::default()),
        order: Mutex::new(Vec::new()),
        history: Mutex::new(Vec::new()),
        steps: Mutex::new(FxHashMap::default()),
        cancel_flags: Mutex::new(FxHashMap::default()),
        settings: Mutex::new(Settings {
            concurrency: config()
                .concurrency_default
                .clamp(1, config().concurrency_max),
            aria2_connections: config().aria2c_connections.clamp(1, 32),
            rate_limit_kibs: config().default_rate_limit_kibs.clamp(0, 1024 * 1024),
            thumbnail_max_dimension: config().thumbnail_max_dimension.clamp(80, 4096),
        }),
        active_downloads: Mutex::new(0),
        active_large_downloads: Mutex::new(0),
    })
}

fn fresh_steps() -> Steps {
    STEPS
        .iter()
        .map(|name| (name.to_string(), "pending".to_string()))
        .collect()
}


/// Port of main.is_active_status.
fn is_active_status(status: &str, steps: &Steps) -> bool {
    if status == "Starting..." || status == "Cancelling..." {
        return true;
    }
    if status.starts_with("Retrying") {
        return true;
    }
    if steps.iter().any(|(_, s)| s == "active") {
        return true;
    }
    status.starts_with("Downloading") || status.starts_with("Processing")
}

fn iso_now() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs() as i64;
    let days = secs.div_euclid(86_400);
    let (y, m, d) = log::civil_from_days(days);
    let t = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}",
        t / 3600,
        (t % 3600) / 60,
        t % 60
    )
}

fn new_item(url: String, title: String, from_playlist: bool) -> Item {
    Item {
        id: uuid::Uuid::new_v4().simple().to_string()[..8].to_string(),
        url,
        title,
        from_playlist,
        status: "Waiting in queue...".to_string(),
    }
}


fn persist_now() {
    let s = state();
    let (items, order) = match (s.items.lock(), s.order.lock()) {
        (Ok(items), Ok(order)) => (items, order),
        _ => return,
    };
    if let Err(e) = s.db.persist_items(&order, &items) {
        error!("Failed to save queue state: {e}");
    }
}

// --- worker machinery ------------------------------------------------------






/// One item's full download+tag lifecycle, including retry/backoff.




// --- startup ---------------------------------------------------------------

/// Port of downloader.cleanup_existing_mess: rescue stray audio out of the
/// legacy downloads folder into Songs_archive, delete obvious junk.
fn cleanup_existing_mess() {
    let cfg = config();
    for dir in [&cfg.songs_archive_dir, &cfg.temp_workspace_dir] {
        let _ = std::fs::create_dir_all(dir);
    }
    let Ok(root) = std::fs::canonicalize(&cfg.temp_workspace_dir) else {
        return;
    };
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
                "opus" | "m4a" => {
                    if let Some(name) = path.file_name() {
                        if let Err(e) = std::fs::rename(
                            &path,
                            std::path::Path::new(&cfg.songs_archive_dir).join(name),
                        ) {
                            error!("Could not rescue {}: {e}", path.display());
                        }
                    }
                }
                "jpg" | "webp" | "part" | "webm" | "temp" => {
                    if let Err(e) = std::fs::remove_file(&path) {
                        error!("Could not remove leftover {}: {e}", path.display());
                    }
                }
                _ => {}
            }
        }
    }
}

/// Port of cleaning.cleanup_workspace.


// --- HTTP handlers -----------------------------------------------------------








/// Catalog the finished song into SQLite: what you have, at what quality.




















/// CLI subcommand: `bulker check <url>` -- runs against yt-dlp directly,
/// no server needed. Part of the "CLI tools" role.
async fn cli_songs() {
    config::init();
    let Ok(_connect) = rusqlite::Connection::open(&config().queue_db_path) else {
        eprintln!(
            "error: no catalog yet ({} not found)",
            config().queue_db_path
        );
        std::process::exit(1);
    };
    let (songs, total, total_bytes) = {
        // Reuse the shared helpers through a temporary handle.
        let database = Db::new(DbConfig { path: config().queue_db_path.clone(), ..Default::default() }).unwrap();
        database.list_songs().unwrap_or((vec![], 0, 0))
    };
    if total == 0 {
        // The SQLite catalog is only written by the removed server
        // pipeline; live downloads land on disk. List from disk so the
        // command reflects reality instead of claiming "empty".
        let files = crate::music::scan_library_files();
        if files.is_empty() {
            println!("library is empty (nothing in the catalog or on disk)");
            return;
        }
        let total_bytes: u64 = files
            .iter()
            .map(|f| std::fs::metadata(f).map(|m| m.len()).unwrap_or(0))
            .sum();
        let gib = total_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
        println!("library (on disk): {} audio file(s), {gib:.2} GiB", files.len());
        for f in files.iter().take(200) {
            println!("  {}", f.display());
        }
        if files.len() > 200 {
            println!("  ... and {} more", files.len() - 200);
        }
        return;
    }
    let gib = total_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    println!("{total} song(s), {gib:.2} GiB spent of your disk budget:");
    for s in songs {
        let quality = s
            .delivered_kbps
            .map(|k| format!("{k:.0} kbps"))
            .unwrap_or_else(|| "n/a".into());
        println!(
            "  [{}] {} -- {} ({quality}, {itag})",
            s.video_id,
            s.title,
            s.artist,
            itag = s.itag.as_deref().unwrap_or("?")
        );
        println!("      {} @ {}", s.path, s.downloaded_at);
    }
}

async fn cli_check(url: &str) {
    config::init();
    let result = ytdlp::check_quality(url).await;
    println!(
        "{}",
        serde_json::to_string_pretty(&result).unwrap_or_default()
    );
    if result["premium_opus_available"].as_bool() == Some(true) {
        println!("\n[PREMIUM OK] 256kbps Opus (itag 774) available -- downloads will use it.");
        std::process::exit(0);
    }
    println!("\n[NOT PREMIUM] free-tier Opus only -- re-export Premium cookies.txt.");
    std::process::exit(1);
}



async fn cli_queue_from_file(file_path: String) {
    config::init();
    log::init(&config().log_file);

    cleanup_existing_mess();
    let db_config = DbConfig {
        path: config().queue_db_path.clone(),
        pool_size: config().concurrency_max * 2,
        busy_timeout_ms: 10000,
        wal_mode: true,
        cache_size_kib: -65536,
        mmap_size_mib: 256,
        page_size: page_cache::SQLITE_PAGE_SIZE as u32,
        temp_store: crate::sqlite::TempStore::Memory,
    };
    let organizer_config = OrganizerConfig::default();
    let _ = STATE.set(create_app_state(db_config, organizer_config));

    let content = std::fs::read_to_string(&file_path).expect("Failed to read file");
    let video_ids: Vec<String> = content
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| l.to_string())
        .collect();

    println!("Queuing {} songs from {}...", video_ids.len(), file_path);
    let mut queued = 0;
    
    for id in video_ids {
        let url = format!("https://music.youtube.com/watch?v={}", id);
        println!("  Searching: {}", url);
        
        match ytdlp::search_videos(&url, 1).await.first() {
            Some(entry) => {
                let s = state();
                let mut items = s.items.lock().unwrap();
                let mut order = s.order.lock().unwrap();
                let mut steps = s.steps.lock().unwrap();
                let mut flags = s.cancel_flags.lock().unwrap();
                
                let item = crate::new_item(entry.url.clone(), entry.title.clone(), false);
                items.insert(item.id.clone(), item.clone());
                order.push(item.id.clone());
                steps.insert(item.id.clone(), crate::fresh_steps());
                flags.insert(item.id.clone(), Arc::new(AtomicBool::new(false)));
                
                println!("    ✓ Queued: {} - {}", entry.title, entry.uploader);
                queued += 1;
            }
            None => {
                println!("    ✗ Not found: {}", url);
            }
        }
    }
    
    persist_now();
    println!("\nDone! Queued {} songs.", queued);
    println!("Queued in the local queue database (use 'bulker music' to download URLs directly).");
}

async fn cli_archive_tui() {
    config::init();
    let archive_dir = PathBuf::from(&config().songs_archive_dir);
    
    println!("Scanning archive directory: {}", archive_dir.display());
    let items = tui::scan_archive_dir(&archive_dir).unwrap_or_default();
    
    if items.is_empty() {
        println!("No songs found in archive.");
        return;
    }
    
    println!("Found {} songs. Starting TUI...", items.len());
    
    let mut tui = tui::ArchiveTui::new(items);
    match tui.run() {
        Ok(selected) => {
            println!("\nSelected {} items:", selected.len());
            for item in &selected {
                println!("  {} - {} ({})", item.artist, item.title, item.path.display());
            }
        }
        Err(e) => {
            eprintln!("TUI error: {}", e);
        }
    }
}

async fn cli_plugin_tui() {
    config::init();
    let plugin_dir = PathBuf::from(&config().plugins_dir);
    let config_dir = PathBuf::from(&config().config_dir);
    
    println!("Scanning plugin directory: {}", plugin_dir.display());
    
    let mut tui = plugin::tui::PluginTui::new(plugin_dir, config_dir);
    match tui.run() {
        Ok(_) => {}
        Err(e) => {
            eprintln!("Plugin TUI error: {}", e);
        }
    }
}

// --- wiring ----------------------------------------------------------------

#[tokio::main]
async fn main() {
    // "CLI tools" role: check <url> / songs bypass the server entirely.
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 3 && args[1] == "check" {
        cli_check(&args[2]).await;
    } else if args.len() == 2 && args[1] == "songs" {
        cli_songs().await;
        return;
    } else if args.len() >= 2 && args[1] == "queue-from-file" {
        let file_path = args.get(2).expect("Usage: bulker queue-from-file <file.txt>");
        cli_queue_from_file(file_path.clone()).await;
        return;
    } else if args.len() >= 2 && args[1] == "archive-tui" {
        config::init();
        cli_archive_tui().await;
        return;
    } else if args.len() >= 2 && args[1] == "plugin-tui" {
        config::init();
        cli_plugin_tui().await;
        return;
    } else if args.len() >= 2 && args[1] == "queue" {
        // Persistent resumable queue: add/list/run/remove/clear (see music::run_queue).
        std::process::exit(music::run_queue(&args[2..]));
    } else if args.len() >= 2 && args[1] == "music" {
        // music-tui.sh port: paste URLs -> download (gamdl/yt-dlp) -> one push prompt.
        std::process::exit(music::run_music(&args[2..]));
    } else if args.len() >= 2 && args[1] == "bridge" {
        // Localhost bridge for the browser extension (cookies/token pairing).
        std::process::exit(bridge::run(&args[2..]));
    } else if args.len() >= 2 && args[1] == "tag" {
        // Tag cleanup for Cover Flow grouping (see music::run_tag).
        std::process::exit(music::run_tag(&args[2..]));
    } else if args.len() >= 2 && (args[1] == "wrapper" || args[1] == "wrapper-v2") {
        // gamdl + wrapper-v2 Docker control: status/start/stop/restart/logs/open.
        std::process::exit(wrapper::run_wrapper(&args[2..]));
    } else if args.len() >= 2 && (args[1] == "settings" || args[1] == "config") {
        // Tabbed provider settings page (Apple Music / YouTube / General).
        std::process::exit(settings::run_cli(&args[2..]));
    } else if args.len() >= 2 && args[1] == "doctor" {
        std::process::exit(music::run_doctor());
    } else if args.len() >= 2 && args[1] == "push" {
        // push-music.sh port: copy a folder of audio to the phone over adb.
        std::process::exit(music::run_push(&args[2..]));
    } else if args.len() > 1 {
        eprintln!("Bulker - terminal music downloader (Apple Music via gamdl, YouTube via yt-dlp, adb push)\nDocs: https://labalal.github.io/bulker-website/\nusage: bulker [check <url> | songs | music [URL ...] | queue <add|list|run|remove|clear> | push [DIR] | tag [options] | bridge [--port N] | wrapper [status|start|stop|restart|toggle|logs|open|url] | settings [--tab apple|youtube|general|show] | doctor | queue-from-file <file.txt> | archive-tui]  (no args = TUI menu)");
        std::process::exit(2);
    }

    config::init();
    cli_tui_menu().await;
}

/// No-args menu: dynamic arrow-key TUI on a real terminal, line-based
/// numbered menu otherwise (pipes/scripts — same items and order).
async fn cli_tui_menu() {
    use std::io::IsTerminal;
    if !(std::io::stdin().is_terminal() && std::io::stdout().is_terminal()) {
        cli_tui_menu_line().await;
        return;
    }
    let mut app = menu_tui::MenuApp::new();
    loop {
        let action = match menu_tui::run_once(&mut app) {
            Ok(a) => a,
            Err(e) => {
                eprintln!("menu TUI error: {e}");
                return;
            }
        };
        match action {
            menu_tui::MenuAction::Quit | menu_tui::MenuAction::None => return,
            menu_tui::MenuAction::Download => {
                music::run_music(&[]);
            }
            menu_tui::MenuAction::Push => {
                music::run_push(&[]);
            }
            menu_tui::MenuAction::Songs => cli_songs().await,
            menu_tui::MenuAction::Bridge => {
                bridge::run(&[]);
            }
            menu_tui::MenuAction::Doctor => {
                music::run_doctor();
            }
            menu_tui::MenuAction::Wrapper => {
                wrapper::run_wrapper_menu();
                app.refresh_status();
            }
            menu_tui::MenuAction::Settings => {
                settings::run_cli(&[]);
            }
        }
    }
}

/// Line-based numbered menu (fallback when there is no terminal).
async fn cli_tui_menu_line() {
    loop {
        println!("\nBulker");
        println!("  1) Download music (Apple AAC/ALAC via gamdl, other URLs via yt-dlp)");
        println!("  2) Push music to phone (folder picker)");
        println!("  3) List downloaded songs library");
        println!("  4) Browser bridge (extension pairing on 127.0.0.1:37645)");
        println!("  5) Doctor (check every part of the setup)");
        println!(
            "  6) gamdl + wrapper-v2 Docker — {}",
            wrapper::status_line()
        );
        println!("  7) Settings (tabbed: Apple Music / YouTube / General)");
        println!("  0) Quit");
        match music::read_line("Choose 0-7: ").as_deref() {
            None | Some("0") | Some("q") => return,
            Some("1") => {
                music::run_music(&[]);
            }
            Some("2") => {
                music::run_push(&[]);
            }
            Some("3") => cli_songs().await,
            Some("4") => {
                bridge::run(&[]);
            }
            Some("5") => {
                music::run_doctor();
            }
            Some("6") => {
                wrapper::run_wrapper_menu();
            }
            Some("7") => {
                settings::run_cli(&[]);
            }
            Some(other) => println!("  '{other}' is not 0-7, try again."),
        }
    }
}
