# Bulker

Cross-platform music downloader wrapper for **YouTube Music / YouTube** and
**Apple Music**. It uses proven external engines instead of reimplementing
them:

| Job | Engine |
|-----|--------|
| YouTube search, playlists, cookies, audio | **yt-dlp** (browser cookies) |
| Apple Music streams and codecs | **gamdl** (external, optional) |
| Apple lossless licence contexts | **wrapper-v2** (local Docker service) |
| Audio extraction and lossless FLAC | **ffmpeg** + **ffprobe** |
| Faster downloads | **aria2c** (optional, balanced 16 connections) |
| Phone transfer | **adb** (optional) |

Bulker itself is a small Rust CLI/TUI: setup, routing, quality rules, queue,
rate limiting, wrapper control, and health checks.

## Quality rule (important)

Bulker downloads the **best quality from the source**. It does **not**
upscale or fake-remaster music.

- Apple Music: AAC 256 kbps, Lossless ALAC, Lossless 24-bit/48 kHz, **Hi-Res
  Lossless 24-bit/192 kHz**, or Dolby Atmos (`atmos`) when available.
- YouTube Music: rewritten to `music.youtube.com` so Premium Opus (~256 kbps,
  itag 774) is available with a signed-in browser.
- `convert` to FLAC works only on **lossless** input (`alac`, `flac`, PCM,
  `truehd`/MLP, WavPack). It refuses MP3/AAC/Opus because FLAC cannot restore
  lost detail.
- No automatic remaster filters. See [docs/AUDIO_QUALITY.md](docs/AUDIO_QUALITY.md).

## Install

### Linux / macOS

```sh
curl -fsSL https://raw.githubusercontent.com/labalal/Bulker/main/install.sh | sh
# or clone and run: ./install.sh
```

Runtime tools: `yt-dlp` and `ffmpeg` are required. `aria2`, `adb`, and
`gamdl` are optional.

### Windows

```powershell
powershell -ExecutionPolicy Bypass -File .\install.ps1
# installs to %LOCALAPPDATA%\Bulker\bin and runs setup
```

Install runtime tools with winget:

```powershell
winget install yt-dlp.yt-dlp Gyan.FFmpeg
winget install aria2.aria2        # optional
```

### Nix / NixOS

```sh
nix build .#default          # builds rust/ with pinned rust/Cargo.lock
./result/bin/bulker-rs setup
nix develop                  # dev shell with Rust, yt-dlp, ffmpeg, aria2
```

### Arch Linux (AUR)

`packaging/aur/PKGBUILD` builds version 1.3.0-beta.2 from the tagged source archive.
See [docs/RELEASING.md](docs/RELEASING.md) for publishing steps.

### macOS (Homebrew tap)

The formula is in `packaging/homebrew/bulker.rb` and the tap repository is
`labalal/homebrew-bulker`. Update the two release hashes after tagging.

## First run

```sh
bulker-rs            # first run opens the TUI setup screen
bulker-rs setup      # optional line-based walkthrough
```

The TUI setup saves `config.toml` and later runs open the menu directly.

The walkthrough asks for:

1. The browser signed in to YouTube Music (yt-dlp reads its cookies directly;
   Bulker never copies or prints them).
2. The download folder and default YouTube format.
3. Apple Music quality; for ALAC / Hi-Res Lossless it walks through gamdl and
   wrapper-v2 setup.
4. Optional aria2c with balanced connections.

Then check everything:

```sh
bulker-rs doctor
bulker-rs doctor --online     # also tests YouTube extraction
```

## Usage

```sh
bulker-rs                         # guided menu
bulker-rs music "https://music.youtube.com/watch?v=..." --format opus
bulker-rs music "https://music.apple.com/..." --apple-codec alac-hires
bulker-rs music URL --apple-priority alac-hires,alac-lossless,alac,aac
bulker-rs music URL --to-flac     # lossless transcode of new Apple .m4a only
bulker-rs music URL --aria2c      # route through aria2c if installed
bulker-rs music URL --allow-duplicates  # re-download / overwrite existing files

bulker-rs queue add URL...        # persistent queue
bulker-rs queue list
bulker-rs queue run               # pauses and retries on network failure
bulker-rs queue run --attempts 3 --pause 30

bulker-rs convert --replace FILE_OR_FOLDER   # lossless ALAC/M4A/TrueHD -> FLAC

bulker-rs wrapper status          # wrapper-v2 endpoint, session, containers
bulker-rs wrapper start           # docker compose up -d
bulker-rs wrapper auth            # relogin: Apple ID + 2FA through wrapper-v2
bulker-rs wrapper stop            # stops only; keeps Apple session volume

bulker-rs push --dry-run          # optional adb push
bulker-rs push --device SERIAL --dest /storage/emulated/0/Music
# TUI Download screen: Phone (adb) card -> auto push, custom phone dir, p = push now
# TUI Download screen: r toggles re-download / allow duplicates (off by default)

bulker-rs config show
bulker-rs config set browser firefox
bulker-rs config set rate_limit_kib 4096
bulker-rs config set telemetry false
bulker-rs config set theme apple        # Apple Music palette; youtube = red

bulker-rs telemetry path          # local JSONL spans/metrics/logs
bulker-rs telemetry tail 50
bulker-rs telemetry clear
```

### Config

One TOML file, no secrets stored:

- Linux: `$XDG_CONFIG_HOME/bulker/config.toml` (default `~/.config/bulker/config.toml`)
- Windows: `%APPDATA%\Bulker\config.toml`
- Queue: `queue.txt` next to `config.toml`

Cookies stay in the browser. Apple credentials stay in gamdl / wrapper-v2.
A leading `~` in `download_dir`, `wrapper_dir`, cookies/plugin paths and
`--dir` is expanded to your home folder.

### Local telemetry

`telemetry.jsonl` sits next to `config.toml`. It stores OpenTelemetry-style
spans, metrics and logs for local debugging only. Bulker has no network
exporter and never sends it to any provider. It records program names and
durations, not argument values, cookies or tokens. Turn it off with
`bulker-rs config set telemetry false` or `BULKER_TELEMETRY=0`.

## Repository layout

```
rust/          single Rust crate (no parallel v2 crate)
docs/          architecture, audio quality, user guide, releasing
packaging/     AUR, Alpine, Homebrew formulas
flake.nix      Nix package and dev shell
install.sh     Linux/macOS installer
install.ps1    Windows installer
.github/       GitHub CI + release workflows
.forgejo/      Codeberg CI workflow
```

No Python or HTML code is shipped in this repository. `gamdl` is an optional
external tool; wrapper-v2 is an external Docker service.

## Docs

- [docs/USER_GUIDE.md](docs/USER_GUIDE.md)
- [docs/AUDIO_QUALITY.md](docs/AUDIO_QUALITY.md)
- [docs/EQ_PROCESSING.md](docs/EQ_PROCESSING.md) — EarPods USB-C limits and safe EQ without root
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- [docs/DESIGN.md](docs/DESIGN.md) — requirements, modularity, access patterns, profiling
- [docs/RELEASING.md](docs/RELEASING.md)
