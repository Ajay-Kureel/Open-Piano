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
    AllNotesOff,
    SetMasterVolume(f32),
}