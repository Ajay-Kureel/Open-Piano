use std::fs::File;
use std::io::ErrorKind;
use std::path::Path;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use thiserror::Error;

const MAX_SAMPLE_SECONDS: usize = 10;
const TRIM_START_THRESHOLD: f32 = 0.006; // ~-44 dB
const TRIM_END_THRESHOLD: f32 = 0.003;   // ~-50 dB
const YIN_MIN_HZ: f32 = 65.0;            // ~C2
const YIN_MAX_HZ: f32 = 1500.0;          // ~F#6

#[derive(Debug, Error)]
pub enum SampleProfileError {
    #[error("failed to open audio file: {0}")]
    Io(#[from] std::io::Error),
    #[error("unsupported or corrupt audio file: {0}")]
    Decode(String),
    #[error("audio clip contains no audible samples")]
    EmptyAudio,
}

#[derive(Debug, Clone)]
pub struct SampleProfile {
    pub name: String,
    pub sample_rate: u32,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
    pub detected_hz: Option<f32>,
    /// Exact fractional MIDI pitch (e.g., 69.0 = A4 440Hz). Falls back to 60.0 (C4) if unpitched.
    pub root_midi: f32,
    pub loop_start: usize,
    pub loop_end: usize,
}

impl SampleProfile {
    pub fn duration_secs(&self) -> f32 {
        self.left.len() as f32 / self.sample_rate.max(1) as f32
    }

    pub fn from_file(path: &Path) -> Result<Self, SampleProfileError> {
        let file = File::open(path)?;
        let mss = MediaSourceStream::new(Box::new(file), Default::default());

        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }

        let probed = symphonia::default::get_probe()
            .format(
                &hint,
                mss,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .map_err(|e| SampleProfileError::Decode(e.to_string()))?;

        let mut format = probed.format;
        let track = format
            .default_track()
            .filter(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .or_else(|| {
                format
                    .tracks()
                    .iter()
                    .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            })
            .ok_or_else(|| SampleProfileError::Decode("no supported audio track found".into()))?;

        let track_id = track.id;
        let mut decoder = symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .map_err(|e| SampleProfileError::Decode(e.to_string()))?;

        let mut sample_rate: Option<u32> = track.codec_params.sample_rate;
        let mut left: Vec<f32> = Vec::new();
        let mut right: Vec<f32> = Vec::new();

        loop {
            let packet = match format.next_packet() {
                Ok(p) => p,
                Err(SymphoniaError::IoError(err)) if err.kind() == ErrorKind::UnexpectedEof => {
                    break;
                }
                Err(SymphoniaError::ResetRequired) => {
                    decoder.reset();
                    continue;
                }
                Err(e) => return Err(SampleProfileError::Decode(e.to_string())),
            };

            if packet.track_id() != track_id {
                continue;
            }

            let decoded = match decoder.decode(&packet) {
                Ok(buf) => buf,
                Err(SymphoniaError::DecodeError(_)) => continue,
                Err(e) => return Err(SampleProfileError::Decode(e.to_string())),
            };

            let spec = *decoded.spec();
            let sr = sample_rate.get_or_insert(spec.rate);
            let max_frames = (*sr as usize).saturating_mul(MAX_SAMPLE_SECONDS);
            let ch_count = spec.channels.count().max(1);

            let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
            buf.copy_interleaved_ref(decoded);

            for frame in buf.samples().chunks(ch_count) {
                if left.len() >= max_frames {
                    break;
                }
                let l = frame[0];
                let r = if ch_count > 1 { frame[1] } else { l };
                left.push(l);
                right.push(r);
            }

            if left.len() >= max_frames {
                break;
            }
        }

        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Custom Tone")
            .to_string();

        Self::from_pcm(name, sample_rate.unwrap_or(44_100), left, right)
    }

    /// Trims silence, normalizes gain, estimates root pitch via YIN, and locates loop points.
    pub fn from_pcm(
        name: String,
        sample_rate: u32,
        left: Vec<f32>,
        right: Vec<f32>,
    ) -> Result<Self, SampleProfileError> {
        let len = left.len().min(right.len());
        if len < 32 {
            return Err(SampleProfileError::EmptyAudio);
        }

        let start = (0..len)
            .find(|&i| left[i].abs().max(right[i].abs()) > TRIM_START_THRESHOLD)
            .ok_or(SampleProfileError::EmptyAudio)?;
        let end = (start..len)
            .rev()
            .find(|&i| left[i].abs().max(right[i].abs()) > TRIM_END_THRESHOLD)
            .unwrap_or(len - 1);

        // Preserve a tiny 16-frame pre-roll so sharp attacks aren't clipped
        let trim_start = start.saturating_sub(16);
        let trim_end = (end + 1).min(len);
        if trim_end.saturating_sub(trim_start) < 32 {
            return Err(SampleProfileError::EmptyAudio);
        }

        let mut trimmed_l = left[trim_start..trim_end].to_vec();
        let mut trimmed_r = right[trim_start..trim_end].to_vec();

        // Peak normalize to 0.95
        let peak = trimmed_l
            .iter()
            .chain(trimmed_r.iter())
            .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
        if peak < 1e-6 {
            return Err(SampleProfileError::EmptyAudio);
        }
        let gain = 0.95 / peak;
        for (l, r) in trimmed_l.iter_mut().zip(trimmed_r.iter_mut()) {
            *l *= gain;
            *r *= gain;
        }

        // Mono mixdown for pitch & loop analysis
        let mono: Vec<f32> = trimmed_l
            .iter()
            .zip(trimmed_r.iter())
            .map(|(&l, &r)| 0.5 * (l + r))
            .collect();

        let detected_hz = detect_pitch_yin(&mono, sample_rate);
        let root_midi = detected_hz
            .map(|hz| (69.0 + 12.0 * (hz / 440.0).log2()).clamp(12.0, 108.0))
            .unwrap_or(60.0);

        let (loop_start, loop_end) = find_sustain_loop(&mono, sample_rate, detected_hz);

        Ok(Self {
            name,
            sample_rate,
            left: trimmed_l,
            right: trimmed_r,
            detected_hz,
            root_midi,
            loop_start,
            loop_end,
        })
    }
}

/// Pure-Rust YIN fundamental frequency estimator with parabolic sub-sample interpolation.
pub fn detect_pitch_yin(mono: &[f32], sample_rate: u32) -> Option<f32> {
    let sr = sample_rate as f32;
    let tau_min = (sr / YIN_MAX_HZ).floor().max(2.0) as usize;
    let tau_max = (sr / YIN_MIN_HZ).ceil() as usize;

    // Pick a stable analysis slice slightly after the initial transient (up to 4096 samples)
    let win_len = mono.len().min(4096);
    if win_len < tau_min * 3 {
        return None;
    }
    let half = (win_len / 2).min(tau_max + 2);
    if half <= tau_min + 2 {
        return None;
    }

    let skip = if mono.len() > win_len + (sample_rate as usize / 25) {
        sample_rate as usize / 25 // Skip first ~40ms percussive transient if clip is long enough
    } else {
        0
    };
    let slice = &mono[skip..(skip + win_len).min(mono.len())];
    let max_tau = (half - 1).min(tau_max);
    let integration_len = slice.len() - max_tau - 1;
    if integration_len < 32 {
        return None;
    }

    // 1. Squared difference function d(tau)
    let mut diff = vec![0.0_f32; max_tau + 1];
    for tau in 1..=max_tau {
        let mut sum = 0.0_f32;
        for i in 0..integration_len {
            let delta = slice[i] - slice[i + tau];
            sum += delta * delta;
        }
        diff[tau] = sum;
    }

    // 2. Cumulative mean normalized difference d'(tau)
    let mut cmnd = vec![1.0_f32; max_tau + 1];
    let mut running_sum = 0.0_f32;
    for tau in 1..=max_tau {
        running_sum += diff[tau];
        cmnd[tau] = if running_sum > 1e-12 {
            diff[tau] * (tau as f32) / running_sum
        } else {
            1.0
        };
    }

    // 3. First local minimum below strict threshold (0.15), else global best under 0.35
    let mut chosen_tau: Option<usize> = None;
    let mut t = tau_min;
    while t < max_tau {
        if cmnd[t] < 0.15 {
            while t + 1 < max_tau && cmnd[t + 1] < cmnd[t] {
                t += 1;
            }
            chosen_tau = Some(t);
            break;
        }
        t += 1;
    }

    let tau = match chosen_tau {
        Some(best) => best,
        None => {
            let (best_idx, &best_val) = cmnd[tau_min..max_tau]
                .iter()
                .enumerate()
                .min_by(|a, b| a.1.total_cmp(b.1))?;
            if best_val > 0.35 {
                return None; // Likely unpitched/percussive sound
            }
            tau_min + best_idx
        }
    };

    // 4. Parabolic interpolation around tau for sub-cent pitch accuracy
    let better_tau = if tau > 1 && tau + 1 < cmnd.len() {
        let s0 = cmnd[tau - 1];
        let s1 = cmnd[tau];
        let s2 = cmnd[tau + 1];
        let denom = 2.0 * (2.0 * s1 - s2 - s0);
        if denom.abs() > 1e-12 {
            tau as f32 + (s2 - s0) / denom
        } else {
            tau as f32
        }
    } else {
        tau as f32
    };

    if better_tau > 0.0 {
        Some(sr / better_tau)
    } else {
        None
    }
}

/// Locates upward zero-crossings in the sustain body for click-free looping.
fn find_sustain_loop(mono: &[f32], sample_rate: u32, detected_hz: Option<f32>) -> (usize, usize) {
    let n = mono.len();
    if n < 512 {
        return (0, n.saturating_sub(1));
    }

    let search_start = (n as f32 * 0.25) as usize;
    let search_end = (n as f32 * 0.78) as usize;

    let loop_start = (search_start..search_end)
        .find(|&i| i > 0 && mono[i - 1] <= 0.0 && mono[i] > 0.0)
        .unwrap_or(search_start);

    // Align loop end to an integer multiple of detected pitch period if available
    let target_end = if let Some(hz) = detected_hz {
        let period = (sample_rate as f32 / hz).max(8.0);
        let available = search_end.saturating_sub(loop_start) as f32;
        let cycles = (available / period).floor().max(1.0);
        (loop_start + (cycles * period).round() as usize).min(n - 2)
    } else {
        search_end
    };

    let loop_end = (target_end.saturating_sub(64)..=(target_end + 64).min(n - 2))
        .find(|&i| i > loop_start + 128 && mono[i - 1] <= 0.0 && mono[i] > 0.0)
        .unwrap_or(target_end.max(loop_start + 128).min(n - 2));

    (loop_start, loop_end)
}