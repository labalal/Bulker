# Design, requirements, access patterns and profiling

This document answers four questions:

1. What are the functional and non-functional requirements?
2. How is the binary modular?
3. What are the data access patterns, and do we need SQLite or a RAM database?
4. How do we profile and improve performance without guessing?

## 1. Requirements

### Functional requirements

| ID | Requirement | Status |
|----|-------------|--------|
| FR1 | Guided first-run setup for browser cookies, download folder, formats, Apple quality, aria2c | Done (`setup.rs`) |
| FR2 | Download YouTube / YouTube Music through yt-dlp with browser cookies | Done, live account not tested here |
| FR3 | Download Apple Music through gamdl; AAC works with normal auth | Done, live account not tested here |
| FR4 | Apple ALAC Lossless and Hi-Res Lossless through wrapper-v2 | Done, wrapper not tested here |
| FR5 | Convert lossless ALAC/M4A/TrueHD/MLP/WavPack/PCM to FLAC with ffmpeg | Done, smoke-tested with ALAC |
| FR6 | Refuse lossy -> FLAC and never fake hi-res upscaling | Done, tested |
| FR7 | Persistent queue with retry, network pause and resume | Done |
| FR8 | Optional aria2c with balanced connections and rate limits | Done |
| FR9 | Optional wrapper start/stop/status/logs without deleting the Apple session | Done |
| FR10 | Optional adb push to phone | Done, no device tested here |
| FR11 | Health check (`doctor`) for tools, auth and wrapper | Done |
| FR12 | Local-only OpenTelemetry-style logs/metrics for debugging | Done (`telemetry.rs`) |
| FR13 | Linux, macOS, Windows, Nix, AUR, Alpine, Homebrew, CI | Packaging done; Nix/real package builds not verified here |

### Non-functional requirements

| ID | Requirement | Target / rule | Status |
|----|-------------|---------------|--------|
| NFR1 | Privacy | No telemetry leaves the machine. No cookies or tokens stored by Bulker. | Enforced: telemetry writes local JSONL only; no HTTP client |
| NFR2 | Honest audio quality | Source-native best quality. No lossy expansion, no automatic remaster. | Enforced in `audio.rs` |
| NFR3 | Small and fast | One small binary, no async runtime, no SQLite, no TUI framework | ~1 MB release binary; startup measured below |
| NFR4 | Reliability | Queue and config writes are atomic or fail cleanly; save queue only after success | Done |
| NFR5 | Modularity | One job per module; providers do not call each other | Done |
| NFR6 | Portability | Cross-platform paths, `~` expansion, Windows executable lookup, portable release binary | Done; Windows build not run locally |
| NFR7 | Security | `#![forbid(unsafe_code)]`, no shell for yt-dlp/gamdl/ffmpeg/docker, loopback-only wrapper warning | Done |
| NFR8 | Maintainability | `cargo fmt`, clippy `-D warnings`, unit tests in CI | Passed locally |
| NFR9 | Observability | Local spans, metrics and logs for CLI and external calls | Done |
| NFR10 | User experience | Simple prompts, clear errors, no secrets printed | Done |
| NFR11 | Packaging | AUR, Homebrew, Alpine, Nix, installers | Metadata done; release hashes still placeholders |

## 2. Modularity

The binary is modular by **job**, not by framework. Modules have a one-way
dependency direction:

```
main.rs              CLI parsing, menu, command spans
  |
  +-- setup.rs       guided setup, doctor, config editing
  +-- engine.rs      URL validation, option parsing, provider routing
  |     +-- youtube.rs   yt-dlp adapter
  |     +-- apple.rs     gamdl adapter
  |           +-- audio.rs    ffprobe/ffmpeg lossless rules
  |           +-- wrapper.rs  wrapper-v2 status/control
  +-- queue.rs       in-memory queue + atomic queue.txt persistence
  +-- push.rs        adb adapter
  +-- telemetry.rs   local JSONL spans/metrics/logs
  +-- config.rs      TOML config and path rules
  +-- util.rs        PATH lookup, process runner, file scan
```

Rules that keep it modular:

- A provider module does one job: build arguments and run its external engine.
- `engine.rs` is the only router. Providers never call each other.
- `audio.rs` owns the quality rule. Other modules cannot bypass it.
- `util.rs` is the only place that starts external processes. This gives one
  place for telemetry, error messages and Windows PATH handling.
- `config.rs` owns path rules. Every file path goes through it, including `~`.
- `telemetry.rs` is local-only. It has no network code.
- There is no daemon, web server, database or plugin loader. The client only
  runs this one binary.

Do not add traits or a plugin system for only two providers. That adds code
without a user benefit. Add a new provider only when a real third source
exists.

## 3. System design principles used

- **Thin wrapper, proven engines:** yt-dlp, gamdl, wrapper-v2 and ffmpeg do the
  hard work. Bulker handles setup, routing, quality rules and safety.
- **Single responsibility:** one module, one reason to change.
- **Fail safe:** atomic queue writes; remove a converted source only after
  ffmpeg succeeds; refuse lossy conversion by default.
- **Local-first privacy:** cookies stay in the browser; Apple auth stays in
  gamdl/wrapper; telemetry stays in a local file.
- **Explicit state:** state is plain files (`config.toml`, `queue.txt`,
  `telemetry.jsonl`) that a user can read and back up.
- **No hidden network:** Bulker itself makes no HTTP requests for telemetry.
  Only the external tools contact their music sources.
- **Measure before changing:** performance work uses local spans and timings.

## 4. Access patterns

| Data | Size | Read pattern | Write pattern | Store |
|------|------|--------------|---------------|-------|
| Config | a few KB | once per command | setup / `config set` | `config.toml` |
| Queue | tens of URLs | load once for `queue run` | atomically after add/remove/clear and after each success | `queue.txt` + in-memory `Vec` |
| Telemetry | grows to 5 MB | `telemetry tail N` reads the file | append one line per span/metric/log; rotate to `.1` at limit | `telemetry.jsonl` |
| Audio | MB to GB | streamed by yt-dlp/gamdl/ffmpeg | written by external tools | disk |
| Apple session | small | read by gamdl/wrapper | written by gamdl/wrapper | external tools |

Key facts:

- Bulker never loads audio into RAM. Subprocesses stream it to disk.
- The queue is a small ordered list. There are no joins, indexes, random
  lookups or concurrent writers.
- Telemetry is append-only and bounded by rotation.
- Most "data" is audio on disk, not database rows in RAM.

### Do we need SQLite or a second RAM database?

No, not for the current app.

- `queue.txt` plus an in-memory `Vec` is faster and simpler than SQLite for a
  list of URLs. It also works on every OS with no native library.
- A 100 MB RAM database would waste memory. Bulker does not hold audio or large
  metadata in memory.
- A two-database design (disk SQLite + RAM SQLite) would add two sources of
  truth and sync bugs for no measured gain.
- Add one SQLite database only if a real history/search feature appears. Then
  use SQLite WAL on disk, write only after a download succeeds, and add a small
  bounded in-memory cache only if profiling shows a need. Never store cookies,
  tokens or full authenticated URLs.

## 5. Telemetry and debugging

`telemetry.rs` writes OpenTelemetry-style records as JSON Lines:

- `span`: `trace_id`, `span_id`, `parent_span_id`, `name`, timestamps,
  `duration_ms`, `status`, attributes.
- `metric`: `name`, `value`, `unit`, attributes.
- `log`: timestamp, severity, message, attributes.

It records:

- one root `cli.command` span per command;
- one `process.exec` span per external process (program name and argument
  count only, never argument values);
- `download.batch`, `provider.download_ms`, `queue.run`, `convert.duration_ms`
  and doctor failure logs.

Commands:

```sh
bulker-rs telemetry path        # where the file is
bulker-rs telemetry tail 50     # last 50 JSONL records
bulker-rs telemetry clear       # remove local telemetry
bulker-rs config set telemetry false
```

Environment overrides:

- `BULKER_TELEMETRY=0|1`
- `BULKER_TELEMETRY_FILE=/path/file.jsonl`

Privacy rules:

- No network exporter. No OTLP endpoint. No provider account.
- Do not log cookies, tokens, headers, or full URLs.
- The file lives next to `config.toml` with mode `0600` on Unix.
- Rotation keeps one backup (`telemetry.jsonl.1`), default limit 5 MB.

This is a small local subset of OpenTelemetry data fields, not a full SDK.
That keeps the binary small and fast while keeping logs and metrics easy to
read or convert for an external viewer if a user wants one.

## 6. Performance and profiling

Measured on the development machine with a release build:

- `bulker-rs --version`: about 1.55 ms median before telemetry, about 1.16 ms
  median after telemetry over 80 runs (same machine; treat the difference as
  noise, not a speedup).
- Release binary: about 1.0 MB (974 KB before telemetry, 1014 KB after).

A "10x overall" claim would be dishonest. Real elapsed time is mostly network
and external tools (`yt-dlp`, `gamdl`, `ffmpeg`, `aria2c`). Bulker's own work
is process startup, argument building and tiny file reads. The honest goal is:
fast startup, no duplicate work, and no wasted memory.

What changed for speed and simplicity:

- Queue loads once into memory and saves only on change/success.
- No SQLite, async runtime, HTTP client or TUI framework.
- mimalloc allocator and release LTO/strip profile.
- Telemetry is opt-out and skipped for `--version`/help.
- All file writes are small; audio I/O is done by streaming external tools.

How to profile further:

```sh
# Local spans and durations for calls
bulker-rs telemetry tail 100
# JSONL can be piped to jq or any OpenTelemetry-style viewer

# CPU profile with symbols
cargo build --manifest-path rust/Cargo.toml --profile release-with-debug
perf record -g ./rust/target/release/bulker-rs doctor
perf report

# Startup timing
hyperfine './rust/target/release/bulker-rs --version'
```

Change code only when a measurement shows a problem. Do not add a RAM cache or
database before the access pattern needs it.
