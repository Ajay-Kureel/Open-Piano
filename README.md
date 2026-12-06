# Open Piano
![Open Piano Stage](assets/stage.png)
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

### CLI Commands

```bash
# Play a MIDI file live through speakers
cargo run --release -p piano-cli -- play path/to/song.mid --tempo 0.85

# Convert an audio file, YouTube URL, or notes.txt into a Standard MIDI File (.mid)
cargo run --release -p piano-cli -- export song.mp3 cover.mid
cargo run --release -p piano-cli -- export solo_piano.wav solo.mid --solo

# List connected USB/Bluetooth MIDI controllers and jam live
cargo run --release -p piano-cli -- midi-ports
cargo run --release -p piano-cli -- midi-jam 0
```

## Default QWERTY Piano Layout

* **Lower Octave (`C3`–`C4`):** `Z S X D C V G B H N J M ,`
* **Upper Octave (`C4`–`E5`):** `Q 2 W 3 E R 5 T 6 Y 7 U I 9 O 0 P`
* **Controls:** `Space` = Sustain Pedal | `-` / `=` = Shift QWERTY Octave

## Text Piano Notes Syntax

Paste directly into **Paste Notes** or save as a `.txt` file:

```text
TITLE: Fur Elise Intro; BPM: 105;
RH: E5:0.5 D#5:0.5 E5:0.5 D#5:0.5 E5:0.5 B4:0.5 D5:0.5 C5:0.5 A4:1.5 R:0.5 C4:0.5 E4:0.5 A4:0.5 B4:1.5;
LH: R:4 [A2 E3 A3]:1.5 R:2 [E2 E3 G#3]:1.5
```

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE) at your option.