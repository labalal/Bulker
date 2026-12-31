# Architecture

## What was wrong before

The old `rust/` crate had about 6,700 lines. Many parts were unused after the
web server was removed:

- Dead modules: `organizer`, `queue_organizer`, `perf`, `db`/`sqlite` worker
  tables, `plugin`, `tui`, `page_cache`, `security`, `log`.
- Duplicate download paths: sync `music.rs` and async `ytdlp.rs`.
- A `bridge` server and browser extension just to copy cookies that yt-dlp can
  already read from the browser.
- Stale branches: `origin/dev` was older than `main`; `revamp` was a beta
  branch; `feature/provider-settings-tabs` added about 3,500 more lines on top
  instead of deleting dead code.
- Python and HTML files in the repo that the new design does not need.

The branch `feat/redesign-audio` replaces this with one small crate in the
same `rust/` folder. There is no parallel `rust-v2` crate.

## Module map (about 2,800 lines)

| Module | Job |
|--------|-----|
| `main.rs` | CLI dispatch, guided menu, `#![forbid(unsafe_code)]`, mimalloc |
| `config.rs` | Cross-platform TOML config, path rules, validation |
| `setup.rs` | First-run walkthrough, Apple wrapper guide, `doctor`, `config set` |
| `engine.rs` | URL classification, option parsing, provider routing |
| `youtube.rs` | yt-dlp wrapper: browser cookies, music surface, aria2c, pacing |
| `apple.rs` | gamdl wrapper: codecs, wrapper auth, lossless-only FLAC pass |
| `wrapper.rs` | wrapper-v2 status/start/stop/logs, loopback check, session |
| `audio.rs` | ffprobe codec check, lossless-only FLAC conversion |
| `queue.rs` | Persistent queue, atomic saves, retry and pause after network loss |
| `push.rs` | Optional adb push |
| `telemetry.rs` | Local-only OpenTelemetry-style JSONL spans, metrics and logs |
| `util.rs` | PATH lookup (Windows extensions), process runner, prompt helpers, file scan |

Dependencies: `serde`, `toml`, `mimalloc`. No async runtime, no SQLite, no
TUI framework, no HTTP client crate. See [DESIGN.md](DESIGN.md) for
requirements, modularity rules, access patterns and profiling.

## First-run flow

```
bulker-rs (no args) or setup
  -> detect tools (yt-dlp, ffmpeg, ffprobe, aria2c, gamdl, docker, adb)
  -> choose browser for YouTube Music cookies
  -> choose download folder and YouTube format
  -> choose Apple quality (AAC ... Hi-Res Lossless)
  -> if ALAC/Hi-Res: wrapper walkthrough
       docker check -> wrapper start -> wrapper auth (Apple ID + 2FA)
  -> choose aria2c + connection count (default 16)
  -> save config.toml
  -> doctor
```

Credentials are never stored by Bulker:

- YouTube cookies stay in the browser; yt-dlp reads them with
  `--cookies-from-browser`.
- Apple auth stays in `~/.gamdl/config.yml` and the wrapper-v2 Docker volume.

## Download pipeline

```
URL -> validate (reject leading '-') -> route
  Apple host -> gamdl rip --output-dir DIR/apple
                --song-codec / --song-codec-priority
                ALAC tiers add --auth-mode wrapper
                optional lossless .m4a -> FLAC (ffprobe verified)
  other URL  -> rewrite YouTube -> music.youtube.com
                yt-dlp -x --audio-quality 0
                --cookies-from-browser BROWSER
                --continue --retries --fragment-retries --retry-sleep
                --sleep-requests --sleep-interval  (pacing)
                --limit-rate N K (optional)
                --external-downloader aria2c + -x16 -s16 (optional)
```

### aria2c and rate limits

- Default connections: 16 (`aria2c_connections`, clamped 1-32).
- `--max-connection-per-server` is capped at 16.
- `rate_limit_kib` adds `--limit-rate` and aria2c
  `--max-overall-download-limit`.
- `sleep_requests` (default 1s) and `sleep_interval` (default 2s) add pacing
  so a playlist is not a burst of requests. This lowers the chance of bot
  checks, WAF blocks, or fail2ban.
- `request_delay_ms` (default 1500ms) spaces queued items.

## Queue and network loss

`queue.txt` holds one URL per line, next to `config.toml`.

- `queue run` loads the list once into memory, then saves only on change.
- `queue add/list/remove/clear`.
- `queue run` takes the first item, downloads it, then atomically removes it
  (temp file + rename) **only after success**.
- On failure it waits `queue_pause_secs` (default 30s) and retries up to
  `queue_attempts` (default 3). If it still fails, the item stays at the
  front of the queue and the process exits 1.
- If the network drops, the queue file still has the unfinished items.
  Resume later with `bulker-rs queue run`.
- yt-dlp uses `--continue` and retries, so partial files resume.

## State and data

| File | Purpose | Written when |
|------|---------|--------------|
| `config.toml` | Settings only (no secrets) | setup / `config set` |
| `queue.txt` | Pending URLs | add/remove/clear, and after each success |
| `telemetry.jsonl` | Local spans, metrics and logs | every command and external call; rotates at 5 MB |
| gamdl config | Apple token/wrapper URL | gamdl itself |
| wrapper volume | Apple session/device identity | wrapper-v2 itself |
| downloads | Audio files | engine |

No database is needed for a run-to-completion CLI. The queue is a small
ordered list held in memory and saved as `queue.txt`. Do not add a second
RAM database or a 100 MB cache without a measured need. If history is added
later, use one SQLite WAL database on disk and commit only after a download
succeeds; do not store cookies, tokens, or full authenticated URLs.

## Local telemetry

`telemetry.rs` writes OpenTelemetry-style JSONL records (`span`, `metric`,
`log`) to `telemetry.jsonl` next to `config.toml`. It has no network code and
never sends data to a provider. External process spans store the program name
and argument count only, not arguments. Use `bulker-rs telemetry path|tail|clear`
and `config set telemetry false` to control it. The file is mode `0600` on
Unix and rotates at 5 MB.

## Memory, failure, security

- **Allocator:** mimalloc (fast on Windows and Linux). Audio is streamed by
  subprocesses; Bulker never loads audio files into RAM. The queue loads only
  URL strings. Telemetry appends a few small lines per call. Memory is freed
  when each command exits; nothing runs as a daemon.
- **Lint/CI:** `cargo fmt --check`, `cargo clippy --all-targets -D warnings`,
  and `cargo test` run on GitHub and Codeberg CI. `#![forbid(unsafe_code)]`.
- **Secrets:** no cookie files are written; setup never prints tokens. Browser
  profile names are safe to show.
- **wrapper-v2:** HTTP API has no auth. `doctor` and `wrapper status` warn if
  the endpoint is not loopback. `wrapper stop` uses `compose stop`, never
  `down -v`, so the Apple session volume survives.
- **Process calls:** no shell for yt-dlp/gamdl/ffmpeg/docker. Only `adb shell`
  uses a single-quoted path for `mkdir -p`.

## Branch and CI model

- `main` — stable releases only.
- `dev` — integration branch; feature branches start from `dev`.
- `feat/redesign-audio` — current redesign branch in this repo.
- `feat/<short-name>` / `fix/<short-name>` — short-lived work branches.
- Pull request: `feat/*` -> `dev`; release PR: `dev` -> `main`; tag `vX.Y.Z`
  on `main`.

Both GitHub and Codeberg run CI on `main`, `dev`, and feature branches.
Release workflow builds Linux x86_64, Windows x86_64, and macOS arm64.

See [RELEASING.md](RELEASING.md) for old-branch cleanup and packaging.
