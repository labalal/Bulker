# Audio quality — what is real and what is not

## The short rule

Get the best file from the **source**. Do not convert a small lossy file into
a large "hi-res" file and call it better.

Bulker follows this rule:

- It asks Apple Music for the best codec you choose, including **Hi-Res
  Lossless (ALAC up to 24-bit/192 kHz)**.
- It asks YouTube Music for the best source stream by rewriting links to
  `music.youtube.com` and extracting the best audio (`--audio-quality 0`,
  Opus Premium up to ~256 kbps when your browser is signed in).
- `convert` accepts only lossless codecs. It refuses MP3, AAC, and Opus.
- It does not run automatic remaster filters on downloads.

## Formats, simply

| Format | Type | What it means |
|--------|------|---------------|
| MP3, AAC, Opus, Vorbis | Lossy | Data was thrown away to make the file small. You cannot get it back. |
| FLAC, ALAC, WAV/AIFF PCM | Lossless | Every sample is kept. ALAC -> FLAC is a true lossless transcode. |
| Apple Lossless (ALAC) | Lossless | CD quality up to 24-bit/48 kHz depending on the release. |
| Apple Hi-Res Lossless | Lossless | Up to 24-bit/192 kHz. Best Apple tier when the release offers it. |
| Dolby Atmos (`atmos`) | Lossy/object-based (E-AC-3/AC-3 in Apple Music) | Spatial mix, not "more bits" of stereo lossless. |
| Dolby TrueHD / MLP | Lossless | Cinema disc audio. Bulker passes it as a lossless source; it is not auto-remastered. |

"10-bit audio" is not a PCM audio format. Bit depth is usually 16-bit or
24-bit (or 32-bit float). 10-bit is a video color depth.

## Why lossy -> "hi-res" is fake

If you convert `song.mp3` (128 kbps) to 24-bit/192 kHz FLAC:

- The file gets much larger.
- The waveform has more samples and bits, but the missing detail is still
  missing.
- The encoder mostly copies interpolation and artifacts.
- You did not restore the original master.

Bulker refuses this. Download the lossless source instead, or keep the lossy
file as it is.

## What "remastering" actually means

A real remaster starts from an earlier or better source:

- Original analog tapes or vinyl, transferred with a good ADC at 24-bit/96 kHz
  or higher.
- Physical restoration: cleaning, azimuth alignment, de-click, de-noise,
  pitch/speed correction.
- Mastering: careful EQ, dynamics, and loudness decisions by a person.
- From digital: only a new master from the original studio files can add
  quality.

You cannot do this from an already lossy MP3. Analog tape transfer is not
"upscaling"; it is a new recording of a higher-quality analog source.

## AI "audio upscaling"

AI enhancement can guess missing high frequencies or separate instruments.
It can sound nicer on small speakers, but it invents detail. It is not
recovery. If you use such a tool, keep the original file and label the result
as an AI-enhanced copy, not a lossless original.

## Real processing you can do with ffmpeg (optional, manual)

These change the sound; they do not restore lost data. Use only on lossless
sources if quality matters, and keep the original.

```sh
# Check the real codec before any conversion
ffprobe -v error -select_streams a:0 -show_entries stream=codec_name,sample_rate,channels,bits_per_sample -of default=nw=1 input.m4a

# Lossless ALAC/M4A -> FLAC (what `bulker-rs convert` does)
ffmpeg -i input.m4a -map 0:a:0 -map 0:v? -map_metadata 0 \
  -c:a flac -compression_level 8 -c:v copy output.flac

# Loudness normalisation (a real mastering-style change, reversible only if you keep the source)
ffmpeg -i input.flac -af loudnorm=I=-16:TP=-1.5:LRA=11 -c:a flac output.flac

# Gentle cleanup for a noisy analog transfer (listen before keeping)
ffmpeg -i transfer.flac -af "adeclick,afftdn=nr=6" -c:a flac cleaned.flac
```

Bulker's `convert` only does the lossless transcode. It never applies
`loudnorm`, EQ, denoise, or upscaling automatically.

## Alternative "remaster" / upscaling tools you can test

Bulker does not install or run these. Test them on copies, keep the original,
and label any AI result as an enhanced copy. None of them adds true missing
audio information.

| Tool / binary | What it does | Honest result |
|---------------|--------------|---------------|
| `ffmpeg` filters | resample, `loudnorm`, EQ, `adeclick`, `afftdn`, `dynaudnorm`, `alimiter` | Real sound processing; cannot restore lost detail |
| `sox` / `libsoxr` | high-quality resampling, dither, filters | Changes sample rate and noise shape, not information |
| `zita-resampler` | high-quality sample-rate conversion | Resampling only |
| `matchering` / `matchering-cli` | matches a reference master's EQ and loudness | A new master; not recovery |
| `demucs` / `spleeter` | separate a mix into stems | Can remix/rebalance; may add artifacts; not lossless recovery |
| `audiosr` (AudioSR) | ML audio super-resolution | Guesses high frequencies and invents detail; AI-enhanced only |
| `DeepFilterNet` / `Resemble Enhance` | speech denoise/enhance | Speech only; not music restoration |
| `MakeMKV` / `eac3to` / `ffmpeg` | extract real lossless TrueHD/MLP from disc sources | Legitimate lossless source handling, not upscaling |
| `metaflac` / `AtomicParsley` / `MP4Box` / `kid3-cli` | tags and cover art | Adds text/art metadata, not audio bits |

Note on Atmos and TrueHD:

- A real **Dolby TrueHD / MLP** track is lossless. Extracting or passing it
  through is valid, and Bulker's `convert` accepts `truehd` and `mlp`.
- Apple Music **Atmos** is delivered as a lossy AC-3/E-AC-3 spatial mix, not
  TrueHD. It cannot be turned into lossless TrueHD by ffmpeg.
- "Adding extra bits" to an already lossy file only makes a larger file. It
  does not add information.

## EarPods USB-C, Atmos, and safe EQ

If you use Apple EarPods (USB-C) with Android, Mac, or Windows, see
[EQ_PROCESSING.md](EQ_PROCESSING.md) for the real 24-bit/48 kHz limit, wired
Atmos limits, and no-root EQ options.

## Bitrate checks

- Apple AAC is 256 kbps. Apple Lossless bitrate depends on the music.
- YouTube Premium Opus is typically ~256 kbps (itag 774). Without sign-in it
  can fall back to lower bitrates. Always keep the chosen browser signed in
  and run `bulker-rs doctor --online`.
- After download, `ffprobe` shows the true codec, sample rate, and bit depth.

## Source quality matrix in Bulker

| Source | Command | Best expected |
|--------|---------|---------------|
| Apple Music | `--apple-codec alac-hires` | 24-bit/192 kHz ALAC when released |
| Apple Music | `--apple-codec alac-lossless` | 24-bit/48 kHz ALAC |
| Apple Music | `--apple-codec alac` | Lossless ALAC |
| Apple Music | `--apple-codec aac` | 256 kbps AAC |
| Apple Music | `--apple-codec atmos` | Dolby Atmos mix |
| YouTube Music | `--format opus` | Premium Opus (~256 kbps) |
| Any lossless file | `convert` | Lossless FLAC transcode |

Fallback example: `--apple-priority alac-hires,alac-lossless,alac,aac` keeps
the best tier available per track. The `--to-flac` pass only converts files
that are truly lossless; AAC fallbacks are left as `.m4a`.
