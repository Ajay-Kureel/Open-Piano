use std::f32::consts::TAU;
use std::fs::File;
use std::path::Path;
use std::sync::Arc;

use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};
use thiserror::Error;

use crate::command::AudioCommand;

#[derive(Debug, Error)]
pub enum BackendError {
    #[error("failed to open soundfont file: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid soundfont or synthesizer settings: {0}")]
    SoundFont(String),
}

/// Strategy trait for all audio generators (SoundFont, Fallback Synth, Phase 3 Custom Sampler).
pub trait SoundGenerator: Send {
    fn handle_command(&mut self, cmd: AudioCommand);
    fn render_stereo(&mut self, left: &mut [f32], right: &mut [f32]);
}

// ---------------------------------------------------------------------------
// 1. SoundFontBackend (rustysynth)
// ---------------------------------------------------------------------------

pub struct SoundFontBackend {
    synth: Synthesizer,
}

impl SoundFontBackend {
    pub fn from_sf2_file(path: &Path, sample_rate: u32) -> Result<Self, BackendError> {
        let mut file = File::open(path)?;
        let sf = Arc::new(
            SoundFont::new(&mut file).map_err(|e| BackendError::SoundFont(e.to_string()))?,
        );
        let settings = SynthesizerSettings::new(sample_rate as i32);
        let synth = Synthesizer::new(&sf, &settings)
            .map_err(|e| BackendError::SoundFont(e.to_string()))?;
        Ok(Self { synth })
    }
}

impl SoundGenerator for SoundFontBackend {
    fn handle_command(&mut self, cmd: AudioCommand) {
        match cmd {
            AudioCommand::NoteOn {
                channel,
                pitch,
                velocity,
            } => {
                self.synth
                    .note_on(channel as i32, pitch.raw() as i32, velocity.raw() as i32);
            }
            AudioCommand::NoteOff { channel, pitch } => {
                self.synth.note_off(channel as i32, pitch.raw() as i32);
            }
            AudioCommand::SustainPedal { channel, down } => {
                let value = if down { 127 } else { 0 };
                self.synth
                    .process_midi_message(channel as i32, 0xB0, 64, value);
            }
            AudioCommand::ProgramChange { channel, program } => {
                self.synth
                    .process_midi_message(channel as i32, 0xC0, program as i32, 0);
            }
            AudioCommand::AllNotesOff => {
                self.synth.note_off_all(false);
            }
            AudioCommand::SetMasterVolume(_) => {} // Applied at master mix stage
            _ => {}
        }
    }

    fn render_stereo(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.synth.render(left, right);
    }
}

// ---------------------------------------------------------------------------
// 2. FallbackPianoBackend (Zero-Asset 64-Voice Polyphonic Electric Piano)
// ---------------------------------------------------------------------------

const MAX_VOICES: usize = 64;

#[derive(Debug, Clone, Copy, Default)]
struct Voice {
    active: bool,
    key_down: bool,
    channel: u8,
    pitch: u8,
    phase: f32,
    phase_inc: f32,
    env: f32,
    in_attack: bool,
    velocity_gain: f32,
    age: u64,
}

pub struct FallbackPianoBackend {
    sample_rate: f32,
    voices: [Voice; MAX_VOICES],
    sustain_down: [bool; 16],
    age_counter: u64,
}

impl FallbackPianoBackend {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate: sample_rate.max(8_000) as f32,
            voices: [Voice::default(); MAX_VOICES],
            sustain_down: [false; 16],
            age_counter: 0,
        }
    }

    fn midi_to_hz(pitch: u8) -> f32 {
        440.0 * 2.0_f32.powf((pitch as f32 - 69.0) / 12.0)
    }

    fn alloc_voice_index(&self) -> usize {
        if let Some(idx) = self.voices.iter().position(|v| !v.active) {
            return idx;
        }
        // Voice stealing: reclaim the oldest active voice
        self.voices
            .iter()
            .enumerate()
            .min_by_key(|(_, v)| v.age)
            .map(|(i, _)| i)
            .unwrap_or(0)
    }
}

impl SoundGenerator for FallbackPianoBackend {
    fn handle_command(&mut self, cmd: AudioCommand) {
        match cmd {
            AudioCommand::NoteOn {
                channel,
                pitch,
                velocity,
            } => {
                let idx = self.alloc_voice_index();
                self.age_counter += 1;
                let freq = Self::midi_to_hz(pitch.raw());
                self.voices[idx] = Voice {
                    active: true,
                    key_down: true,
                    channel: channel & 0x0F,
                    pitch: pitch.raw(),
                    phase: 0.0,
                    phase_inc: TAU * freq / self.sample_rate,
                    env: 0.0,
                    in_attack: true,
                    velocity_gain: (velocity.raw() as f32 / 127.0).powf(1.4) * 0.35,
                    age: self.age_counter,
                };
            }
            AudioCommand::NoteOff { channel, pitch } => {
                let ch = channel & 0x0F;
                for v in &mut self.voices {
                    if v.active && v.channel == ch && v.pitch == pitch.raw() {
                        v.key_down = false;
                    }
                }
            }
            AudioCommand::SustainPedal { channel, down } => {
                self.sustain_down[(channel & 0x0F) as usize] = down;
            }
            AudioCommand::AllNotesOff => {
                for v in &mut self.voices {
                    v.key_down = false;
                }
                self.sustain_down = [false; 16];
            }
            AudioCommand::ProgramChange { .. } | AudioCommand::SetMasterVolume(_) => {}
            _ => {}
        }
    }

    fn render_stereo(&mut self, left: &mut [f32], right: &mut [f32]) {
        let attack_step = 1.0 / (0.004 * self.sample_rate); // 4 ms snappy hammer attack
        let hold_decay = (-1.6 / self.sample_rate).exp(); // Natural piano string decay
        let release_decay = (-14.0 / self.sample_rate).exp(); // Clean key-up damping

        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let mut mix = 0.0_f32;

            for v in &mut self.voices {
                if !v.active {
                    continue;
                }

                if v.in_attack {
                    v.env += attack_step;
                    if v.env >= 1.0 {
                        v.env = 1.0;
                        v.in_attack = false;
                    }
                } else {
                    let sustained = self.sustain_down[v.channel as usize];
                    v.env *= if v.key_down || sustained {
                        hold_decay
                    } else {
                        release_decay
                    };
                    if v.env < 0.0005 {
                        v.active = false;
                        continue;
                    }
                }

                // Warm electric-piano harmonic blend (fundamental + 2nd + soft 3rd)
                let p = v.phase;
                let tone = p.sin() + 0.25 * (2.0 * p).sin() * v.env + 0.08 * (3.0 * p).sin() * v.env;
                mix += tone * v.env * v.velocity_gain;

                v.phase += v.phase_inc;
                if v.phase >= TAU {
                    v.phase -= TAU;
                }
            }

            let out = mix.tanh(); // Soft limiter prevents harsh clipping on big chords
            *l = out;
            *r = out;
        }
    }
}