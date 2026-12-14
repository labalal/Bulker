# Apple Music ALAC via gamdl + wrapper-v2 — diagnosis and runbook

Bulker does **not** decrypt Apple DRM and must never try to. The split is:

- **gamdl** (your machine, already installed) — authenticates, selects the
  song stream (AAC / ALAC tier), downloads segments in parallel, and
  decrypts media locally.
- **wrapper-v2** (local Docker service) — supplies the authenticated
  Apple session plus FairPlay/**Temari decryption contexts** (`/context`,
  `/key`) that a plain token/Widevine login cannot provide. Apple refuses
  lossless licences without it; AAC works with cookies/token alone.
- **Bulker** — routes Apple URLs to gamdl with `--song-codec` /
  `--song-codec-priority`, warns when ALAC is requested without a
  configured wrapper, and probes the wrapper endpoint in `doctor`.

## Diagnosis on the audit machine (2026-12-14)

| Check | Result |
|-------|--------|
| `gamdl --version` | 4.1.3 ✅ (`rip --help` lists `alac`, `alac-lossless`, `alac-hires`, `--song-codec-priority`, `--segment-concurrency`, `--auth-mode wrapper\|cookies\|media-user-token`) |
| `~/.gamdl/config.yml` | `media_user_token`, cookies path, **and** `wrapper_url: http://127.0.0.1:8080` are set ✅ (values are secrets — 0600 file, never commit/print) |
| Wrapper listener | ❌ nothing on `127.0.0.1:8080` (`curl` → connection refused; `ss -tlnp` shows no :8080) |
| wrapper-v2 checkout | ❌ none found under `$HOME` (maxdepth 3) |
| Apple Music build-1109 package | ❌ no `.apk`/`.apkm` found under `$HOME` (maxdepth 4) |
| Docker access | ❌ `docker ps` → permission denied on `/var/run/docker.sock`; user is not in the `docker` group, and there is no passwordless sudo in this session |
| `bulker-rs doctor` | gamdl auth PASS; wrapper WARN *"not reachable"* — matches the table above |

**Conclusion:** the Bulker/gamdl side is correctly wired. ALAC cannot work
until a wrapper-v2 service is actually running at the configured URL,
which needs (1) your locally-held Apple Music **3.6.0-beta build 1109**
package (upstream does not and cannot ship it), (2) a wrapper-v2 checkout,
and (3) working Docker access. This is a machine-setup task, not a code
change — the runbook below is the whole fix.

### Update — phone connected, checked against the pin (2026-12-14, later)

- Phone connected over adb: Samsung **SM-A176B** (`RZCY812PJXK`).
- Installed Apple Music: **versionName 7.0.3, versionCode 1626** —
  splits are `base.apk` + `split_config.arm64_v8a.apk` +
  `split_config.xxhdpi.apk`. This does **not** match the pin.
- `~/wrapper-v2` now exists (`main` @ `c87379d`, up to date with
  origin). Its `profiles/` contains **only** `apple-music-1109-arm64-v8a`
  and `apple-music-1109-x86_64` (`"version": "3.6.0-beta", "build": 1109`,
  pinned base/split manifest SHA-256s and per-library SHA-256s). There is
  no 7.0.3 profile — extracting the phone's current build would fail
  `prepare_rootfs.py` verification, so nothing was pulled.
- Docker is still permission-denied for this user (not in the `docker`
  group; no passwordless sudo), independent of the version blocker.

Remaining user-side actions, in order: (1) obtain an authorized copy of
the exact **3.6.0-beta build 1109** package; (2) `sudo usermod -aG
docker "$USER"` and re-login, verify with `docker ps`. After both, the
rest is mechanical: pull splits → bundle `.apkm` → `build-docker.sh` →
`docker compose up -d` → health checks → your login+2FA → ALAC test
download with `ffprobe` proof.

**Variant selection (if sourcing the file from an APK archive):**
build **1109** corresponds to exactly one listed variant —
`3.6.0-beta BUNDLE 4 S, build 1109, 17 Jun 2021, arm64-v8a + x86_64,
160–480dpi`. Neighbouring builds (1090/1095/1108/1111/1112/1114/1115)
fail the profile hashes regardless of ABI/DPI fit. The 1109 bundle
matches the connected SM-A176B (arm64-v8a; density 450 physical /
420 override, xxhdpi bucket ≤ 480) and additionally contains an
x86_64 split, enabling the upstream-validated `--arch x86_64` wrapper
build instead of the live-unverified arm64 one. If the bundle file is
downloaded directly to the PC it does not need to be installed on the
phone at all — pass the `.apkm` to `build-docker.sh`.

### Verified working (2026-12-14, later same day)

1. **File acquired and pre-verified:** the 1109 BUNDLE 4 `.apkm`
   (base + arm64_v8a + x86_64 + mdpi/xxhdpi splits) was downloaded to
   `~/Downloads`. A host-side check reproduced the profile pins
   exactly: base/split manifest SHA-256 and all 17 Apple library
   SHA-256s matched `apple-music-1109-x86_64.json` → PASS before any
   Docker work.
2. **Docker access:** user added to the `docker` group
   (`sudo usermod -aG docker`); agent shells used `newgrp docker`
   to pick the group up without a re-login (`sg` is not installed;
   user's shell is fish, so scripts must be handed to `bash`
   explicitly under newgrp).
3. **Build + start:** `./tools/build-docker.sh <bundle>.apkm --arch
   x86_64` → `docker compose up -d`. `/health` ok (1.0.1), `/info`
   profile `apple-music-1109-x86_64`, bound `127.0.0.1:8080`.
4. **Login (the dialog bug and its workaround):** first login
   attempts failed with `authentication_failed` /
   `session.auth_diagnostic … callback_failure=unhandled_dialog,
   unmatched_dialogs=1, hsa2_requested=false` — the worker's dialog
   handler only answers the `"Sign In"` dialog (see
   `native/session.cpp` `dialog_impl`); SMS-2FA accounts without a
   trusted Apple device hit an extra dialog first. The account's
   credentials were correct (browser sign-in reached the SMS 2FA
   step). After **completing browser 2FA at music.apple.com** and
   retrying, login reached `{"kind":"two_factor","status":
   "challenge","challenge_id":"1"}`; submitting the SMS code via
   `POST /session/challenge` produced `session.authenticated`
   (`/session` → `{"state":"authenticated", …}`).
5. **First ALAC attempt failed for a different reason:**
   `DrmLicenseError: Unable to obtain or process DRM license` with no
   wrapper traffic — gamdl config had `auth.mode: media-user-token`,
   so gamdl never used the wrapper. Direct gamdl with
   `--auth-mode wrapper` succeeded immediately. Bulker now forces
   `--auth-mode wrapper` for ALAC-prefixed codec labels (and
   `alac,…` priority lists), so `bulker-rs music --apple-codec alac`
   works end-to-end; AAC labels keep the configured token auth.
6. **Proof:** Coldplay *Yellow* (single) via Bulker → `.m4a`
   verified by ffprobe: `alac`, 44100 Hz, s16p (16-bit), ~1003 kb/s,
   full 4:26. Wrapper served `/playback` (+ context) with 200s.

**Where the exact build can (and cannot) come from — checked
2026-12-14:** joining the Play beta track does **not** work for this:
the track now serves 7.1.0-beta, and Google Play only ever distributes
the latest beta build, never a historical one, so 1109 is no longer
obtainable from Google at all. Apple and the wrapper-v2 project do not
host or link the package (upstream policy, unchanged). The remaining
legitimate sources are: (a) any device you own that still has
3.6.0-beta/1109 installed and was never updated — extract it with
`adb shell pm path` + `adb pull` as above; or (b) a copy preserved by a
user who extracted it while the 3.6 betas were current (wrapper-v2
issue threads reference such locally-held 1090/1109 APKM files).
Whichever route, the file is self-verifying: `prepare_rootfs.py`
checks the pinned base/split manifest SHA-256s and every Apple library
SHA-256 in the profile, so a genuine build-1109 package passes and
anything else fails the build before any of it runs. Until an exact
package (or an upstream profile for a current build) is available,
AAC via gamdl token/cookies remains the working Apple path:
`bulker-rs music <url> --apple-codec aac`.

## Runbook (upstream-verified, wrapper-v2 1.x + gamdl 4.x)

Upstream sources checked 2026-12-14: `glomatico/wrapper-v2` README
("Use Wrapper v2 1.0.1 or later", clean-install runbook) and
`glomatico/gamdl` README (wrapper recommended for `alac`; gamdl requires
wrapper **1.x** `>=1.0.0,<2.0.0` and checks its version). The compose
service binds loopback `127.0.0.1:8080` by default.

```bash
# 0. One-time: Docker access + tools (needs your sudo password interactively)
sudo usermod -aG docker "$USER"      # then log out/in, verify: docker ps
sudo pacman -S docker docker-compose # or your distro's equivalents

# 1. Get wrapper-v2 and build the private image WITH YOUR package.
#    The build helper accepts a standalone .apk or a split .apkm,
#    x86_64 is the validated path (ARM64 profile exists, live-unverified).
git clone https://github.com/glomatico/wrapper-v2.git ~/wrapper-v2
cd ~/wrapper-v2
./tools/build-docker.sh "/absolute/path/to/your/AppleMusic-3.6.0-beta-build1109.apk" --arch x86_64

# 2. Start it and prove the API is alive (all three must answer JSON)
docker compose up -d
docker compose ps
curl -fsS http://127.0.0.1:8080/health
curl -fsS http://127.0.0.1:8080/info     # version must be 1.x
curl -fsS http://127.0.0.1:8080/session  # login state; first run walks you through Apple login + 2FA

# 3. Point gamdl at it (already done on the audit machine — verify, don't overwrite blindly)
#    ~/.gamdl/config.yml → auth.wrapper_url: http://127.0.0.1:8080
#    gamdl also accepts --auth-mode wrapper / --wrapper-url flags.

# 4. Bulker-side proof
bulker-rs doctor                          # wrapper line must flip to [PASS] at the configured host:port
bulker-rs music "https://music.apple.com/us/album/…" --apple-codec alac --no-push

# 5. Verify you actually got lossless (exit-code success is NOT proof)
ffprobe -hide_banner ~/MusicDownloads/apple/<track>.m4a
#    ALAC stream: look for alac codec, 44.1/48/96/192 kHz, 16/24-bit as requested.
#    alac-hires should exceed 48 kHz / 16-bit on hi-res titles; alac-lossless caps at ≤48 kHz.
```

Safe download forms once the wrapper is up:

```bash
bulker-rs music "<apple-url>" --apple-codec alac-hires --no-push        # best tier available
bulker-rs music "<apple-url>" --apple-priority alac,aac --no-push       # lossless when licensed, AAC per-track fallback
bulker-rs music "<apple-url>" --apple-codec aac --no-push               # no wrapper needed at all
```

## Troubleshooting

| Symptom | Likely cause → fix |
|---------|-------------------|
| `doctor` wrapper WARN, curl refused | Wrapper not running → step 2; check `docker compose ps`, `docker compose logs` |
| Wrapper up, `bulker-rs doctor` still WARN | `wrapper_url` host/port ≠ where wrapper listens → doctor now probes the **configured** URL; align config and compose binding (keep it loopback) |
| gamdl: licence/stream errors on ALAC, AAC works | Session not logged in / expired in wrapper → `curl /session`, redo login+2FA; do **not** `docker compose down -v` (destroys device identity + cached session) |
| `DrmLicenseError: Unable to obtain or process DRM license` on ALAC, no wrapper traffic in its logs | gamdl is using `auth.mode: media-user-token` (Widevine) which Apple refuses for lossless. Bulker forces `--auth-mode wrapper` for ALAC labels; direct gamdl needs the flag (or `auth.mode: wrapper` in config) |
| `authentication_failed` with `unhandled_dialog` in wrapper logs on first login | SMS-2FA account hits a dialog the worker can't answer (only `"Sign In"` is handled). Complete browser 2FA at music.apple.com first, then retry login; submit the SMS code via `/session/challenge` when `status:"challenge"` appears |
| gamdl: version complaint | wrapper must be 1.x (`>=1.0.0,<2.0.0`) → rebuild from a 1.0.1+ checkout |
| `docker: permission denied` | User not in `docker` group → step 0 + re-login |
| Build rejects the package | Must be Apple Music **3.6.0-beta, build 1109**, ABI matching `--arch`; the helper verifies manifests + native-library hashes, it does not download Apple packages for you |
| ALAC file arrives but ffprobe shows AAC | You hit the token-only path or priority fell back → confirm wrapper session, use explicit `--apple-codec alac`, check gamdl output for the selected stream |

## Security rules (non-negotiable)

- Keep wrapper bound to `127.0.0.1:8080`. Its API has no authentication
  and `GET /session/credentials` exports sensitive session material.
- Never commit: the Apple package, the built Docker image, `.env`,
  `~/.gamdl/config.yml`, cookies, tokens, wrapper session volume, or logs
  containing session data. The image embeds proprietary Apple libraries —
  keep it private, do not redistribute.
- Rotate `media_user_token`/cookies if they were ever pasted into chat,
  issues, or logs. (Bulker's doctor/bridge code never prints them; keep
  it that way.)
