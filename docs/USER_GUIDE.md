# User guide

## 1. Install

**Linux/macOS**

```sh
curl -fsSL https://raw.githubusercontent.com/labalal/Bulker/main/install.sh | sh
```

**Windows** (PowerShell)

```powershell
powershell -ExecutionPolicy Bypass -File .\install.ps1
winget install yt-dlp.yt-dlp Gyan.FFmpeg
```

**Nix / NixOS**

```sh
nix build .#default
./result/bin/bulker-rs setup
```

**Required tools:** `yt-dlp`, `ffmpeg` (includes `ffprobe`).
**Optional:** `aria2` (faster downloads), Docker + wrapper-v2 (Apple
lossless), `adb` (phone push), `gamdl` (Apple Music, external tool).

Check:

```sh
bulker-rs doctor
```

## 2. Guided setup

```sh
bulker-rs setup
```

### YouTube Music

1. Sign in to <https://music.youtube.com> in Firefox, Chrome, Edge, Brave,
   Chromium, Vivaldi, Opera, or Safari.
2. Choose that browser in setup.
3. yt-dlp reads cookies from that browser directly. Bulker never writes or
   prints your cookies.
4. Test with `bulker-rs doctor --online`.

Default YouTube format is `opus` (best quality and small). `flac` is only a
container choice for the source audio; it does not make YouTube lossless.

### Apple Music lossless walkthrough

Apple AAC works with a normal gamdl login. Apple **ALAC Lossless** and **Hi-Res
Lossless** need wrapper-v2.

1. Install Docker Desktop (Windows/macOS) or Docker + compose (Linux).
2. Get the wrapper-v2 project and its Docker compose file. Point Bulker to it:

   ```sh
   bulker-rs config set wrapper_dir "/path/to/wrapper-v2"
   ```

3. Keep the wrapper on loopback (`http://127.0.0.1:8080`). Its API has no auth.
4. Start the wrapper:

   ```sh
   bulker-rs wrapper start
   bulker-rs wrapper status
   ```

5. Install gamdl once (external tool):

   ```sh
   uv tool install 'gamdl[widevine]'
   # or: pipx install 'gamdl[widevine]'
   ```

6. Sign in through the wrapper:

   ```sh
   bulker-rs wrapper auth
   ```

   This is a small JSON client for wrapper-v2: enter Apple ID email and
   password, then the 6-digit 2FA code when asked. Bulker does not save the
   password. If a 2FA challenge is already pending, `wrapper auth` resumes it.
   In the menu, option 4 shows wrapper status; press `a` to relogin.
7. Confirm the session is `authenticated`:

   ```sh
   bulker-rs wrapper status
   ```

8. Choose quality in setup: `alac-hires` (Hi-Res Lossless, up to 24-bit/192
   kHz), `alac-lossless`, `alac`, `aac`, or `atmos`.

Do not run `docker compose down -v`. The volume holds your Apple session.

## 3. Download

```sh
# YouTube Music / YouTube — best available audio
bulker-rs music "https://music.youtube.com/watch?v=..."

# Apple Music — Hi-Res Lossless (needs wrapper-v2)
bulker-rs music "https://music.apple.com/..." --apple-codec alac-hires

# Best tier available per track
bulker-rs music "https://music.apple.com/..." \
  --apple-priority alac-hires,alac-lossless,alac,aac

# Optional lossless .m4a -> FLAC for players without ALAC
bulker-rs music "https://music.apple.com/..." --apple-codec alac-hires --to-flac

# Faster downloads with aria2c (16 balanced connections by default)
bulker-rs music URL --aria2c
```

No URL starts the paste loop. Files go to:

- `~/MusicDownloads/apple/...` for Apple
- `~/MusicDownloads/<uploader>/...` for YouTube and other yt-dlp sites

Change the folder with `--dir DIR` or `config set download_dir DIR`. A leading
`~` is expanded to your home folder, for example `--dir ~/Music`.

## 4. Queue and network loss

```sh
bulker-rs queue add URL1 URL2
bulker-rs queue list
bulker-rs queue run
bulker-rs queue remove 2
bulker-rs queue clear
```

If the network stops, `queue run` pauses for `queue_pause_secs` (default 30)
and retries up to `queue_attempts` (default 3). Unfinished items stay in
`queue.txt`; run `bulker-rs queue run` later to resume.

By default the queue skips a URL that is already in the queue, and Apple/YouTube
downloaders skip files that already exist. In the TUI Download screen, press `r`
to turn on **Re-download / duplicates** (`allow_duplicates`; off by default).
Then existing files are overwritten (gamdl `--overwrite`, yt-dlp
`--force-overwrites`) and duplicate URLs can be queued. The Queue screen shows
a song label for each pasted URL and confirms with "Pasted — resolving and
showing song in queue". You can also pass `--allow-duplicates` to `music`.

## 5. Lossless conversion

```sh
bulker-rs convert song.m4a           # keeps original
bulker-rs convert --replace song.m4a # removes original after success
```

`convert` only accepts lossless codecs (`alac`, `flac`, PCM, `truehd`/MLP,
WavPack). It refuses MP3/AAC/Opus. See [AUDIO_QUALITY.md](AUDIO_QUALITY.md).
For EarPods USB-C and no-root EQ, see [EQ_PROCESSING.md](EQ_PROCESSING.md).

## 6. Phone push (optional)

```sh
bulker-rs push --dry-run
bulker-rs push
bulker-rs push --device SERIAL --dest /storage/emulated/0/Music
```

In the TUI Download screen, the **Phone (adb)** card controls auto push.
`←/→` turns auto push on or off; `Enter` edits the custom phone folder
(`phone_music_dir`, default `/storage/emulated/0/Music`); `p` pushes now.
When auto push is on, new downloads move to the phone after the download
finishes. Transfer uses batched `adb push --sync`, so unchanged files are
skipped and folders are kept on the phone.

## 7. Local telemetry and profiling

Bulker records local OpenTelemetry-style spans, metrics and logs in
`telemetry.jsonl` next to `config.toml`. It has no network exporter and never
sends this file to any provider. It records timings, program names, counts and
status; it does not record cookies, tokens or argument values.

```sh
bulker-rs telemetry path
bulker-rs telemetry tail 50
bulker-rs telemetry clear
bulker-rs config set telemetry false      # turn off
```

Use `telemetry tail` to see which call was slow. See [DESIGN.md](DESIGN.md) for
the profiling workflow and the queue/RAM-cache decision.

## 8. Config reference

```sh
bulker-rs config show
bulker-rs config path
bulker-rs config set KEY VALUE
```

| Key | Default | Meaning |
|-----|---------|---------|
| `browser` | empty | yt-dlp browser name, e.g. `firefox`, `chrome:Default` |
| `youtube_format` | `opus` | `opus`, `flac`, `mp3`, `m4a` |
| `youtube_cookies_file` | empty | fallback cookies.txt path |
| `ytdlp_plugin_dir` | empty | optional yt-dlp plugin directory |
| `apple_codec` | `aac` | `aac`, `alac`, `alac-lossless`, `alac-hires`, `atmos`, ... |
| `apple_priority` | empty | fallback list, e.g. `alac-hires,alac,aac` |
| `apple_to_flac` | `false` | transcode new lossless Apple `.m4a` to FLAC |
| `theme` | `auto` | terminal palette: `auto`, `apple`, `youtube` |
| `wrapper_url` | `http://127.0.0.1:8080` | wrapper-v2 endpoint (keep loopback) |
| `wrapper_dir` | auto-discover | folder with wrapper-v2 compose file |
| `download_dir` | `~/MusicDownloads` | output folder |
| `use_aria2c` | `false` | route yt-dlp through aria2c when installed |
| `aria2c_connections` | `16` | aria2c connections (1-32) |
| `rate_limit_kib` | `0` | cap KiB/s; 0 = no cap |
| `sleep_requests` | `1.0` | seconds between yt-dlp requests |
| `sleep_interval` | `2.0` | seconds between playlist items |
| `retries` | `10` | yt-dlp retries per download |
| `retry_sleep` | `5` | seconds between retries |
| `request_delay_ms` | `1500` | pause between queued items |
| `queue_attempts` | `3` | queue retries before stopping |
| `queue_pause_secs` | `30` | wait before each queue retry |
| `telemetry` | `true` | write local-only JSONL spans/metrics/logs |
| `telemetry_max_bytes` | `5242880` | rotate telemetry at this size |
| `adb_device` | auto | Android serial for push |
| `phone_music_dir` | `/storage/emulated/0/Music` | Custom music folder on the phone |
| `auto_push` | false | Push new downloads to the phone after download (TUI Download screen) |
| `allow_duplicates` | false | Re-download / overwrite existing files and allow duplicate queue URLs (TUI Download `r`) |
| `phone_music_dir` | `/storage/emulated/0/Music` | phone target folder |

`~` is expanded in `download_dir`, `wrapper_dir`, `youtube_cookies_file`,
`ytdlp_plugin_dir` and `--dir`.

## 9. Troubleshooting

| Symptom | Fix |
|---------|-----|
| `yt-dlp` missing | install yt-dlp and re-run `bulker-rs doctor` |
| YouTube is low bitrate | sign in to YouTube Music in the chosen browser; run `bulker-rs doctor --online`; use `--format opus` |
| Browser cookies fail | close the browser or use a profile: `bulker-rs config set browser "chrome:Default"` |
| Apple ALAC fails with licence error | wrapper-v2 not running or not logged in; `bulker-rs wrapper status`, `bulker-rs wrapper auth` |
| wrapper `logged_out` | run `bulker-rs wrapper auth`, enter Apple ID + password + 2FA |
| Apple lossless still silent in player | player lacks ALAC decoder; `bulker-rs convert --replace file.m4a` |
| `convert` refuses file | source is lossy; download lossless from Apple instead |
| Queue stopped | network or auth issue; fix, then `bulker-rs queue run` |
| aria2c missing | optional; install aria2 or use `--no-aria2c` |
| Need to debug a failed call | `bulker-rs telemetry tail 50` and check the `process.exec` span |
| Path saved as `~` literally | `config set` now expands `~`; re-run setup or set the absolute path |

## 10. Safety

- Do not commit or share `config.toml` secrets, cookies, gamdl config, wrapper
  data, or logs with tokens.
- Keep wrapper-v2 on `127.0.0.1`; never expose its port.
- Bulker never bundles Apple libraries or wrapper-v2 images.
