# EarPods USB-C, Apple Music, and safe EQ without root

This guide is for an **Arch Linux laptop** (music only), an **Android phone**,
and a **Mac or Windows PC**, with **Apple EarPods (USB-C)**. It explains the
real quality limit, what kHz and kbps mean, what Atmos can do on wired
earphones, and how to adjust the sound (EQ) without root.

Bulker stays strict: **no upscaling, no fake remaster, no AI detail.** Read
[AUDIO_QUALITY.md](AUDIO_QUALITY.md) for the rules.

## 1. Your real limit: 24-bit / 48 kHz

EarPods (USB-C) have a small DAC inside. It supports **16-bit/44.1 kHz to
24-bit/48 kHz.** There is no higher mode.

| Apple Music tier | Real format | What EarPods USB-C get |
|------------------|-------------|------------------------|
| Lossless | ALAC up to 24-bit/48 kHz | Full lossless (best for EarPods) |
| Hi-Res Lossless | ALAC up to 24-bit/192 kHz | Downsampled to 48 kHz; no extra detail |
| Dolby Atmos | Lossy Dolby Digital Plus, up to 768 kbps | Stereo downmix (virtual space), lossy |
| Dolby TrueHD | Lossless disc audio | Not a streaming format; EarPods are stereo |

- Set **Lossless**, not Hi-Res Lossless, for EarPods. Hi-Res does not hurt,
  but it adds data use and disk space for no audible gain on this DAC.
- To hear true 24-bit/192 kHz you need a USB-C DAC dongle that supports it.
- The Apple USB-C to 3.5 mm adapter has the same 24-bit/48 kHz limit.

### What kHz means (and why the limit is 48)

- **kHz** is "kilohertz": **1,000 cycles or samples per second**.
  - Sample rate 48 kHz = 48,000 samples every second.
  - Sound frequency 20 kHz = a very high treble tone, near the top of human
    hearing.
- **Sample rate** is how many times per second the ADC records the waveform.
  - A sample rate can capture frequencies up to **half** of that rate.
  - 44.1 kHz captures up to 22.05 kHz. 48 kHz captures up to 24 kHz.
  - Most people hear up to about 20 kHz, and less with age. So 44.1 and 48 kHz
    already cover all audible stereo music.
  - 96 kHz and 192 kHz capture far above hearing. They give more room for
    studio effects and filtering, but they do not add new audible detail to
    normal music.
- **Bit depth** (16-bit, 24-bit) is the number of levels used per sample.
  More bits mean a lower noise floor and more headroom. 16-bit is CD quality.
  24-bit is a little better for editing and quiet passages.
- The EarPods DAC chip stops at 48 kHz. Files at 96 or 192 kHz are resampled
  down to 48 kHz by the player or the system. That is normal. Keep the
  original file for a future DAC or better headphones.

### 768 kHz or 768 kbps? (Dolby Atmos)

- Atmos on Apple Music is delivered at **up to 768 kbps** (kilobits per
  second). That is **bitrate** = compressed data size per second, not a sample
  rate. It is not 768 kHz.
- For comparison: stereo CD lossless is about 1,411 kbps. Atmos is a
  multi-channel spatial mix squeezed into less data, so it is **lossy**.
- A 768 kbps Atmos track is still not lossless. It can sound spacious, but it
  has thrown away data.

### Atmos on wired earphones, and which wired earphones do it

- Apple Music Atmos on **any headphones** is rendered by the phone, computer,
  or DAC into a **two-channel stereo mix** with virtual space. The earphones
  do not decode Atmos.
- So **any wired earphone can play the stereo downmix**, including EarPods
  USB-C. On iPhone, set Spatial Audio for wired headphones to **Always On**.
- Head tracking (sound stays fixed when you turn your head) needs movement
  sensors. That is found in wireless AirPods Pro / Max, not usual wired
  earphones.
- **Real Atmos** (sound from above and behind) needs many speakers: a
  5.1.2 or 7.1.4 speaker set, a soundbar with up-firing speakers, or an AV
  receiver. Stereo earphones cannot make real height channels.
- For a **wider stereo sound stage** from wired headphones, open-back
  headphones help most (for example Sennheiser HD 599, Beyerdynamic DT 990
  Pro, Philips Fidelio X2HR). They need a USB-C DAC or amp with a 3.5 mm
  output. You said you do not want to buy a DAC now, so EarPods USB-C are
  fine for pure stereo lossless at 24-bit/48 kHz.
- If you later want true Hi-Res or more sound stage: buy a USB-C DAC that
  supports 24-bit/192 kHz and a 3.5 mm output, then open-back headphones.
- For pure stereo lossless, set Atmos **Off** in Apple Music and play the
  lossless stereo track.

## 2. Arch Linux: free open-source music stack

Your Arch laptop can play Apple lossless files downloaded by gamdl/Bulker.
Linux has no Apple Music lossless app in the browser, so local files are the
reliable route. Everything below is free and open source.

Install the base stack:

```sh
sudo pacman -S pipewire pipewire-pulse wireplumber ffmpeg yt-dlp
sudo pacman -S strawberry easyeffects pavucontrol   # player, EQ, volume panel
# optional faster downloads:
sudo pacman -S aria2
```

- **PipeWire + WirePlumber** is the audio server. It is already the Arch
  default. It handles the EarPods USB-C as a normal USB audio device at
  24-bit/48 kHz, with no root and no extra driver.
- Check that the EarPods show up:
  ```sh
  wpctl status
  ```
  The EarPods appear under "Audio/Sink". Use `wpctl set-default ID` to make
  them the default output.
- **Strawberry** plays FLAC and ALAC (`.m4a`), manages a large music library,
  and supports tags and cover art. VLC, Elisa, Audacious, and mpv also work.
- **EasyEffects** gives system-wide parametric EQ on PipeWire. You run it as
  your normal user. Add the "Equalizer" effect, pick a preset, and adjust by
  ear. Keep changes small.
- **Bit-perfect note:** EasyEffects processes the audio, so it is not
  bit-perfect while active. For plain playback, do not run EasyEffects.
  PipeWire keeps the EarPods path at 48 kHz/24-bit. Small resampling from
  44.1 to 48 kHz is inaudible and normal on this DAC.
- **Install Bulker** on Arch: use the installer or build the single Rust
  crate:
  ```sh
  cd rust && cargo build --release
  ./target/release/bulker-rs doctor
  ```
  `yt-dlp`, `ffmpeg`, and optional `aria2` are the only runtime tools.

### Play Apple downloads as FLAC 24-bit

gamdl downloads Apple lossless as **ALAC `.m4a`**. ALAC and FLAC are both
lossless. Bulker can transcode ALAC to FLAC without losing audio data. The
sample rate and bit depth stay the same (for example 24-bit/48 kHz, or
24-bit/192 kHz when the release has it).

```sh
# Download best lossless tier and transcode new lossless files to FLAC
bulker-rs music "https://music.apple.com/..." \
  --apple-priority alac-hires,alac-lossless,alac,aac --to-flac

# Or transcode an existing lossless file/folder later
bulker-rs convert --replace song.m4a

# Check the real format
ffprobe -v error -select_streams a:0 \
  -show_entries stream=codec_name,sample_rate,channels,bits_per_sample \
  -of default=nw=1 song.flac
```

- AAC fallback files stay `.m4a`. `--to-flac` never pretends they are
  lossless.
- Atmos downloads are lossy. Do not convert them to FLAC and call them
  lossless.
- Play the `.flac` (or `.m4a` ALAC) files in Strawberry. The EarPods play them
  at 48 kHz max; 96/192 kHz files are resampled by PipeWire.

### ClassiPod and ALAC: why it can fail

**ClassiPod** is a free open-source iPod Classic style player. It does not
ship its own ALAC decoder.

- On **Android**, ClassiPod uses Flutter `just_audio`, which normally uses the
  Android media stack (ExoPlayer/Media3 and the phone's MediaCodec). Stock
  Android does not include an ALAC decoder. AAC and FLAC play; ALAC `.m4a`
  can fail, show as missing, or play silent. ClassiPod issue #125 tracks ALAC
  support.
- On **Linux and Windows**, ClassiPod uses `media_kit` (FFmpeg based) for
  playback, but its format table does not list ALAC yet.
- **Fix for ClassiPod:** convert Apple lossless ALAC to FLAC. FLAC is also
  lossless, and ClassiPod supports it on every platform. Bulker keeps the
  sample rate and bit depth:
  ```sh
  bulker-rs music "https://music.apple.com/..." \
    --apple-priority alac-hires,alac-lossless,alac,aac --to-flac
  # existing file or folder:
  bulker-rs convert --replace ~/MusicDownloads/apple
  ```
- File extension is not enough. ClassiPod reads `.m4a` AAC fine, but `.m4a`
  ALAC needs a decoder it does not have. `ffprobe` shows the difference:
  `codec_name=alac` means ALAC; `codec_name=aac` means AAC.
- Other open-source Android players with built-in FFmpeg decoders (for
  example Auxio with its FFmpeg extension) can play ALAC directly.

### Relogin to wrapper-v2

If `wrapper status` shows `logged_out`, ALAC downloads fail with HTTP 502.
Run:

```sh
bulker-rs wrapper auth
```

This uses the wrapper-v2 JSON login API. Enter Apple ID email and password,
then the 6-digit 2FA code when asked. Bulker does not save the password. If a
2FA challenge is already pending, it resumes that challenge. In the menu, open
option 4 (Wrapper-v2) and press `a`. Never run `docker compose down -v`: it
deletes the saved session volume.

### TUI theme colors

Bulker's terminal menu has two built-in palettes:

- **Apple Music**: pink/red accent (`#FA2D48`).
- **YouTube Music**: red accent (`#FF0033`).

Set one with `bulker-rs config set theme apple` or
`bulker-rs config set theme youtube`. `auto` uses Apple when an Apple lossless
codec is configured, otherwise YouTube. Press `7` in the menu to cycle
themes. Colors turn off for pipes, `NO_COLOR=1`, and `TERM=dumb`.

## 3. Apple Music settings (Android and Mac/Windows)

**Android — Apple Music app**

1. Settings > Audio Quality > Lossless Audio: on.
2. Streaming and downloads: **Lossless** (max 24-bit/48 kHz).
3. Settings > Playback > Dolby Atmos: **Off** for pure stereo, or **Automatic**
   if you like the virtual space mix.
4. Already downloaded songs are lossy. Delete and redownload to get lossless.

**Mac — Music app**

1. Music > Settings > Playback > Audio Quality: turn on **Lossless audio**.
2. Streaming/download quality: **Lossless** (not Hi-Res).
3. Dolby Atmos: **Off** for pure stereo, or **Automatic** for the spatial mix.
4. Check the output format: **Audio MIDI Setup** > EarPods > Output >
   **2 ch, 24-bit, 48 kHz** (or 44.1 kHz for CD files).

**Windows — Apple Music app**

- Set audio quality to **Lossless** in the app settings.
- Windows uses the shared mixer by default. That is normal. No root is needed.
- For local files, use foobar2000, MusicBee, or VLC.

## 4. EQ without root

Small EQ changes are safe. They change the tone, not the audio data. Keep
changes small (about ±3 dB) and keep the original file.

### Arch Linux

- **EasyEffects** — system-wide parametric EQ on PipeWire. Free and open
  source. Run it as your user. It needs no root.
- **Strawberry** — has a built-in graphic equalizer for playback.
- **mpv** — has an audio filter chain (`--af=equalizer=...`) for advanced
  use. `mpv` can also play ALAC and FLAC directly.

### Android

No root is needed for these:

- **USB Audio Player Pro (UAPP)** — best for EarPods USB-C. It can send audio
  directly to the USB DAC ("bit-perfect") and has a full parametric EQ.
  It plays local FLAC/ALAC files and some streams.
- **Poweramp** — strong EQ and tone controls. Good for local files.
- **Apple Music app EQ** — simple presets only. Some Android builds also have
  a system equalizer under Settings > Sound.
- **Musicolet** — simple local player with basic EQ, no root.
- Do not use apps that need root or modify system audio files. You do not need
  them.

### Mac

- **Music app** has a built-in 10-band EQ: Window > Equalizer. It works on
  lossless playback.
- **eqMac** or **SoundSource** give system-wide parametric EQ for all apps.
  They ask for normal audio-driver permission, not root.

### Windows

- **Equalizer APO + Peace** — system-wide parametric EQ. It needs an
  administrator install once, but no root or jailbreak.
- **foobar2000** or **MusicBee** — built-in EQ and good ALAC/FLAC support.
- The Apple Music app itself has very limited EQ. Prefer local playback with
  foobar2000 for EQ.

### Starting EQ for EarPods (optional)

EarPods are open-fit, so bass is light and upper mids can be forward. Try this
small starting point, then adjust by ear:

| Band | Type | Gain |
|------|------|------|
| 100 Hz | low shelf | +2 dB |
| 3 kHz | peak (Q 1.0) | -2 dB |
| 10 kHz | high shelf | +1 dB |
| Preamp | — | -3 dB (avoid clipping) |

If it sounds harsh or artificial, lower the gains. Prefer no EQ if you like
the original.

## 5. Manual ffmpeg EQ on files (optional, keep original)

Use only on lossless input (`flac`, `alac`, PCM). This is a real tone change,
not recovery. Keep the original file.

```sh
# Small EQ example, lossless in and out
ffmpeg -i song.flac -map 0:a:0 -map_metadata 0 \
  -af "volume=-3dB,equalizer=f=100:t=q:w=0.7:g=2,equalizer=f=3000:t=q:w=1.0:g=-2" \
  -c:a flac eq-song.flac
```

Do not upsample to 192 kHz "for quality". It only makes a larger file.
EarPods stop at 48 kHz anyway.

## 6. Hard rules for this setup

- **Never** convert lossy AAC/MP3/Opus to FLAC and call it lossless.
- **Never** run AI upscalers (AudioSR, Resemble Enhance) on music for real
  quality. They invent detail and can sound artificial.
- **Never** convert Apple Atmos to "TrueHD" with ffmpeg. The data is not there.
- **Keep** Lossless at 24-bit/48 kHz for EarPods. That is the real maximum.
- **Keep** the original download before any EQ edit.
- Bulker `convert` still accepts only lossless codecs and rejects lossy input.
- For real Hi-Res, use a USB-C DAC that supports 192 kHz. EarPods cannot.
