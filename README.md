# Open Piano

An open-source, 100% pure-Rust AI piano learning studio and polyphonic sampler. Turn MIDI files, typed piano notation, local audio tracks, or YouTube links into interactive two-hand falling-note piano lessons—with zero Python runtime required.

## Highlights

* **Three Interactive Lesson Modes**
  * **Demo:** Full two-hand auto-play for listening and sight-reading.
  * **Flow:** Continuous play-along with real-time timing error grading (`ms`), streaks, and accuracy tracking.
  * **Wait:** Pauses at each chord gate until you play the exact keys while the accompaniment hand plays underneath.
* **Pure-Rust Neural Song-to-Piano Pipeline**
  * **HTDemucs ONNX (`stem-splitter-core`)** separates mixed songs into vocals, drums, bass, and harmony stems—discarding drums before transcription.
  * **Basic Pitch (`basic-pitch-rs`)** runs Spotify's bundled neural audio-to-MIDI network natively via `tract`.
  * **PianoArranger** detects key signatures, preserves vocal melody contours across octaves, absorbs vibrato jitter, and enforces playable 1-octave Left-Hand spans.
* **Tone Studio (Polyphonic Pitch-Mapped Sampler)**
  * Drop any short audio clip (`WAV`, `MP3`, `FLAC`, `OGG`, `M4A`)—automatic silence trimming, peak normalization, **YIN pitch detection**, 4-point Cubic Hermite pitch shifting across 88 keys, zero-crossing sustain looping, and live ADSR sliders.
  * Supports `.sf2` SoundFonts (`rustysynth`) and includes a zero-asset 64-voice built-in piano synthesizer.
* **Practice & Export Suite**
  * 61-key / 88-key GPU-accelerated falling-note stage (`iced` Canvas) with QWERTY piano mapping, mouse/touch input, and USB/Bluetooth MIDI support (`midir`).
  * Timeline scrubber, **A-B section looping**, per-track role toggling (`Practice` / `AutoPlay` / `Muted`), local **SQLite song library**, and **Standard MIDI File (`.mid`) export**.

## Workspace Architecture

| Crate / App | Responsibility |
| :--- | :--- |
| `crates/piano-core` | Canonical `SongProject` score model, `TempoMap`, `LessonController` (Demo/Flow/Wait), `SectionLoop` |
| `crates/piano-audio` | Lock-free `cpal` real-time audio thread (`rtrb`), hot-swappable generators, SoundFont backend, YIN `SampleProfile`, `CustomSamplerBackend` |
| `crates/piano-input` | UI-agnostic QWERTY adapter (anti-repeat & anti-stuck-note), USB/BT MIDI adapter, modifier chain |
| `crates/piano-ingest` | `IngestRouter` facade: MIDI import/export, text piano notes parser, HTDemucs stem separation, Basic Pitch neural extractor, `PianoArranger`, `yt-dlp` YouTube sidecar |
| `crates/piano-render` | Framework-agnostic keyboard geometry, hit-testing, and viewport-culled falling-note projection |
| `crates/piano-storage` | Local WAL-mode SQLite song library and best accuracy/streak persistence |
| `apps/desktop-iced` | Swappable native desktop shell built on `iced 0.14` |
| `apps/piano-cli` | Headless CLI for inspection, live playback, MIDI export, hardware MIDI jam, and AI model prefetch |

## Quick Start

### Prerequisites
* **Rust toolchain** (Edition 2024 / Rust 1.85+)
* *(Optional, for YouTube URLs)* [`yt-dlp`](https://github.com/yt-dlp/yt-dlp) on `PATH` (`winget install yt-dlp.yt-dlp` on Windows)
* *(Linux only)* `sudo apt install libasound2-dev libgtk-3-dev libxkbcommon-dev libwayland-dev pkg-config`

### Build & Run

```bash
# 1. Pre-download and SHA-256 verify the HTDemucs ONNX stem model (~200 MB, cached locally)
cargo run --release -p piano-cli -- download-model

# 2. Launch the desktop app (always use --release for fast neural inference)
cargo run --release -p desktop-iced