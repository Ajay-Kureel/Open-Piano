use serde::{Deserialize, Serialize};
use crate::tempo::TempoMap;
use crate::types::{MidiPitch, NoteId, Tick, TrackId, Velocity};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Hand {
    Left,
    Right,
    Both,
    Unassigned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackRole {
    AutoPlay,      // Audio engine plays this track automatically
    UserPractice,  // Muted for auto-play; gated/graded by LessonPolicy
    Muted,         // Ignored by both audio and lesson evaluation
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum InstrumentProfile {
    AcousticPiano,
    ElectricPiano,
    PercussionKit,
    CustomTone { tone_id: String }, // Phase 3 user-sampled tones
    MidiProgram(u8),                // General MIDI fallback (0..=127)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeSignature {
    pub tick: Tick,
    pub numerator: u8,
    pub denominator: u8, // Stored as actual denominator (4, 8, etc.)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteEvent {
    pub id: NoteId,
    pub pitch: MidiPitch,
    pub start_tick: Tick,
    pub duration_ticks: Tick,
    pub velocity: Velocity,
    pub hand: Hand,
    pub finger: Option<u8>, // 1..=5 for Phase 5 hand overlays
}

impl NoteEvent {
    pub fn end_tick(&self) -> Tick {
        self.start_tick.saturating_add(self.duration_ticks)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    pub id: TrackId,
    pub name: String,
    pub instrument: InstrumentProfile,
    pub role: TrackRole,
    pub octave_offset: i8, // Per-track transposition in octaves
    pub notes: Vec<NoteEvent>, // Invariant: always sorted by (start_tick, pitch)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SongProject {
    pub title: String,
    pub ppq: u16, // Pulses Per Quarter Note (e.g., 480 or 960)
    pub tempo_map: TempoMap,
    pub time_signatures: Vec<TimeSignature>,
    pub tracks: Vec<Track>,
}