//! Bulker-rs: CLI/TUI music tool (formerly an axum web server; the HTTP
//! server and web UI were removed in favor of a simple terminal menu).
//! Same yt-dlp + aria2c + ffmpeg download engine (the reliability-critical
//! part deliberately NOT rewritten from scratch), SQLite queue/catalog.

mod adb_scanner;
mod config;
mod music;
mod db;
mod log;
mod organizer;
pub mod page_cache;
mod perf;
pub mod plugin;
mod queue_organizer;
pub mod security;
mod sqlite;
mod tag;
mod tui;
mod ytdlp;

use adb_scanner::{AdbScanner, build_search_query};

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
    plugin_manager.register(Arc::new(plugin::adb_phone::AdbPhonePlugin::new()));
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




















/// CLI subcommand: `bulker-rs check <url>` -- runs against yt-dlp directly,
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
        println!("library is empty");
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

async fn cli_phone_scan(device_id: Option<String>, max_bitrate: Option<i32>, dry_run: bool) {
    config::init();

    let devices = AdbScanner::list_devices().unwrap_or_default();
    if devices.is_empty() {
        eprintln!("No ADB devices found. Enable USB debugging and connect your phone.");
        std::process::exit(1);
    }

    let scanner = AdbScanner::new(device_id.clone());
    
    println!("Scanning phone for music files...");
    let songs = scanner.scan_music_directories().unwrap_or_default();
    
    if songs.is_empty() {
        println!("No music files found on device.");
        return;
    }

    println!("Found {} total songs", songs.len());

    let max_br = max_bitrate.unwrap_or(96);
    let low_bitrate = scanner.filter_low_bitrate(&songs, max_br);
    
    println!("Found {} songs with bitrate <= {} kbps", low_bitrate.len(), max_br);

    for song in &low_bitrate {
        let br = song.bitrate.map_or("unknown".to_string(), |b| format!("{} kbps", b));
        println!("  [{}] {} - {} ({})", br, song.title, song.artist, song.file_path);
    }

    if dry_run {
        println!("\nDry run complete. Use --no-dry-run to queue downloads.");
        return;
    }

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

    println!("\nSearching and queuing {} songs for re-download...", low_bitrate.len());
    
    let mut queued = 0;
    for song in &low_bitrate {
        let query = build_search_query(song);
        match ytdlp::search_videos(&query, 1).await.first() {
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
                
                println!("  Queued: {} - {}", entry.title, entry.uploader);
                queued += 1;
            }
            None => {
                println!("  Not found: {}", query);
            }
        }
    }
    
    persist_now();
    println!("\nQueued {} songs for download.", queued);
}

async fn cli_phone_list(device_id: Option<String>) {
    config::init();

    let devices = AdbScanner::list_devices().unwrap_or_default();
    if devices.is_empty() {
        eprintln!("No ADB devices found. Enable USB debugging and connect your phone.");
        std::process::exit(1);
    }
    
    let scanner = AdbScanner::new(device_id);
    let songs = scanner.scan_music_directories().unwrap_or_default();
    
    if songs.is_empty() {
        println!("No music files found on device.");
        return;
    }

    println!("Found {} songs:", songs.len());
    for song in &songs {
        let br = song.bitrate.map_or("unknown".to_string(), |b| format!("{} kbps", b));
        println!("  [{}] {} - {} ({})", br, song.title, song.artist, song.file_path);
    }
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
    println!("Queued in the local queue database (use 'bulker-rs music' to download URLs directly).");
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
    } else if args.len() >= 2 && args[1] == "phone-scan" {
        let device_id = args.iter().position(|a| a == "-d" || a == "--device")
            .and_then(|i| args.get(i + 1))
            .cloned();
        let max_bitrate = args.iter().position(|a| a == "--max-bitrate")
            .and_then(|i| args.get(i + 1))
            .and_then(|s| s.parse::<i32>().ok());
        let dry_run = !args.contains(&"--no-dry-run".to_string());
        cli_phone_scan(device_id, max_bitrate, dry_run).await;
        return;
    } else if args.len() >= 2 && args[1] == "phone-list" {
        let device_id = args.iter().position(|a| a == "-d" || a == "--device")
            .and_then(|i| args.get(i + 1))
            .cloned();
        cli_phone_list(device_id).await;
        return;
    } else if args.len() >= 2 && args[1] == "queue-from-file" {
        let file_path = args.get(2).expect("Usage: bulker-rs queue-from-file <file.txt>");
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
    } else if args.len() >= 2 && args[1] == "music" {
        // music-tui.sh port: paste URLs -> download (gamdl/yt-dlp) -> one push prompt.
        std::process::exit(music::run_music(&args[2..]));
    } else if args.len() >= 2 && args[1] == "push" {
        // push-music.sh port: copy a folder of audio to the phone over adb.
        std::process::exit(music::run_push(&args[2..]));
    } else if args.len() > 1 {
        eprintln!("usage: bulker-rs [check <url> | songs | music [URL ...] | push [DIR] | phone-scan [--device ID] [--max-bitrate N] [--no-dry-run] | phone-list [--device ID] | queue-from-file <file.txt> | archive-tui]  (no args = TUI menu)");
        std::process::exit(2);
    }

    config::init();
    cli_tui_menu().await;
}

/// Simple numbered TUI menu (no-args mode, replacing the old web server).
async fn cli_tui_menu() {
    loop {
        println!("\nBulker");
        println!("  1) Download music (Apple AAC/ALAC via gamdl, other URLs via yt-dlp)");
        println!("  2) Push music to phone (folder picker)");
        println!("  3) List downloaded songs library");
        println!("  4) List phone music (adb)");
        println!("  0) Quit");
        match music::read_line("Choose 0-4: ").as_deref() {
            None | Some("0") | Some("q") => return,
            Some("1") => {
                music::run_music(&[]);
            }
            Some("2") => {
                music::run_push(&[]);
            }
            Some("3") => cli_songs().await,
            Some("4") => cli_phone_list(None).await,
            Some(other) => println!("  '{other}' is not 0-4, try again."),
        }
    }
}
