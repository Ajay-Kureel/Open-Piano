use std::num::NonZeroUsize;
use std::sync::Arc;
use std::thread;

use basic_pitch::{BasicPitch, NoteParams};
use piano_core::score::SongProject;

use crate::IngestError;
use crate::arranger::{PianoArranger, RawStemNote, StemNoteBundle};
use crate::transcriber::{AudioBuffer, AudioTranscriber, SpectralDspTranscriber};

const BASIC_PITCH_SR: u32 = 22_050;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StemRole {
    Vocals,
    Bass,
    Harmony,
    Solo,
}

/// Strategy trait for extracting raw musical notes from an isolated mono stem.
pub trait StemNoteExtractor: Send + Sync {
    fn name(&self) -> &'static str;

    #[allow(clippy::too_many_arguments)]
    fn extract_stem_notes(
        &self,
        mono: &[f32],
        sample_rate: u32,
        role: StemRole,
        progress_start: f32,
        progress_end: f32,
        stage_label: &str,
        on_progress: &mut dyn FnMut(f32, &str),
    ) -> Result<(Vec<RawStemNote>, f64), IngestError>;
}

/// Pure-Rust neural audio-to-MIDI extractor powered by Spotify's Basic Pitch (`nmp.onnx` + `tract`).
pub struct BasicPitchExtractor {
    model: BasicPitch,
}

impl BasicPitchExtractor {
    pub fn try_new() -> Result<Self, IngestError> {
        let cores = thread::available_parallelism().unwrap_or(NonZeroUsize::MIN);
        let model = BasicPitch::new()
            .map_err(|e| IngestError::TranscriptionFailed(format!("Basic Pitch init failed: {e}")))?
            .with_threads(cores);
        Ok(Self { model })
    }

    /// Initializes Basic Pitch, falling back gracefully to Spectral DSP only if init fails.
    pub fn new_or_fallback() -> Arc<dyn StemNoteExtractor> {
        match Self::try_new() {
            Ok(neural) => Arc::new(neural),
            Err(err) => {
                eprintln!("[piano-ingest] Basic Pitch unavailable ({err}), using Spectral fallback");
                Arc::new(SpectralStemExtractor)
            }
        }
    }
}

impl StemNoteExtractor for BasicPitchExtractor {
    fn name(&self) -> &'static str {
        "Basic Pitch Neural (tract)"
    }

    fn extract_stem_notes(
        &self,
        mono: &[f32],
        sample_rate: u32,
        role: StemRole,
        progress_start: f32,
        progress_end: f32,
        stage_label: &str,
        on_progress: &mut dyn FnMut(f32, &str),
    ) -> Result<(Vec<RawStemNote>, f64), IngestError> {
        if mono.len() < 512 {
            return Ok((Vec::new(), 120.0));
        }

        on_progress(progress_start, stage_label);

        // Resample to 22,050 Hz mono WITHOUT normalizing gain (required by Basic Pitch)
        let audio_22k = resample_preserving_gain(mono, sample_rate, BASIC_PITCH_SR);

        let (onset_threshold, min_pitch, max_pitch, min_dur_s) = match role {
            StemRole::Vocals => (0.55_f64, 45u8, 96u8, 0.085_f64),
            StemRole::Bass => (0.50_f64, 28u8, 64u8, 0.100_f64),
            StemRole::Harmony => (0.55_f64, 40u8, 88u8, 0.110_f64),
            StemRole::Solo => (0.50_f64, 21u8, 108u8, 0.060_f64),
        };

        let params = NoteParams {
            onset_threshold,
            ..NoteParams::default()
        };

        let transcription = self
            .model
            .transcribe_with(&audio_22k, &params)
            .map_err(|e| IngestError::TranscriptionFailed(format!("Basic Pitch failed: {e}")))?;

        let mut notes = Vec::new();
        for ev in transcription.sorted_notes() {
            let pitch = ev.pitch;
            if pitch < min_pitch || pitch > max_pitch {
                continue;
            }
            let start_sec = ev.start_s.max(0.0);
            let end_sec = ev.end_s.max(start_sec);
            let duration_sec = end_sec - start_sec;
            if duration_sec < min_dur_s {
                continue;
            }

            let strength = (ev.velocity() as f32 / 127.0).clamp(0.15, 1.0);
            notes.push(RawStemNote {
                pitch,
                start_sec,
                duration_sec,
                strength,
            });
        }

        let bpm = estimate_bpm_from_notes(&notes);
        on_progress(progress_end, stage_label);
        Ok((notes, bpm))
    }
}

/// Fast solo-instrument transcriber backed by any `StemNoteExtractor` (Basic Pitch by default).
pub struct SoloNeuralTranscriber {
    extractor: Arc<dyn StemNoteExtractor>,
}

impl SoloNeuralTranscriber {
    pub fn new(extractor: Arc<dyn StemNoteExtractor>) -> Self {
        Self { extractor }
    }
}

impl AudioTranscriber for SoloNeuralTranscriber {
    fn name(&self) -> &'static str {
        "Solo Instrument (Fast Basic Pitch)"
    }

    fn transcribe(
        &self,
        audio: &AudioBuffer,
        on_progress: &mut dyn FnMut(f32, &str),
    ) -> Result<SongProject, IngestError> {
        let mono = audio.to_mono();
        let (notes, bpm) = self.extractor.extract_stem_notes(
            &mono,
            audio.sample_rate,
            StemRole::Solo,
            0.35,
            0.90,
            "Running Basic Pitch neural transcription...",
            on_progress,
        )?;

        if notes.is_empty() {
            return Err(IngestError::TranscriptionFailed(
                "Basic Pitch detected no playable notes in audio".into(),
            ));
        }

        let mut upper = Vec::new();
        let mut lower = Vec::new();
        for n in notes {
            if n.pitch >= 60 {
                upper.push(n);
            } else {
                lower.push(n);
            }
        }

        on_progress(0.95, "Arranging two-hand piano score...");
        let project = PianoArranger::arrange_cover(&StemNoteBundle {
            title: audio.title.clone(),
            bpm,
            vocals: upper,
            bass: lower,
            harmony: Vec::new(),
        });
        on_progress(1.0, "Ready");
        Ok(project)
    }
}

/// Built-in zero-weight FFT fallback extractor.
#[derive(Debug, Default)]
pub struct SpectralStemExtractor;

impl StemNoteExtractor for SpectralStemExtractor {
    fn name(&self) -> &'static str {
        "Spectral DSP"
    }

    fn extract_stem_notes(
        &self,
        mono: &[f32],
        sample_rate: u32,
        role: StemRole,
        progress_start: f32,
        progress_end: f32,
        stage_label: &str,
        on_progress: &mut dyn FnMut(f32, &str),
    ) -> Result<(Vec<RawStemNote>, f64), IngestError> {
        let dsp = match role {
            StemRole::Vocals => SpectralDspTranscriber::for_vocals_stem(),
            StemRole::Bass => SpectralDspTranscriber::for_bass_stem(),
            StemRole::Harmony => SpectralDspTranscriber::for_harmony_stem(),
            StemRole::Solo => SpectralDspTranscriber::new(),
        };
        dsp.extract_raw_notes(
            mono,
            sample_rate,
            progress_start,
            progress_end,
            stage_label,
            on_progress,
        )
    }
}

/// Resamples mono audio to `target_sr` while strictly preserving absolute amplitude
/// and scrubbing any non-finite samples.
fn resample_preserving_gain(input: &[f32], src_sr: u32, target_sr: u32) -> Vec<f32> {
    let clean = |s: f32| if s.is_finite() { s } else { 0.0 };

    if src_sr == 0 || src_sr == target_sr {
        return input.iter().map(|&s| clean(s)).collect();
    }

    let ratio = src_sr as f64 / target_sr as f64;
    let out_len = ((input.len() as f64) / ratio).floor() as usize;
    let mut out = Vec::with_capacity(out_len);

    if src_sr > target_sr {
        // Anti-aliased box decimation (e.g., 44.1 kHz / 48 kHz -> 22.05 kHz)
        for i in 0..out_len {
            let start = (i as f64 * ratio).floor() as usize;
            let end = (((i + 1) as f64 * ratio).ceil() as usize).min(input.len());
            if start >= end {
                out.push(0.0);
            } else {
                let sum: f32 = input[start..end].iter().map(|&s| clean(s)).sum();
                out.push(sum / (end - start) as f32);
            }
        }
    } else {
        // Linear upsampling
        for i in 0..out_len {
            let pos = i as f64 * ratio;
            let lo = (pos.floor() as usize).min(input.len().saturating_sub(1));
            let hi = (lo + 1).min(input.len().saturating_sub(1));
            let frac = (pos - lo as f64) as f32;
            let s0 = clean(input[lo]);
            let s1 = clean(input[hi]);
            out.push(s0 + (s1 - s0) * frac);
        }
    }

    out
}

/// Estimates dominant BPM in [75..=155] via inter-onset-interval (IOI) histogram voting.
fn estimate_bpm_from_notes(notes: &[RawStemNote]) -> f64 {
    if notes.len() < 4 {
        return 120.0;
    }

    // Deduplicate chord onsets within 45 ms into rhythmic pulse timestamps
    let mut onsets: Vec<f64> = Vec::with_capacity(notes.len());
    for n in notes {
        if onsets
            .last()
            .is_none_or(|&prev| (n.start_sec - prev) > 0.045)
        {
            onsets.push(n.start_sec);
        }
    }
    if onsets.len() < 4 {
        return 120.0;
    }

    let mut bins = [0.0_f64; 200]; // Index = integer BPM
    for i in 0..onsets.len() {
        for j in (i + 1)..(i + 6).min(onsets.len()) {
            let dt = onsets[j] - onsets[i];
            if !(0.15..=2.0).contains(&dt) {
                continue;
            }
            let mut bpm = 60.0 / dt;
            while bpm < 75.0 {
                bpm *= 2.0;
            }
            while bpm > 155.0 {
                bpm *= 0.5;
            }
            let idx = bpm.round() as usize;
            if (75..=155).contains(&idx) {
                bins[idx] += 1.0;
                bins[idx - 1] += 0.5;
                bins[idx + 1] += 0.5;
            }
        }
    }

    bins[75..=155]
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .filter(|&(_, &score)| score > 1.0)
        .map(|(offset, _)| (75 + offset) as f64)
        .unwrap_or(120.0)
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;

    use super::*;

    #[test]
    fn basic_pitch_extractor_transcribes_a4_sine() {
        let extractor = BasicPitchExtractor::try_new().expect("bundled Basic Pitch should load");
        let sr = 44_100u32;
        let audio: Vec<f32> = (0..(sr as usize * 2))
            .map(|i| 0.5 * (TAU * 440.0 * i as f32 / sr as f32).sin())
            .collect();

        let (notes, _bpm) = extractor
            .extract_stem_notes(&audio, sr, StemRole::Solo, 0.0, 1.0, "test", &mut |_, _| {})
            .expect("Basic Pitch transcription should succeed");

        assert!(
            notes.iter().any(|n| n.pitch == 69),
            "expected A4 (MIDI 69), got: {notes:?}"
        );
    }
}