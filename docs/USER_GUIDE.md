# Bulker — user guide: login once, download in best quality

For end users. Maintainer shipping checklist is at the bottom.
Technical details: `SYSTEM_DESIGN.md` (how it works),
`APPLE_ALAC.md` (Apple lossless/wrapper), `FEATURES.md` (audit).

## 1. Install

```bash
# Linux/macOS user install (adds yt-dlp, ffmpeg, aria2, adb; gamdl optional):
curl -fsSL https://raw.githubusercontent.com/labalal/Bulker/v1.2.0-beta.5/install.sh | sh -- --with-gamdl

# or Homebrew:  brew tap labalal/bulker && brew install bulker
```

Then run the health check — it tells you exactly what is missing and how to fix it:

```bash
bulker-rs doctor
```

## 2. Login to YouTube Music (pick ONE way)

**Way A — browser extension (easiest, recommended):**

1. Load the extension from `extensions/browser/` (Chromium: `chrome://extensions` → Developer mode → Load unpacked; Firefox: `about:debugging` → Load Temporary Add-on).
2. Sign in to YouTube Music in that browser.
3. In a terminal run: `bulker-rs bridge`
4. Click **🍪 Send YouTube cookies** in the extension popup. Done — Bulker manages `cookies.txt` for you.

**Way B — borrow your browser profile (no extension):**

```bash
export YT_COOKIES_FROM_BROWSER=firefox   # or chrome/brave/edge…, must be signed in there
```

**Way C — advanced:** export a Netscape `cookies.txt`, or install the
bgutil PO-token provider and set `YTDLP_PLUGIN_DIR` (see README).

Verify YouTube Premium quality (256 kbps Opus, itag 774):

```bash
bulker-rs check "https://music.youtube.com/watch?v=VIDEO_ID"
# → [PREMIUM OK] means best quality is available
```

## 3. Login to Apple Music

**AAC (256 kbps) — simple:**

```bash
uv tool install "gamdl[widevine]"   # if gamdl is not installed yet
gamdl auth                          # sign in with your Apple ID in the browser flow
```

AAC downloads now work.

**ALAC lossless (optional, advanced):** lossless licences require the
wrapper-v2 service (local Docker) plus one exact Apple Music build
file (3.6.0-beta build 1109, obtained from your own device/archive —
see `APPLE_ALAC.md` for the full, honest sourcing story and runbook).
After the wrapper is running you log in **on your own machine only**:

```bash
curl -X POST http://127.0.0.1:8080/session/login -H 'Content-Type: application/json' \
  -d '{"username":"YOUR_APPLE_ID_EMAIL","password":"YOUR_PASSWORD"}'
# Apple texts a 6-digit code to your trusted number → submit it:
curl -X POST http://127.0.0.1:8080/session/challenge -H 'Content-Type: application/json' \
  -d '{"challenge_id":"1","code":"123456"}'
```

Tips learned the hard way (2026-12-14): if login fails with
`unhandled_dialog`, first complete a normal sign-in (including its
2FA code) at music.apple.com in your browser, then retry the wrapper
login. Never type your password or code into chats/logs — only your
own terminal. `bulker-rs doctor` shows `[PASS] wrapper-v2` when ready.

## 4. Download in highest quality

```bash
# YouTube Music / any URL — lossless-ish FLAc or best Opus:
bulker-rs music "https://music.youtube.com/watch?v=…" --format flac     # CD quality, large
bulker-rs music "https://music.youtube.com/watch?v=…" --format opus     # 256k Premium, small (best default)
bulker-rs music "https://music.youtube.com/watch?v=…" --format opus --aria2c   # faster single downloads

# Apple Music album/song/playlist:
bulker-rs music "https://music.apple.com/…" --apple-codec aac           # 256 kbps, no wrapper needed
bulker-rs music "https://music.apple.com/…" --apple-codec alac-hires    # best lossless tier (wrapper needed)
bulker-rs music "https://music.apple.com/…" --apple-priority alac,aac   # lossless when licensed, AAC fallback

# No URLs = interactive loop: paste lines → Enter to finish → one push prompt
bulker-rs music
```

Albums and playlists work with a single paste (34-track albums included).
Add `--no-push` to skip the phone prompt.

## 5. Where files go — organization & thumbnails

Everything lands in `~/MusicDownloads/` (override with `--dir`):

```text
MusicDownloads/
├── apple/
│   └── <Artist or Compilations>/<Album>/          ← Apple, via gamdl
│       └── 01 Song Title.m4a                      ← tags + cover art embedded
└── <Uploader (artist/channel)>/                    ← YouTube/general, via yt-dlp
    └── Song Title [video-id].mp3                  ← cover embedded for mp3/m4a/flac
```

- Apple files are tagged and carry cover art (players show artwork immediately).
- YouTube mp3/m4a/flac files get embedded thumbnails too. Opus files
  don't carry embedded pictures on this path (player may show no art).
- File names keep the source ID in `[…]` so re-downloads are obvious and deduped.

Push a folder (or just the new session files) to your phone:

```bash
bulker-rs push --dry-run   # preview
bulker-rs push             # folder + device pickers, SD-card support
```

## 6. Quick troubleshooting

| Symptom | Fix |
|---------|-----|
| `doctor` FAIL line | Follow its printed hint exactly; re-run `bulker-rs doctor` |
| YouTube `check` says NOT PREMIUM | Re-send cookies (bridge) or fix `YT_COOKIES_FROM_BROWSER`; confirm Premium account |
| ALAC: `DrmLicenseError` | You used token auth — via Bulker this is automatic now (`--auth-mode wrapper` is forced for ALAC); direct gamdl needs `--auth-mode wrapper` |
| ALAC login: `unhandled_dialog` | Browser-sign-in (with 2FA) first, then retry wrapper login (§3) |
| Wrapper down | AAC still works; start it with `docker compose up -d` in `~/wrapper-v2` for ALAC. Never `docker compose down -v` (deletes your saved login) |
| No phone found | Connect/unlock phone, USB debugging on; `bulker-rs push --dry-run` needs no phone |

## 7. Maintainer shipping checklist (safety)

Ship **only**: the `bulker-rs` binary, `install.sh`, packaging files,
browser extension, and docs (this repo). Releases are built by CI on
`v*` tags (Linux x86_64 + macOS arm64, checksums, prerelease flags).

**Never ship or commit:**

- The Apple Music `.apk`/`.apkm` package — every user supplies their own authorized copy.
- The built wrapper-v2 Docker image or its session volume — it embeds Apple libraries and your login.
- `~/.gamdl/config.yml` (holds tokens), `cookies.txt`, `.env` secrets, wrapper logs with session data.
- Test downloads containing account details in gamdl tracebacks.

Release smoke test: fresh install → `bulker-rs doctor` → YouTube
`check` → one AAC + one ALAC download → ffprobe verifies codec/rate
and embedded picture → `bulker-rs push --dry-run`.
