# Bulker — Feature audit: have / can build / actually need / already exists

Audit date: 2026-12-14, branch `feat/system-design-audit` off
`main` @ 1.2.0-beta.5. Method: every claim below was checked against the
**code that is reachable from `main.rs`**, not against README prose
(the README's architecture section still describes the web server
removed in `929282b`). Legend: ✅ live · ⚠️ exists but unreachable/partial ·
❌ missing · ♻️ already provided by an upstream tool (don't rebuild).

## 1. What you already have (✅ live, verified in code)

| Feature | Command / entry | Notes |
|---------|-----------------|-------|
| Interactive download loop (paste URLs → download → one push prompt) | `bulker-rs music` | Shell-script-faithful; EOF-safe for pipes |
| Batch download from argv | `bulker-rs music <URL…>` | `--format`, `--apple-codec`, `--apple-priority`, `--segments`, `--dir`, `--push/--no-push` |
| Apple Music via gamdl | Apple URLs in `music` | 13 codecs validated (`aac`…`alac-hires`), priority fallback forwarded to gamdl, `--segment-concurrency` mapping. ALAC *routing* exists; ALAC *delivery* needs wrapper-v2 running (APPLE_ALAC.md) |
| General/YouTube download via yt-dlp | other URLs in `music` | `flac|opus|mp3|m4a`, `--audio-quality 0`, auth via browser cookies → cookies.txt, plus PO-token plugin dir. Optional `--aria2c`: route through aria2c at N parallel connections/file (`ARIA2C_CONNECTIONS`, default 16) with resume; warns + falls back if aria2c is missing |
| Mixed batches | `music` partition step | Apple and non-Apple URLs in one invocation each go to the right engine |
| Session file accounting | snapshot diff in `music.rs` | No marker files, no double counting |
| Push to phone over adb | `bulker-rs push [DIR]` | Folder picker, device picker, internal/SD/custom dest picker, `--sync`, single-batch `mkdir`, `--dry-run` |
| Setup health check | `bulker-rs doctor` | Exit 1 only on required failures; wrapper endpoint now parsed from config (this branch) |
| Browser-extension pairing | `bulker-rs bridge` + `extensions/browser/` | Loopback `127.0.0.1:37645`; writes YouTube `cookies.txt` + gamdl token entries |
| Library catalog listing | `bulker-rs songs` | SQLite `songs` table: count, GiB, per-song kbps/itag/path |
| Premium quality proof | `bulker-rs check <url>` | Exit 0 iff itag 774 Opus ≥250 kbps available to current auth |
| No-args TUI menu | `bulker-rs` | 1 download · 2 push · 3 library · 4 bridge · 5 doctor |
| Archive browser (selection only) | `bulker-rs archive-tui` | Scans archive dir w/ lofty tags, multi-select. Actions are TODO stubs |
| Plugin browser | `bulker-rs plugin-tui` | Lists TOML plugins from `plugins_example/` layout; manager itself is dead-wired (below) |
| Persistent resumable queue | `bulker-rs queue add/list/run/remove/clear` | JSONL queue (`queue.jsonl`); per-item persist during `run` so interrupts resume cleanly; `--file` import with dedupe/validation |
| Queue-from-file (enqueue only, legacy) | `bulker-rs queue-from-file <ids.txt>` | Resolves IDs and inserts `items` rows — nothing downloads them; superseded by `queue` above |
| Packaging | `install.sh`, Homebrew/AUR/APKBUILD/deb, tag-triggered release CI | Linux x86_64 + macOS arm64 binaries with checksums |

## 2. Exists on disk but NOT working (⚠️ decide: wire it or delete it)

These generate most of the 92 clippy warnings. They are the cost of
ADR-1 (server removal without engine cleanup):

| Dead/partial piece | Where | Reality |
|--------------------|-------|---------|
| yt-dlp+aria2c pipeline w/ progress streaming, retries | `ytdlp::download_once`, `aria2_args` | Never called. Live path calls yt-dlp directly. This is why `aria2c` must not be a doctor *failure* |
| Tagging pipeline (thumbnail shrink + lofty embed + organise) | `tag::finalize_pipeline` | Never called → downloads are **untagged**, flat in `~/MusicDownloads` |
| Artist canonicalisation (MusicBrainz, `Long_Form/`, alias cache) | `organizer.rs` | Never constructed |
| Priority queue, dedup trie, quality scoring | `queue_organizer.rs`, `perf.rs` | Constructed into `AppState`, fields never read |
| Worker pool / queue consumption | `AppState` fields, `db` priority/fingerprint methods | Removed with server; `queue-from-file` writes into a queue nobody drains |
| Plugin dispatch on download | `plugin::PluginManager::dispatch_song_downloaded` | Registered template plugin; no live caller. `plugins_example/` (lastfm/plex/spotify) are examples, not features |
| Filename/URL security validators | `security.rs` | Tested, but production validation is `music.rs::valid_url` — two implementations of one idea |
| Archive TUI actions | `tui.rs:315-323` | Delete/move/export are explicit TODOs; only selection works |
| Phone low-bitrate scan | was `adb_scanner.rs` | **Removed** in `f378b68`; README still lists `phone-scan`/`phone-list` — stale docs |
| Web UI + HTTP API | was Axum server | **Removed** in `929282b`; README architecture/API sections are stale |

## 3. What you actually need (priority order)

### P0 — before any new feature

1. **Make ALAC real or stop implying it works.** Run the
   `docs/APPLE_ALAC.md` runbook (wrapper-v2 Docker + build-1109 package),
   then prove one track end-to-end and verify with `ffprobe` (sample
   rate/bit depth in a `.m4a`/ALAC stream). Until the wrapper answers on
   the configured endpoint, `--apple-codec alac` is a warning path.
2. **Decide the dead-code question (one deletion-or-wiring pass).**
   Either (a) wire `tag.rs`/`organizer.rs` into the live `music` path so
   downloads are tagged + organised again, or (b) delete
   `organizer.rs`, `queue_organizer.rs`, `perf.rs`, `tag.rs`,
   `security.rs`, dead `ytdlp` functions and the unused `AppState`
   fields/tables. Half-kept code is the worst option: it costs 92
   warnings on every build and misleads every reader (README included).
3. **`cargo fmt` the tree and gate it.** `fmt --check` is dirty on
   `main`. Add a push/PR workflow (fmt --check + clippy -D warnings +
   cargo test); today CI only fires on `v*` tags, so regressions land
   silently.
4. **Fix stale README sections** (web server, `phone-scan`,
   `download_once` pipeline) or replace them with pointers to
   `docs/SYSTEM_DESIGN.md`. Docs that describe removed features are a
   bug users will trip over.
5. **Remove the hardcoded phone serial** `21d81470` (`music.rs`
   `DEFAULT_SERIAL`) or scope it behind an env/example config. It is
   one person's hardware ID baked into a published binary.

### P1 — worth building next

6. **Batch receipt/manifest** (`music --receipt <file.json>`): per-URL
   engine, codec/format requested vs delivered (`ffprobe` sample rate,
   bit depth, duration, size), exit status, pushed Y/N. Turns "did ALAC
   actually arrive?" from folklore into a file. Small, std-only, fits
   the snapshot-diff design.
7. **Resolve `queue-from-file`**: either make it hand the resolved URLs
   straight to `download_batch` (delete the `items` dead end) or remove
   the command. A queue nobody drains is a trap.
8. **Archive TUI actions**: implement the three TODOs (delete w/
   confirm, move-to-organised, export list) — this is where the dead
   `organizer.rs` could finally earn its keep, if P0-2 keeps it.
9. **Tests for the seams**: bridge payload parsing (partially tested),
   `db::list_songs` on a temp DB, wrapper-URL parsing (added this
   branch), `parse` flag validation. Engines/adb stay manual (see
   SYSTEM_DESIGN §10).
10. **Doctor canary for ALAC**: optional `doctor --alac-probe <url>`
    that runs gamdl's stream selection for one track without
    downloading media, so "wrapper up?" becomes "ALAC licence granted?".

### P2 — only if a real need shows up

11. Phone low-bitrate upgrade scan (the removed `phone-scan` idea) —
    rebuild only on top of the live `push` helpers, not by resurrecting
    `adb_scanner.rs` wholesale.
12. Spotify/Last.fm/Plex sync — the `plugins_example/` TOML sketches.
    Only after P1-8 wires plugin dispatch into a live path; until then
    these are documentation, not features.
13. Resumable multi-hour batch state (persist session between runs).
    The snapshot-diff model handles single runs well; cross-run resume
    is a different feature and should be designed separately.

## 4. Already exists elsewhere — do not rebuild (♻️)

| Need | Already handled by | Bulker's correct role |
|------|--------------------|-----------------------|
| Apple auth, stream URLs, codec tiers, per-track fallback, segmented parallel download/decrypt | gamdl 4.x | Validate flags, forward argv, classify failures |
| Lossless licence contexts (FairPlay/Temari), Apple session/2FA | wrapper-v2 1.x | TCP-probe its configured endpoint; never speak to Apple directly |
| YouTube search, playlists, format inventory, Premium itag selection, cookie/PO auth, audio extraction | yt-dlp (+ffmpeg) | Auth-args selection, output template, exit-code handling |
| Browser cookie extraction | extension `cookies` API + `bridge`, or yt-dlp `--cookies-from-browser` | Pairing endpoint + file writing only |
| Phone transfer + incremental sync | `adb push --sync` | Destination/device picking, relative-path preservation |
| Audio tagging primitives | lofty (already a dep) inside dead `tag.rs` | Reuse if P0-2(a), delete if P0-2(b) — no third implementation |
| Artist-name truth | MusicBrainz (dead `organizer.rs` already queries it) | Reuse or delete; don't write a second canonicaliser |
| Metadata DB | SQLite via existing `db.rs` | Add tables only for live paths (e.g. receipts, P1-6) |

## 5. Verification record (2026-12-14, audit machine)

- `cargo test --manifest-path rust/Cargo.toml` — **18 passed, 0 failed**
  (pre-branch); +1 wrapper-URL test added in this branch → 19 expected.
- `cargo clippy --all-targets` — compiles with **92 warnings**
  (dead-code dominated; see §2). Not clean.
- `cargo fmt -- --check` — **fails** (whitespace diffs across files).
- `gamdl --version` — 4.1.3; `~/.gamdl/config.yml` has token + cookies +
  `wrapper_url` set (values redacted, never committed).
- `bulker-rs doctor` (pre-fix binary) — exit 1: `aria2c` required-fail
  (wrong: unused by live paths), wrapper WARN (configured but nothing
  listening), YouTube-auth WARN, no adb device. Post-fix: aria2c is a
  warning and the wrapper probe uses the configured host/port.
- ALAC live test — **PASSED 2026-12-14**: exact 1109 bundle acquired
  (hash pre-check vs profile: all PASS), wrapper built (`--arch
  x86_64`) and started, login authenticated after browser-2FA +
  retry + `/session/challenge` (first attempts hit the worker's
  `unhandled_dialog` limitation for SMS-2FA accounts). Coldplay
  *Yellow* downloaded through Bulker as genuine ALAC
  (44.1 kHz/16-bit, ffprobe-verified). Bulker now forces
  `--auth-mode wrapper` for ALAC labels. See APPLE_ALAC.md
  ("Verified working").
- aria2c (`music --aria2c`) — **verified end-to-end 2026-12-14**:
  mise cannot provide aria2c (not in its registry; upstream ships no
  prebuilt Linux binary), so 1.37.0 was built from source into
  `~/.local/bin` (one-line nettle ≥3.10 `digest()` patch). Smoke test:
  Big Buck Bunny via `bulker-rs music --aria2c` downloaded 29 MiB at
  CN:16 and extracted to `.opus`; `doctor` reports aria2c `[PASS]`.
  System alternative: `sudo pacman -S aria2`. The binary itself is
  deliberately not vendored into this repo.
