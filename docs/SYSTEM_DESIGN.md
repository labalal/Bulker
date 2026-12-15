# Bulker — System Design (CLI tool)

Status: describes the **live** code paths as of `main` @ 1.2.0-beta.5
(2026-12-14). Where the top-level `README.md` disagrees, this document and
`docs/FEATURES.md` win — the README still describes the removed web server.

## 1. Purpose and non-goals

Bulker is a **thin, boring router** around proven external engines. It does
not reimplement downloading, DRM context handling, format conversion, or
phone transfer protocols:

| Job | Owner (do not rebuild) |
|-----|------------------------|
| Apple Music auth, song streams, codec selection, segment streaming | **gamdl** 4.x (`gamdl rip`) |
| FairPlay / Temari decryption contexts + Apple session for lossless licences | **wrapper-v2** (local Docker service, `127.0.0.1:8080`) |
| YouTube/YT search, playlist expansion, format selection, auth (browser cookies / PO-token plugin / cookies.txt), audio extraction | **yt-dlp** (+ ffmpeg internally) |
| Transfer files to phone, skip unchanged (`--sync`) | **adb** |
| Tagging, thumbnails, `Artist/Title [id].opus` organisation | Existed (`tag.rs` + `organizer.rs`); **currently unreachable** — see FEATURES.md |

Bulker's own jobs are only: parse CLI args, classify URLs, pick codecs,
invoke the right engine with safe argv (no shell), collect the files a batch
produced, ask once about pushing, push them, and report whether the whole
setup is healthy (`doctor`).

Non-goals: serving a web UI (removed in `929282b`), implementing any DRM
decryption itself, acting as a music player/library manager beyond listing
the SQLite `songs` catalog, running as a daemon (all commands are
run-to-completion except `bridge`, which is an explicit foreground listener).

## 2. Context diagram

```text
                         ┌────────────────────────────────────────────┐
 browser extension ─────►│ bulker-rs bridge  127.0.0.1:37645          │
 (Chromium/Gecko)        │  writes cookies.txt + ~/.gamdl/config.yml  │
                         └──────────────────┬─────────────────────────┘
                                            │ (files, scored by `doctor`)
┌──────────┐   argv/stdin    ┌──────────────▼─────────────────────────┐
│  user /  │ ──────────────► │ bulker-rs                              │
│  scripts │                 │  main.rs dispatch (hand-rolled, no    │
│          │                 │  clap) ──► music.rs ──► engine router  │
└──────────┘                 └──────┬───────────────┬─────────────────┘
                                    │               │
              apple.com URLs        │               │ other URLs
                    ┌───────────────▼──┐   ┌────────▼───────────────┐
                    │ gamdl rip        │   │ yt-dlp -x              │
                    │ --song-codec …   │   │ --audio-format …       │
                    └────────┬─────────┘   └────────┬───────────────┘
                             │  ALAC only:          │
                    ┌────────▼─────────┐            │
                    │ wrapper-v2 Docker│            │  auth_args():
                    │ 127.0.0.1:8080   │            │  browser cookies >
                    │ /context /key    │            │  cookies.txt,
                    └──────────────────┘            │  + PO plugin dir
                                                  ▼
                                ~/MusicDownloads (+ apple/ subdir)
                                    │  before/after snapshot diff
                                    ▼
                              bulker-rs push ──adb──► phone Music/
                                    (dest picker, --sync, one mkdir batch)

   bulker-rs doctor  ── probes PATH binaries, ~/.gamdl/config.yml
                        (token/cookies/wrapper_url), wrapper TCP endpoint,
                        YouTube auth presence, adb devices; exit 1 iff a
                        *required* part fails.
   bulker-rs songs   ── reads SQLite catalog (queue.db: songs table)
   bulker-rs check   ── yt-dlp metadata only; exit 0 iff Premium itag 774
```

## 3. Components (module map, live vs dead)

Binary crate `rust/src/main.rs` (~480 lines) is a hand-written dispatcher:
`args[1]` selects the command, there is no clap. No-args runs a numbered
TUI menu (1 download, 2 push, 3 library, 4 bridge, 5 doctor, 0 quit).

| Module | Reachable? | Responsibility |
|--------|-----------|----------------|
| `main.rs` dispatch + TUI menu, `cli_songs`, `cli_check` | ✅ live entry | Command routing, exit codes |
| `music.rs` (`music`, `push`, `doctor`) | ✅ live core | URL classification, gamdl/yt-dlp invocation, adb push, setup probes. Deliberately std-only, synchronous `Command` calls |
| `bridge.rs` | ✅ live | Loopback-only pairing server for the browser extension; writes YouTube `cookies.txt`, inserts/replaces `media_user_token` / `wrapper_url` keys in gamdl config |
| `ytdlp.rs` | ⚠️ partly live | Live: `auth_args(_for)`, `search_videos`, `fetch_metadata`, `check_quality`, URL rewrite helpers. Dead: `download_once` + aria2c pipeline, `list_entries`, `parse_input_urls` |
| `config.rs` | ✅ live | `.env` → env vars → defaults; global `OnceLock<Config>`; `try_config()` for doctor/early paths |
| `db.rs` + `sqlite.rs` | ⚠️ partly live | Live: `songs` catalog (`insert_song`/`list_songs`) used by `songs`. `items`/`history`/`settings` persist queue state for the dead worker path. `download_queue`/`song_fingerprints` tables serve dead `queue_organizer` code |
| `log.rs` | ✅ live (minimal) | File logging macros used during startup paths |
| `tui.rs` | ⚠️ partly live | `archive-tui`: scans archive dir, interactive multi-select returns a selection. Delete/move/export actions are TODO stubs (`tui.rs:315-323`) |
| `plugin/` (`mod.rs`, `template.rs`, `tui.rs`) | ⚠️ UI live, wiring dead | `plugin-tui` browses TOML plugins; `PluginManager` is constructed in `AppState` and a template plugin registered, but `dispatch_song_downloaded` is never called by any live download path |
| `organizer.rs` | ❌ dead | MusicBrainz artist canonicalisation, `Artist/…` layout — never constructed outside tests/comments |
| `queue_organizer.rs`, `perf.rs`, `page_cache.rs` | ❌ dead (except types) | Priority queue/dedup/trie, TTL caches — fields only read by dead code; generate most of the 92 clippy warnings |
| `tag.rs` | ❌ dead | ffmpeg thumbnail + lofty Vorbis tagging + organise pipeline (`finalize_pipeline`) — never called by live paths |
| `security.rs` | ❌ effectively dead | Filename/URL validators with tests; `pub mod` but no production callers (live validation lives in `music.rs::valid_url`) |

**Consequence:** the live `music` path does **no tagging and no
organising**. Files land flat in `~/MusicDownloads` (Apple under `apple/`)
with the engines' default names. Any design work must first decide:
wire `tag.rs`/`organizer.rs` in, or delete them. See FEATURES.md P0.

## 4. Key flows

### 4.1 `bulker-rs music [URL …]`

1. `config::init()` (needed for yt-dlp auth args).
2. Partition input: `valid_url()` (rejects `-flag` injection and control
   chars) → `is_apple_url()` (substring `apple.com`) vs everything else.
   This partition is the fix for the old shell script sending a mixed
   batch entirely to one engine.
3. Snapshot `collect_audio(dir)` into a `HashSet` **before** downloading.
4. Apple batch → `gamdl_ready()` (binary on PATH **and** token/cookies/
   wrapper_url present in `~/.gamdl/config.yml`) → `gamdl rip
   --output-dir <dir>/apple --song-codec|--song-codec-priority [--segment-concurrency N] <urls…>`.
   If the requested/priority label starts with `alac` and no `wrapper_url`
   is configured, warn loudly but still try (Apple usually refuses the
   lossless licence; `--apple-priority alac,aac` is the safe form).
   For ALAC labels Bulker also forces `--auth-mode wrapper`: verified
   2026-12-14 that gamdl's configured `media-user-token` mode gets a
   `DrmLicenseError` for lossless and never contacts the wrapper, while
   wrapper auth succeeds. AAC labels keep gamdl's configured auth.
   With `--to-flac`, each new Apple `.m4a` is then transcoded in place
   to `.flac` via ffmpeg (metadata + picture copied, original removed
   on success, kept on failure) — for players without an ALAC decoder
   (e.g. ClassiPod's stock ExoPlayer stack, which renders silence).
   Only files under `<dir>/apple/` are touched; YouTube-path AAC-in-m4a
   is never upconverted. `--dj-set` tagging runs on the transcoded
   paths when both flags are given.
5. Other batch → format from `--format flac|opus|mp3|m4a` or interactive
   chooser → `yt-dlp -x --audio-format <fmt> --audio-quality 0
   --restrict-filenames -o <dir>/%(uploader)s/%(title)s [%(id)s].%(ext)s
   <auth_args> [--embed-thumbnail for mp3/m4a/flac] -- <urls…>`.
   Files organize under the uploader (artist/channel) folder, mirroring
   gamdl's layout; cover art embeds for mp3/m4a/flac (opus skipped — no
   reliable attached-picture path on `-x`).
   With `--aria2c`, yt-dlp additionally gets
   `--external-downloader aria2c --downloader-args "aria2c:-c -xN -sN …"`
   (N = `ARIA2C_CONNECTIONS`, default 16, clamped 1–32) so each file
   downloads over N parallel connections with resume; if `aria2c` is not
   on PATH it warns once per batch and falls back to the built-in
   downloader. The Apple/gamdl path is unaffected (gamdl has its own
   `--segments` concurrency).
6. `new_files(before, dir)` = after-snapshot minus before-snapshot.
   Session files are de-duplicated by path across batches — this replaces
   the shell scripts' marker-file/`find -newer` trick that double-counted.
7. One push prompt (or `--push`/`--no-push`), then flow 4.2 for the
   session files only. Exit code aggregates engine success and push failures.

Interactive mode (no URL args) loops: paste line(s) → batch → "download
more?" prompt. EOF on stdin ends cleanly, so piped input works.

### 4.2 `bulker-rs push [DIR]`

Collect audio under `DIR` (default `~/MusicDownloads`, overridable via
`MUSIC_DOWNLOADS_DIR` / `--dir`, terminal folder picker when interactive),
then resolve device (`--device` > `ANDROID_SERIAL` > hardcoded OnePlus
serial `21d81470` > sole connected device; multiple devices without a
choice is an error, never a guess), resolve destination (internal
`ANDROID_MUSIC_DIR` default `/storage/emulated/0/Music`, SD-card volumes
discovered via `adb shell ls /storage`, or `--dest`/custom), create all
parent dirs in **one** adb shell call (via `shell_quote`), push each file
preserving its relative path, prefer `adb push --sync` when supported,
best-effort media-scanner broadcast. `--dry-run` lists without touching a
device.

### 4.3 `bulker-rs bridge`

Binds `127.0.0.1:37645` only (`--port` override). Receives the browser
extension's handshake and writes the two auth artifacts users used to
export by hand: Netscape `cookies.txt` for yt-dlp and the gamdl config
token/cookies entries. It is a foreground process the user stops with
Ctrl+C; it never binds a non-loopback interface.

### 4.4 `bulker-rs doctor`

Probes, in order: `yt-dlp`, `ffmpeg` (required); `aria2c`, `bun`
(**optional** — no live path needs them, see ADR-3); gamdl auth (warn);
wrapper-v2 endpoint **parsed from the configured `wrapper_url`**
(TCP connect, 800 ms — warn, because AAC works without it); YouTube auth
(browser cookies env / PO plugin dir / `cookies.txt` exists — warn);
adb device presence (warn). Prints a fix hint per failure and exits 1
iff a *required* item failed. Doctor never downloads anything.

### 4.5 `songs` / `check` / `queue-from-file` / TUIs

- `songs`: reads the `songs` table, prints count/GiB and per-song
  `[video_id] title -- artist (kbps, itag)` + path/date.
- `check <url>`: one `yt-dlp --dump-json` pass (`fetch_metadata` →
  `check_quality`); exit 0 iff Premium Opus itag 774 (≥250 kbps) is
  available to the current auth session.
- `queue-from-file <ids.txt>`: resolves each bare ID via
  `search_videos` and inserts rows into the `items` table. **Dead end:**
  nothing consumes that queue any more (the old worker pool was removed
  with the web server). Superseded by the persistent `queue` command —
  delete in the same cleanup as FEATURES.md P0-2.
- `queue <add|list|run|remove|clear>`: **persistent resumable queue**
  (2026-12-14). Entries are JSON lines in `queue.jsonl` next to
  `queue.db` (`BULKER_QUEUE_FILE` overrides). `add` validates/dedupes
  (also `--file` import); `run` feeds each URL through the normal
  `download_batch` router one at a time and **re-saves the queue after
  every item** (finished items removed, failures kept) via atomic
  temp-file+rename saves — interrupting a run resumes at the next
  pending item. One push prompt at the end, same as `music`.
- `archive-tui` / `plugin-tui`: ratatui selection screens; archive
  actions beyond selection are unimplemented.

## 5. State and configuration

| Where | What | Owned by |
|-------|------|----------|
| env / `.env` (via `config.rs`) | `YT_COOKIES_FROM_BROWSER`, `YTDLP_PLUGIN_DIR`, `COOKIES_FILE`, `MUSIC_DOWNLOADS_DIR`, `ANDROID_SERIAL`, `ANDROID_MUSIC_DIR`, paths/concurrency legacy knobs | bulker |
| `~/.gamdl/config.yml` (mode 600) | `media_user_token`, `cookies_path`, `auth.wrapper_url` | gamdl; bulker reads (doctor, `gamdl_ready`) and bridge writes token keys. Bulker never invents values |
| `cookies.txt` (Netscape) | YouTube session cookies | bridge/extension or manual export; consumed by yt-dlp `--cookies` |
| `~/MusicDownloads/` | Download session dir; Apple files in `apple/` | gamdl/yt-dlp write, bulker snapshots diffs |
| `queue.db` (SQLite, WAL) | `songs` (live catalog), `items`/`history`/`settings` (legacy), `download_queue`/`song_fingerprints` (dead-code tables) | bulker (`db.rs`/`sqlite.rs`) |
| wrapper-v2 Docker volume | Apple session + device identity | wrapper-v2 entirely; bulker only TCP-probes it |

Configuration priority is `.env` → process env → built-in defaults, with
relative paths resolved under `$BULKER_BASE` or `~/Projects/Bulker`. Test
isolation note: `config::init()` is a process-global `OnceLock` — unit
tests avoid depending on real config/env where possible.

## 6. Security boundaries

- **Argv, never shell**, for local engines; URL validation rejects
  leading `-` so a pasted "URL" cannot become a yt-dlp/gamdl flag.
- Phone-side shell strings go through `shell_quote()` (single-quote
  escaping); parent-dir creation is one quoted `mkdir -p`.
- `bridge` binds loopback only. Tokens live in 0600 files
  (`~/.gamdl/config.yml`, wrapper volume). Doctor output redacts nothing
  because it never prints values — keep it that way.
- wrapper-v2's HTTP API has **no auth** (`/session/credentials` exports
  session material). It must stay bound to `127.0.0.1:8080`; never expose
  it via LAN/VPN port-forward without an authenticating TLS gateway.
- Bulker must never embed Apple proprietary libraries, the APK, wrapper
  session volumes, or real tokens in this repo (see APPLE_ALAC.md).

## 7. Failure behaviour

- Engine non-zero exit → batch marked failed, files that *did* appear are
  still collected and offered for push; final exit code is non-zero.
- Missing gamdl/auth → Apple batch skipped with the exact fix
  (`gamdl auth`), other URLs still download.
- ALAC without reachable wrapper → loud warning up front; per-track
  fallback only if the user passed `--apple-priority alac,aac`
  (gamdl-side behaviour, bulker just forwards the flag).
- No adb device → push skipped/failed with files left in place; nothing
  is deleted on failure anywhere in `music`/`push`.
- EOF on stdin is treated as "done", never a hang in pipes/CI.

## 8. How to extend (the design contract)

Adding a new source or codec should touch only these seams:

1. **Routing:** extend the partition step in `download_batch`
   (`music.rs`) — one branch per engine, each branch owns its
   pre-flight check (like `gamdl_ready()`) and its argv.
2. **Option vocabularies:** `APPLE_CODECS` / `FORMATS` consts; parse()
   validates against them so typos fail before any subprocess runs.
   Never hardcode a codec/format string at the call site.
3. **Session accounting:** do not add marker files — reuse the
   before/after snapshot diff so batches can't double-count.
4. **Health:** add the dependency to `doctor` with the right
   required/optional call. If no live path uses it, it is optional.
5. **Tests:** pure helpers (parsing, quoting, classification, device
   resolution) get unit tests like the existing `music.rs` tests;
   subprocess behaviour is verified manually via `--dry-run`/doctor
   because engines and phones are not CI-friendly.

## 9. Architecture decisions (ADR-lite)

- **ADR-1 (2025, `712c14c`/`929282b`): CLI/TUI replaces the Axum web
  server.** The HTTP layer and worker pool were deleted; the download
  engine was deliberately *not* rewritten. Cost: leftover dead modules
  (`organizer`, `queue_organizer`, `perf`, `tag`, worker-era fields in
  `AppState`) that this audit now flags for deletion or rewiring.
- **ADR-2: `music.rs` is std-only synchronous code.** No async, no gum,
  no external crates for the hot path — prompts, snapshots and `adb`
  calls are trivially sequential, and boring code is the point.
- **ADR-3: doctor distinguishes required vs optional.** `aria2c` became
  optional in this branch because no live path invokes it (its only
  caller, `ytdlp::download_once`, is dead). Wrapper reachability is a
  warning, not a failure, because AAC works without it.
- **ADR-4: wrapper endpoint is read from gamdl's config.** Doctor probes
  the host/port parsed from `wrapper_url` instead of assuming
  `127.0.0.1:8080` (this branch). Default stays loopback:8080 in docs.

## 10. Verification matrix

| Claim | How verified | Result 2026-12-14 |
|-------|--------------|-------------------|
| Unit logic (classify, quote, device resolve, wrapper parse, bridge format, auth preference…) | `cargo test --manifest-path rust/Cargo.toml` | 18 passed pre-branch; +1 wrapper-URL test in this branch |
| Types/lints | `cargo clippy --all-targets` | compiles; **92 warnings**, overwhelmingly dead-code from ADR-1 leftovers — cleanup is P0 in FEATURES.md, not hidden here |
| Formatting | `cargo fmt --check` | **dirty** on `main` (trailing-whitespace etc.) — run `cargo fmt` in the cleanup branch, do not mix silently |
| Setup health | `bulker-rs doctor` | pre-fix: exit 1 (`aria2c` required-fail). Post-fix: required parts pass; wrapper/YT-auth/adb-device are warnings on this machine |
| Apple AAC download | `bulker-rs music <apple-url> --apple-codec aac --no-push` | manual; needs gamdl auth (present on audit machine) |
| Apple ALAC download | same with `--apple-codec alac` | **blocked on audit machine**: wrapper_url configured but nothing listening on the endpoint — see APPLE_ALAC.md |
| YouTube Premium check | `bulker-rs check <music-url>` | manual; exit code proves itag 774 availability for current auth |
| Push | `bulker-rs push --dry-run`, then real push | manual; needs a USB/Wi-Fi adb device |

CI note: `.github/workflows/rust.yml` only builds/releases on `v*` tags.
There is no test/clippy gate on push/PR — adding one is FEATURES.md P0.
