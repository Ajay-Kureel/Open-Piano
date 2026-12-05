use piano_core::types::Velocity;

use crate::types::{InputAction, TimestampedInput};

pub trait InputModifier: Send {
    fn process(&mut self, event: TimestampedInput) -> Option<TimestampedInput>;
}

/// Applies a global semitone/octave shift to incoming NoteOn/NoteOff events.
pub struct OctaveTransposeModifier {
    pub octaves: i8,
}

impl InputModifier for OctaveTransposeModifier {
    fn process(&mut self, mut event: TimestampedInput) -> Option<TimestampedInput> {
        let semitones = self.octaves.saturating_mul(12);
        if semitones == 0 {
            return Some(event);
        }
        match &mut event.action {
            InputAction::NoteOn { pitch, .. } | InputAction::NoteOff { pitch, .. } => {
                *pitch = pitch.transpose(semitones)?;
            }
            _ => {}
        }
        Some(event)
    }
}

/// Reshapes MIDI velocity response (gamma < 1.0 = softer touch feels louder; > 1.0 = heavier).
pub struct VelocityCurveModifier {
    pub gamma: f32,
}

impl InputModifier for VelocityCurveModifier {
    fn process(&mut self, mut event: TimestampedInput) -> Option<TimestampedInput> {
        if let InputAction::NoteOn { velocity, .. } = &mut event.action {
            let norm = (velocity.raw() as f32 / 127.0).clamp(0.0, 1.0);
            let curved = (norm.powf(self.gamma.max(0.1)) * 127.0).round() as u8;
            *velocity = Velocity::new(curved.max(1));
        }
        Some(event)
    }
}

#[derive(Default)]
pub struct ModifierChain {
    modifiers: Vec<Box<dyn InputModifier>>,
}

impl ModifierChain {
    pub fn push(&mut self, modifier: Box<dyn InputModifier>) {
        self.modifiers.push(modifier);
    }

    pub fn apply(&mut self, mut event: TimestampedInput) -> Option<TimestampedInput> {
        for m in &mut self.modifiers {
            event = m.process(event)?;
        }
        Some(event)
    }
}