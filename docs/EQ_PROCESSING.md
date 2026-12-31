# EarPods USB-C, Apple Music, and safe EQ without root

This guide is for an **Android phone** and a **Mac or Windows PC**, with
**Apple EarPods (USB-C)**. It explains the real quality limit, what Atmos can
do on wired earphones, and how to adjust the sound (EQ) without root.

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

### Atmos on wired earphones

- Apple Music Atmos is **lossy**. It is not "more bits of lossless".
- Wired earphones can play the stereo mix. On iPhone, set Spatial Audio for
  wired headphones to **Always On** (no head tracking).
- EarPods are stereo. They cannot play real height channels.
- For pure stereo lossless, set Atmos off in Apple Music and play the lossless
  stereo track instead.
- True lossless Atmos/TrueHD comes only from Blu-ray or bought downloads and
  needs a multichannel decoder and speakers.

## 2. Apple Music settings (Android and Mac/Windows)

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

## 3. EQ without root

Small EQ changes are safe. They change the tone, not the audio data. Keep
changes small (about ±3 dB) and keep the original file.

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

## 4. Manual ffmpeg EQ on files (optional, keep original)

Use only on lossless input (`flac`, `alac`, PCM). This is a real tone change,
not recovery. Keep the original file.

```sh
# Check the true format first
ffprobe -v error -select_streams a:0 \
  -show_entries stream=codec_name,sample_rate,channels,bits_per_sample \
  -of default=nw=1 song.m4a

# Small EQ example, lossless in and out
ffmpeg -i song.flac -map 0:a:0 -map_metadata 0 \
  -af "volume=-3dB,equalizer=f=100:t=q:w=0.7:g=2,equalizer=f=3000:t=q:w=1.0:g=-2" \
  -c:a flac eq-song.flac
```

Do not upsample to 192 kHz "for quality". It only makes a larger file.
EarPods stop at 48 kHz anyway.

## 5. Local files from Bulker

Bulker downloads the best Apple tier you choose, for example:

```sh
# Best lossless tier available (24/96 or 24/192 files stay untouched)
bulker-rs music "https://music.apple.com/..." \
  --apple-priority alac-hires,alac-lossless,alac,aac --to-flac

# Pure stereo lossless, no Atmos mix
bulker-rs music "https://music.apple.com/..." --apple-codec alac-lossless
```

- `--to-flac` converts only true lossless files. AAC fallback stays `.m4a`.
- Play `.flac` or `.m4a` (ALAC) with UAPP on Android, Music/VLC/eqMac on Mac,
  or foobar2000 on Windows.
- The player downsamples 96/192 kHz files to 48 kHz for EarPods. That is
  normal. Keep the original file for later better headphones or a DAC.

## 6. Hard rules for this setup

- **Never** convert lossy AAC/MP3/Opus to FLAC and call it lossless.
- **Never** run AI upscalers (AudioSR, Resemble Enhance) on music for real
  quality. They invent detail and can sound artificial.
- **Never** convert Apple Atmos to "TrueHD" with ffmpeg. The data is not there.
- **Keep** Lossless at 24-bit/48 kHz for EarPods. That is the real maximum.
- **Keep** the original download before any EQ edit.
- Bulker `convert` still accepts only lossless codecs and rejects lossy input.
- For real Hi-Res, use a USB-C DAC that supports 192 kHz. EarPods cannot.
