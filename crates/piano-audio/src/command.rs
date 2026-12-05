use piano_core::types::{MidiPitch, Velocity};

/// Stack-allocated (`Copy`) command sent over the lock-free ring buffer to the audio thread.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AudioCommand {
    NoteOn {
        channel: u8,
        pitch: MidiPitch,
        velocity: Velocity,
    },
    NoteOff {
        channel: u8,
        pitch: MidiPitch,
    },
    SustainPedal {
        channel: u8,
        down: bool,
    },
    ProgramChange {
        channel: u8,
        program: u8,
    },
    SetSamplerAdsr {
        attack_ms: f32,
        decay_ms: f32,
        sustain_level: f32,
        release_ms: f32,
    },
    SetSamplerOptions {
        root_midi: f32,
        loop_sustain: bool,
    },
    AllNotesOff,
    SetMasterVolume(f32),
}