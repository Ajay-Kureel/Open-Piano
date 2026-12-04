use serde::{Deserialize, Serialize};

/// Musical time measured in PPQ ticks (independent of playback speed).
pub type Tick = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TrackId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct NoteId(pub u32);

/// Validated MIDI pitch (0..=127, where 60 = C4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct MidiPitch(u8);

impl MidiPitch {
    pub const MIN: u8 = 0;
    pub const MAX: u8 = 127;

    pub fn new(value: u8) -> Option<Self> {
        (value <= Self::MAX).then_some(Self(value))
    }

    pub fn raw(self) -> u8 {
        self.0
    }

    /// Transposes by semitones (e.g., ±12 for octave shifts), returning None if out of MIDI range.
    pub fn transpose(self, semitones: i8) -> Option<Self> {
        let shifted = self.0 as i16 + semitones as i16;
        if (Self::MIN as i16..=Self::MAX as i16).contains(&shifted) {
            Some(Self(shifted as u8))
        } else {
            None
        }
    }
}

/// Validated MIDI velocity (0..=127).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Velocity(u8);

impl Velocity {
    pub fn new(value: u8) -> Self {
        Self(value.min(127))
    }

    pub fn raw(self) -> u8 {
        self.0
    }
}