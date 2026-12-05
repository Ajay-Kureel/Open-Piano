use std::f32::consts::TAU;

use piano_core::score::SongProject;
use rustfft::FftPlanner;
use rustfft::num_complex::Complex;

use crate::IngestError;
use crate::arranger::{PianoArranger, RawStemNote, StemNoteBundle};

const TARGET_SR: u32 = 11_025;
const FFT_SIZE: usize = 4096;
const HOP_MS: f32 = 35.0;

#[derive(Debug, Clone)]
pub struct AudioBuffer {
    pub title: String,
    pub sample_rate: u32,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
}

impl AudioBuffer {
    pub fn from_mono(title: String, sample_rate: u32, mono: Vec<f32>) -> Self {
        Self {
            title,
            sample_rate,
            right: mono.clone(),
            left: mono,
        }
    }

    pub fn to_mono(&self) -> Vec<f32> {
        self.left
            .iter()
            .zip(self.right.iter())
            .map(|(&l, &r)| 0.5 * (l + r))
            .collect()
    }
}

/// Strategy trait for all audio-to-piano-project transcribers.
pub trait AudioTranscriber: Send + Sync {
    fn name(&self) -> &'static str;

    fn transcribe(
        &self,
        audio: &AudioBuffer,
        on_progress: &mut dyn FnMut(f32, &str),
    ) -> Result<SongProject, IngestError>;
}

#[derive(Debug, Clone)]
pub struct SpectralDspTranscriber {
    pub min_pitch: u8,
    pub max_pitch: u8,
    pub max_polyphony: usize,
    pub onset_threshold: f32,
    pub sustain_threshold: f32,
    pub min_note_ms: f32,
}

impl Default for SpectralDspTranscriber {
    fn default() -> Self {
        Self {
            min_pitch: 36,
            max_pitch: 96,
            max_polyphony: 5,
            onset_threshold: 0.28,
            sustain_threshold: 0.16,
            min_note_ms: 85.0,
        }
    }
}

impl SpectralDspTranscriber {
    pub fn new() -> Self {
        Self::default()
    }

    /// Tuned for an isolated HTDemucs `vocals` stem (monophonic lead melody).
    pub fn for_vocals_stem() -> Self {
        Self {
            min_pitch: 48, // C3
            max_pitch: 92, // Ab6
            max_polyphony: 1,
            onset_threshold: 0.25,
            sustain_threshold: 0.14,
            min_note_ms: 95.0,
        }
    }

    /// Tuned for an isolated HTDemucs `bass` stem (monophonic low root line).
    pub fn for_bass_stem() -> Self {
        Self {
            min_pitch: 28, // E1
            max_pitch: 64, // E4
            max_polyphony: 1,
            onset_threshold: 0.26,
            sustain_threshold: 0.15,
            min_note_ms: 120.0,
        }
    }

    /// Tuned for an isolated HTDemucs `other` stem (chords, piano, guitar, synths).
    pub fn for_harmony_stem() -> Self {
        Self {
            min_pitch: 40, // E2
            max_pitch: 84, // C6
            max_polyphony: 3,
            onset_threshold: 0.30,
            sustain_threshold: 0.18,
            min_note_ms: 120.0,
        }
    }

    /// Extracts raw `(notes, estimated_bpm)` from a mono audio slice.
    pub fn extract_raw_notes(
        &self,
        mono_input: &[f32],
        sample_rate: u32,
        progress_start: f32,
        progress_end: f32,
        stage_label: &str,
        on_progress: &mut dyn FnMut(f32, &str),
    ) -> Result<(Vec<RawStemNote>, f64), IngestError> {
        if mono_input.len() < 512 {
            return Ok((Vec::new(), 120.0));
        }

        let (mono, sr) = downsample_box(mono_input, sample_rate, TARGET_SR);
        let hop_samples = ((sr as f32 * HOP_MS * 0.001).round() as usize).max(64);
        let frame_sec = hop_samples as f64 / sr as f64;

        let num_frames = if mono.len() > FFT_SIZE {
            (mono.len() - FFT_SIZE) / hop_samples + 1
        } else {
            1
        };

        let window: Vec<f32> = (0..FFT_SIZE)
            .map(|i| 0.5 * (1.0 - (TAU * i as f32 / (FFT_SIZE - 1) as f32).cos()))
            .collect();

        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);

        let bin_hz = sr as f32 / FFT_SIZE as f32;
        let half_bins = FFT_SIZE / 2;

        let mut pitch_bins = [(0.0_f32, 0.0_f32, 0.0_f32); 128];
        for (p, slot) in pitch_bins.iter_mut().enumerate() {
            let f0 = 440.0 * 2.0_f32.powf((p as f32 - 69.0) / 12.0);
            *slot = (f0 / bin_hz, (2.0 * f0) / bin_hz, (3.0 * f0) / bin_hz);
        }

        let mut fft_buf = vec![Complex::new(0.0_f32, 0.0_f32); FFT_SIZE];
        let mut mag = vec![0.0_f32; half_bins];
        let mut salience_frames: Vec<[f32; 128]> = Vec::with_capacity(num_frames);
        let mut frame_peaks: Vec<f32> = Vec::with_capacity(num_frames);

        for frame_idx in 0..num_frames {
            if frame_idx % 64 == 0 {
                let frac = frame_idx as f32 / num_frames.max(1) as f32;
                let pct = progress_start + (progress_end - progress_start) * frac;
                on_progress(pct, stage_label);
            }

            let offset = frame_idx * hop_samples;
            for i in 0..FFT_SIZE {
                let sample = mono.get(offset + i).copied().unwrap_or(0.0);
                fft_buf[i] = Complex::new(sample * window[i], 0.0);
            }

            fft.process(&mut fft_buf);

            for (m, c) in mag.iter_mut().zip(fft_buf.iter().take(half_bins)) {
                *m = c.norm();
            }

            let mut salience = [0.0_f32; 128];
            for p in self.min_pitch..=self.max_pitch {
                let (b1, b2, b3) = pitch_bins[p as usize];
                let e1 = sample_bin_peak(&mag, b1);
                let e2 = sample_bin_peak(&mag, b2);
                let e3 = sample_bin_peak(&mag, b3);
                salience[p as usize] = 0.72 * e1 + 0.20 * e2 + 0.08 * e3;
            }

            // Overtone ghost suppression
            for p in self.min_pitch..=self.max_pitch {
                let base = salience[p as usize];
                if base <= 0.0 {
                    continue;
                }
                let oct = p.saturating_add(12);
                if oct <= self.max_pitch {
                    salience[oct as usize] = (salience[oct as usize] - base * 0.55).max(0.0);
                }
                let twelfth = p.saturating_add(19);
                if twelfth <= self.max_pitch {
                    salience[twelfth as usize] = (salience[twelfth as usize] - base * 0.30).max(0.0);
                }
            }

            let mut top: Vec<(u8, f32)> = (self.min_pitch..=self.max_pitch)
                .filter_map(|p| {
                    let e = salience[p as usize];
                    (e > 0.0).then_some((p, e))
                })
                .collect();
            top.sort_by(|a, b| b.1.total_cmp(&a.1));

            let mut filtered = [0.0_f32; 128];
            let mut peak = 0.0_f32;
            for &(p, e) in top.iter().take(self.max_polyphony) {
                filtered[p as usize] = e;
                peak = peak.max(e);
            }

            frame_peaks.push(peak);
            salience_frames.push(filtered);
        }

        let mut sorted_peaks: Vec<f32> = frame_peaks.iter().copied().filter(|&p| p > 0.0).collect();
        if sorted_peaks.is_empty() {
            return Ok((Vec::new(), 120.0));
        }
        sorted_peaks.sort_by(|a, b| a.total_cmp(b));
        let norm_ref = sorted_peaks[((sorted_peaks.len() - 1) * 97) / 100].max(1e-6);

        let min_frames = ((self.min_note_ms / HOP_MS).ceil() as usize).max(2);
        let mut active: [Option<(usize, f32, f32)>; 128] = [None; 128];
        let mut raw_notes: Vec<RawStemNote> = Vec::new();
        let mut onset_flux: Vec<f32> = Vec::with_capacity(salience_frames.len());
        let mut prev_norm = [0.0_f32; 128];

        for (frame_idx, frame) in salience_frames.iter().enumerate() {
            let mut flux = 0.0_f32;

            for p in self.min_pitch..=self.max_pitch {
                let idx = p as usize;
                let energy = (frame[idx] / norm_ref).min(1.5);
                flux += (energy - prev_norm[idx]).max(0.0);
                prev_norm[idx] = energy;

                match active[idx] {
                    None => {
                        if energy >= self.onset_threshold {
                            active[idx] = Some((frame_idx, energy, energy));
                        }
                    }
                    Some((start_frame, mut peak_e, last_e)) => {
                        let re_attack = energy >= self.onset_threshold
                            && energy > last_e * 1.65
                            && frame_idx.saturating_sub(start_frame) >= min_frames;

                        if energy < self.sustain_threshold || re_attack {
                            let len_frames = frame_idx.saturating_sub(start_frame);
                            if len_frames >= min_frames {
                                raw_notes.push(RawStemNote {
                                    pitch: p,
                                    start_sec: start_frame as f64 * frame_sec,
                                    duration_sec: len_frames as f64 * frame_sec,
                                    strength: peak_e.min(1.0),
                                });
                            }
                            active[idx] = if re_attack {
                                Some((frame_idx, energy, energy))
                            } else {
                                None
                            };
                        } else {
                            peak_e = peak_e.max(energy);
                            active[idx] = Some((start_frame, peak_e, energy));
                        }
                    }
                }
            }
            onset_flux.push(flux);
        }

        let end_frame = salience_frames.len();
        for p in self.min_pitch..=self.max_pitch {
            if let Some((start_frame, peak_e, _)) = active[p as usize] {
                let len_frames = end_frame.saturating_sub(start_frame);
                if len_frames >= min_frames {
                    raw_notes.push(RawStemNote {
                        pitch: p,
                        start_sec: start_frame as f64 * frame_sec,
                        duration_sec: len_frames as f64 * frame_sec,
                        strength: peak_e.min(1.0),
                    });
                }
            }
        }

        let bpm = estimate_bpm(&onset_flux, frame_sec);
        Ok((raw_notes, bpm))
    }
}

impl AudioTranscriber for SpectralDspTranscriber {
    fn name(&self) -> &'static str {
        "Solo Instrument (Fast Spectral + Arranger)"
    }

    fn transcribe(
        &self,
        audio: &AudioBuffer,
        on_progress: &mut dyn FnMut(f32, &str),
    ) -> Result<SongProject, IngestError> {
        let mono = audio.to_mono();
        let (notes, bpm) = self.extract_raw_notes(
            &mono,
            audio.sample_rate,
            0.40,
            0.90,
            "Analyzing solo instrument frequencies...",
            on_progress,
        )?;
        if notes.is_empty() {
            return Err(IngestError::TranscriptionFailed(
                "no clear tonal notes detected in audio".into(),
            ));
        }

        // Partition solo notes into upper melody and lower accompaniment for PianoArranger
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

fn sample_bin_peak(mag: &[f32], fractional_bin: f32) -> f32 {
    if fractional_bin < 1.0 || fractional_bin >= (mag.len() - 1) as f32 {
        return 0.0;
    }
    let lo = fractional_bin.floor() as usize;
    let hi = (lo + 1).min(mag.len() - 1);
    mag[lo].max(mag[hi])
}

fn downsample_box(input: &[f32], src_sr: u32, target_sr: u32) -> (Vec<f32>, u32) {
    if src_sr <= target_sr || src_sr == 0 {
        return (input.to_vec(), src_sr.max(1));
    }

    let ratio = src_sr as f64 / target_sr as f64;
    let out_len = ((input.len() as f64) / ratio).floor() as usize;
    let mut out = Vec::with_capacity(out_len);

    for i in 0..out_len {
        let start = (i as f64 * ratio).floor() as usize;
        let end = (((i + 1) as f64 * ratio).ceil() as usize).min(input.len());
        if start >= end {
            out.push(0.0);
        } else {
            let sum: f32 = input[start..end].iter().sum();
            out.push(sum / (end - start) as f32);
        }
    }

    (out, target_sr)
}

fn estimate_bpm(flux: &[f32], frame_sec: f64) -> f64 {
    if flux.len() < 40 {
        return 120.0;
    }

    let min_lag = ((60.0 / 160.0) / frame_sec).round() as usize;
    let max_lag = (((60.0 / 70.0) / frame_sec).round() as usize).min(flux.len() / 2);
    if min_lag >= max_lag || min_lag == 0 {
        return 120.0;
    }

    let mut best_lag = min_lag;
    let mut best_score = 0.0_f64;

    for lag in min_lag..=max_lag {
        let mut score = 0.0_f64;
        for i in 0..(flux.len() - lag) {
            score += (flux[i] * flux[i + lag]) as f64;
        }
        if score > best_score {
            best_score = score;
            best_lag = lag;
        }
    }

    if best_score <= 1e-6 {
        120.0
    } else {
        (60.0 / (best_lag as f64 * frame_sec)).clamp(70.0, 160.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spectral_transcriber_detects_chord_and_splits_hands() {
        let sr = 44_100;
        let total_samples = sr as usize * 2;
        let mut mono = vec![0.0_f32; total_samples];

        // 0.0s..1.0s: C4 (261.63 Hz) + G4 (392.00 Hz)
        for (i, sample) in mono.iter_mut().take(sr as usize).enumerate() {
            let t = i as f32 / sr as f32;
            *sample = 0.45 * (TAU * 261.63 * t).sin() + 0.45 * (TAU * 392.00 * t).sin();
        }
        // 1.0s..2.0s: G3 (196.00 Hz) bass note
        for (i, sample) in mono.iter_mut().skip(sr as usize).enumerate() {
            let t = i as f32 / sr as f32;
            *sample = 0.7 * (TAU * 196.00 * t).sin();
        }

        let buf = AudioBuffer::from_mono("Synthetic Song".into(), sr, mono);
        let project = SpectralDspTranscriber::new()
            .transcribe(&buf, &mut |_, _| {})
            .expect("should transcribe synthetic audio");

        assert_eq!(project.tracks.len(), 2);
        let rh_pitches: Vec<u8> = project.tracks[0].notes.iter().map(|n| n.pitch.raw()).collect();
        let lh_pitches: Vec<u8> = project.tracks[1].notes.iter().map(|n| n.pitch.raw()).collect();

        assert!(rh_pitches.contains(&67) || rh_pitches.contains(&60));
        assert!(lh_pitches.contains(&55));
    }
}