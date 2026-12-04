// policy.rs
use crate::types::{MidiPitch, NoteId, Tick};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockDirective {
    Advance,
    HoldAt(Tick),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteFeedback {
    Hit { note_id: NoteId, timing_error_ms: i32 },
    WrongPitch { pitch: MidiPitch },
    Missed { note_id: NoteId },
}

pub trait LessonPolicy: Send {
    fn evaluate_tick(
        &mut self,
        current_tick: Tick,
        proposed_tick: Tick,
        held_pitches: &[bool; 128],
    ) -> ClockDirective;

    fn on_note_on(&mut self, pitch: MidiPitch, current_tick: Tick) -> Option<NoteFeedback>;
    fn reset(&mut self, seek_tick: Tick);
}