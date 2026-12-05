use crate::backend::SoundGenerator;
use crate::command::AudioCommand;
use crate::profiler::SampleProfile;

const MAX_SAMPLER_VOICES: usize = 64;
const LOOP_XFADE_SAMPLES: f64 = 192.0;

#[derive(Debug, Clone, Copy)]
pub struct SamplerAdsr {
    pub attack_ms: f32,
    pub decay_ms: f32,
    pub sustain_level: f32,
    pub release_ms: f32,
}

impl Default for SamplerAdsr {
    fn default() -> Self {
        Self {
            attack_ms: 6.0,
            decay_ms: 180.0,
            sustain_level: 0.78,
            release_ms: 260.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum EnvStage {
    #[default]
    Idle,
    Attack,
    Decay,
    Sustain,
    Release,
}

#[derive(Debug, Clone, Copy, Default)]
struct SamplerVoice {
    active: bool,
    key_down: bool,
    channel: u8,
    pitch: u8,
    pos: f64,
    step: f64,
    stage: EnvStage,
    env: f32,
    velocity_gain: f32,
    age: u64,
}

pub struct CustomSamplerBackend {
    profile: SampleProfile,
    engine_sample_rate: f64,
    root_midi: f32,
    loop_sustain: bool,
    adsr: SamplerAdsr,
    voices: [SamplerVoice; MAX_SAMPLER_VOICES],
    sustain_down: [bool; 16],
    age_counter: u64,
}

impl CustomSamplerBackend {
    pub fn new(profile: SampleProfile, engine_sample_rate: u32) -> Self {
        let root_midi = profile.root_midi;
        Self {
            profile,
            engine_sample_rate: engine_sample_rate.max(8_000) as f64,
            root_midi,
            loop_sustain: false,
            adsr: SamplerAdsr::default(),
            voices: [SamplerVoice::default(); MAX_SAMPLER_VOICES],
            sustain_down: [false; 16],
            age_counter: 0,
        }
    }

    pub fn with_settings(mut self, root_midi: f32, loop_sustain: bool, adsr: SamplerAdsr) -> Self {
        self.root_midi = root_midi.clamp(12.0, 108.0);
        self.loop_sustain = loop_sustain;
        self.adsr = adsr;
        self
    }

    fn compute_step(&self, target_midi: u8) -> f64 {
        let sr_ratio = self.profile.sample_rate as f64 / self.engine_sample_rate;
        let semitones = target_midi as f64 - self.root_midi as f64;
        sr_ratio * 2.0_f64.powf(semitones / 12.0)
    }

    fn alloc_voice_index(&self) -> usize {
        if let Some(idx) = self.voices.iter().position(|v| !v.active) {
            return idx;
        }
        self.voices
            .iter()
            .enumerate()
            .min_by_key(|(_, v)| v.age)
            .map(|(i, _)| i)
            .unwrap_or(0)
    }

    fn sample_channel_hermite(buf: &[f32], pos: f64) -> f32 {
        let len = buf.len();
        if len == 0 || pos < 0.0 {
            return 0.0;
        }
        let idx = pos as usize;
        if idx >= len {
            return 0.0;
        }
        let t = (pos - idx as f64) as f32;

        let y0 = buf[idx.saturating_sub(1)];
        let y1 = buf[idx];
        let y2 = buf[(idx + 1).min(len - 1)];
        let y3 = buf[(idx + 2).min(len - 1)];

        // 4-point Catmull-Rom cubic Hermite interpolation
        let c0 = y1;
        let c1 = 0.5 * (y2 - y0);
        let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
        let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
        ((c3 * t + c2) * t + c1) * t + c0
    }

    fn read_stereo(&self, pos: f64) -> (f32, f32) {
        let l = Self::sample_channel_hermite(&self.profile.left, pos);
        let r = Self::sample_channel_hermite(&self.profile.right, pos);

        if self.loop_sustain && self.profile.loop_end > self.profile.loop_start + 256 {
            let loop_end = self.profile.loop_end as f64;
            let loop_start = self.profile.loop_start as f64;
            let xfade = LOOP_XFADE_SAMPLES.min((loop_end - loop_start) * 0.25);

            if pos >= loop_end - xfade && pos < loop_end {
                let alpha = ((pos - (loop_end - xfade)) / xfade).clamp(0.0, 1.0) as f32;
                let wrap_pos = loop_start + (pos - (loop_end - xfade));
                let wl = Self::sample_channel_hermite(&self.profile.left, wrap_pos);
                let wr = Self::sample_channel_hermite(&self.profile.right, wrap_pos);
                return (l * (1.0 - alpha) + wl * alpha, r * (1.0 - alpha) + wr * alpha);
            }
        }

        (l, r)
    }
}

impl SoundGenerator for CustomSamplerBackend {
    fn handle_command(&mut self, cmd: AudioCommand) {
        match cmd {
            AudioCommand::NoteOn {
                channel,
                pitch,
                velocity,
            } => {
                let idx = self.alloc_voice_index();
                self.age_counter += 1;
                self.voices[idx] = SamplerVoice {
                    active: true,
                    key_down: true,
                    channel: channel & 0x0F,
                    pitch: pitch.raw(),
                    pos: 0.0,
                    step: self.compute_step(pitch.raw()),
                    stage: EnvStage::Attack,
                    env: 0.0,
                    velocity_gain: (velocity.raw() as f32 / 127.0).powf(1.3) * 0.45,
                    age: self.age_counter,
                };
            }
            AudioCommand::NoteOff { channel, pitch } => {
                let ch = channel & 0x0F;
                for v in &mut self.voices {
                    if v.active && v.channel == ch && v.pitch == pitch.raw() {
                        v.key_down = false;
                        if !self.sustain_down[ch as usize] {
                            v.stage = EnvStage::Release;
                        }
                    }
                }
            }
            AudioCommand::SustainPedal { channel, down } => {
                let ch = (channel & 0x0F) as usize;
                self.sustain_down[ch] = down;
                if !down {
                    for v in &mut self.voices {
                        if v.active && v.channel as usize == ch && !v.key_down {
                            v.stage = EnvStage::Release;
                        }
                    }
                }
            }
            AudioCommand::SetSamplerAdsr {
                attack_ms,
                decay_ms,
                sustain_level,
                release_ms,
            } => {
                self.adsr = SamplerAdsr {
                    attack_ms: attack_ms.clamp(1.0, 1000.0),
                    decay_ms: decay_ms.clamp(5.0, 3000.0),
                    sustain_level: sustain_level.clamp(0.05, 1.0),
                    release_ms: release_ms.clamp(10.0, 4000.0),
                };
            }
            AudioCommand::SetSamplerOptions {
                root_midi,
                loop_sustain,
            } => {
                self.root_midi = root_midi.clamp(12.0, 108.0);
                self.loop_sustain = loop_sustain;
                let sr_ratio = self.profile.sample_rate as f64 / self.engine_sample_rate;
                let root = self.root_midi as f64;
                for v in &mut self.voices {
                    if v.active {
                        let semitones = v.pitch as f64 - root;
                        v.step = sr_ratio * 2.0_f64.powf(semitones / 12.0);
                    }
                }
            }
            AudioCommand::AllNotesOff => {
                for v in &mut self.voices {
                    if v.active {
                        v.key_down = false;
                        v.stage = EnvStage::Release;
                    }
                }
                self.sustain_down = [false; 16];
            }
            AudioCommand::ProgramChange { .. } | AudioCommand::SetMasterVolume(_) => {}
        }
    }

    fn render_stereo(&mut self, left: &mut [f32], right: &mut [f32]) {
        let sr = self.engine_sample_rate as f32;
        let attack_inc = 1.0 / ((self.adsr.attack_ms * 0.001 * sr).max(1.0));
        let decay_dec = (1.0 - self.adsr.sustain_level)
            / ((self.adsr.decay_ms * 0.001 * sr).max(1.0));
        let release_mul = (-6.0 / (self.adsr.release_ms * 0.001 * sr).max(1.0)).exp();

        let sample_len = self.profile.left.len() as f64;
        let loop_start = self.profile.loop_start as f64;
        let loop_end = self.profile.loop_end as f64;
        let can_loop = self.loop_sustain && self.profile.loop_end > self.profile.loop_start + 256;

        for (out_l, out_r) in left.iter_mut().zip(right.iter_mut()) {
            let mut mix_l = 0.0_f32;
            let mut mix_r = 0.0_f32;

            for v_idx in 0..MAX_SAMPLER_VOICES {
                if !self.voices[v_idx].active {
                    continue;
                }

                let pos = self.voices[v_idx].pos;
                if pos >= sample_len - 1.0 {
                    self.voices[v_idx].active = false;
                    continue;
                }

                let (sl, sr_sample) = self.read_stereo(pos);
                let v = &mut self.voices[v_idx];

                // Advance ADSR envelope
                match v.stage {
                    EnvStage::Idle => {
                        v.active = false;
                        continue;
                    }
                    EnvStage::Attack => {
                        v.env += attack_inc;
                        if v.env >= 1.0 {
                            v.env = 1.0;
                            v.stage = EnvStage::Decay;
                        }
                    }
                    EnvStage::Decay => {
                        v.env -= decay_dec;
                        if v.env <= self.adsr.sustain_level {
                            v.env = self.adsr.sustain_level;
                            v.stage = EnvStage::Sustain;
                        }
                    }
                    EnvStage::Sustain => {
                        v.env = self.adsr.sustain_level;
                    }
                    EnvStage::Release => {
                        v.env *= release_mul;
                        if v.env < 0.0005 {
                            v.active = false;
                            continue;
                        }
                    }
                }

                let gain = v.env * v.velocity_gain;
                mix_l += sl * gain;
                mix_r += sr_sample * gain;

                // Advance playhead
                v.pos += v.step;
                if can_loop && v.stage != EnvStage::Release && v.pos >= loop_end {
                    let loop_len = loop_end - loop_start;
                    v.pos = loop_start + ((v.pos - loop_start) % loop_len);
                } else if v.pos >= sample_len - 1.0 {
                    v.active = false;
                }
            }

            *out_l = mix_l.tanh();
            *out_r = mix_r.tanh();
        }
    }
}