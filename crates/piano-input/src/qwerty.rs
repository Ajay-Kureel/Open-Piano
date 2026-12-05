use std::collections::HashMap;

use piano_core::types::{MidiPitch, Velocity};

use crate::types::{ControlChange, DeviceId, InputAction, TimestampedInput};

/// UI-framework-agnostic physical key positions (independent of OS keyboard layout/Shift).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PhysicalKey {
    // Lower piano octave (Z..M + S,D,G,H,J)
    Z, S, X, D, C, V, G, B, H, N, J, M, Comma,
    // Upper piano octave (Q..P + 2,3,5,6,7,9,0)
    Q, Digit2, W, Digit3, E, R, Digit5, T, Digit6, Y, Digit7, U, I, Digit9, O, Digit0, P,
    // Controls
    Space,
    Minus,
    Equal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyBinding {
    SemitoneOffset(u8),
    Control(ControlChange),
}

/// Strategy trait for swappable keyboard layouts (TwoRowPiano, VirtualPiano, future DrumGrid).
pub trait KeyMapStrategy: Send + Sync {
    fn map_key(&self, key: PhysicalKey) -> Option<KeyBinding>;
}

/// Standard DAW two-row piano layout:
/// Bottom row (Z-M) = C..B, Top row (Q-P) = C+12..E+28, Space = Sustain, -/= = Octave shift.
#[derive(Debug, Default)]
pub struct TwoRowPianoMap;

impl KeyMapStrategy for TwoRowPianoMap {
    fn map_key(&self, key: PhysicalKey) -> Option<KeyBinding> {
        use KeyBinding::{Control, SemitoneOffset};
        use PhysicalKey::*;

        match key {
            Z => Some(SemitoneOffset(0)),      // C
            S => Some(SemitoneOffset(1)),      // C#
            X => Some(SemitoneOffset(2)),      // D
            D => Some(SemitoneOffset(3)),      // D#
            C => Some(SemitoneOffset(4)),      // E
            V => Some(SemitoneOffset(5)),      // F
            G => Some(SemitoneOffset(6)),      // F#
            B => Some(SemitoneOffset(7)),      // G
            H => Some(SemitoneOffset(8)),      // G#
            N => Some(SemitoneOffset(9)),      // A
            J => Some(SemitoneOffset(10)),     // A#
            M => Some(SemitoneOffset(11)),     // B
            Comma => Some(SemitoneOffset(12)), // C (+1 oct)

            Q => Some(SemitoneOffset(12)),     // C (+1 oct)
            Digit2 => Some(SemitoneOffset(13)),
            W => Some(SemitoneOffset(14)),
            Digit3 => Some(SemitoneOffset(15)),
            E => Some(SemitoneOffset(16)),
            R => Some(SemitoneOffset(17)),
            Digit5 => Some(SemitoneOffset(18)),
            T => Some(SemitoneOffset(19)),
            Digit6 => Some(SemitoneOffset(20)),
            Y => Some(SemitoneOffset(21)),
            Digit7 => Some(SemitoneOffset(22)),
            U => Some(SemitoneOffset(23)),
            I => Some(SemitoneOffset(24)),     // C (+2 oct)
            Digit9 => Some(SemitoneOffset(25)),
            O => Some(SemitoneOffset(26)),
            Digit0 => Some(SemitoneOffset(27)),
            P => Some(SemitoneOffset(28)),

            Space => Some(Control(ControlChange::SustainPedal(true))),
            Minus => Some(Control(ControlChange::OctaveShift(-1))),
            Equal => Some(Control(ControlChange::OctaveShift(1))),
        }
    }
}

pub struct QwertyAdapter {
    device_id: DeviceId,
    keymap: Box<dyn KeyMapStrategy>,
    base_midi_c: u8, // Default 48 (C3) -> Z = C3, Q = C4 (Middle C)
    default_velocity: Velocity,
    /// Tracks exact emitted pitch per held physical key:
    /// 1) Drops OS key-repeat events while held.
    /// 2) Releases the exact original pitch even if octave shifted mid-hold.
    active_keys: HashMap<PhysicalKey, MidiPitch>,
    sustain_held: bool,
}

impl QwertyAdapter {
    pub fn new(device_id: DeviceId, keymap: Box<dyn KeyMapStrategy>) -> Self {
        Self {
            device_id,
            keymap,
            base_midi_c: 48, // C3
            default_velocity: Velocity::new(96),
            active_keys: HashMap::new(),
            sustain_held: false,
        }
    }

    pub fn base_midi_c(&self) -> u8 {
        self.base_midi_c
    }

    pub fn on_key_down(&mut self, key: PhysicalKey, timestamp_us: u64) -> Option<TimestampedInput> {
        let binding = self.keymap.map_key(key)?;
        match binding {
            KeyBinding::SemitoneOffset(offset) => {
                // Suppress OS key-repeat
                if self.active_keys.contains_key(&key) {
                    return None;
                }
                let pitch = MidiPitch::new(self.base_midi_c.saturating_add(offset))?;
                self.active_keys.insert(key, pitch);
                Some(TimestampedInput {
                    device_id: self.device_id,
                    timestamp_us,
                    action: InputAction::NoteOn {
                        pitch,
                        velocity: self.default_velocity,
                        channel: 0,
                    },
                })
            }
            KeyBinding::Control(ControlChange::SustainPedal(_)) => {
                if self.sustain_held {
                    return None;
                }
                self.sustain_held = true;
                Some(TimestampedInput {
                    device_id: self.device_id,
                    timestamp_us,
                    action: InputAction::Control(ControlChange::SustainPedal(true)),
                })
            }
            KeyBinding::Control(ControlChange::OctaveShift(delta)) => {
                let next = (self.base_midi_c as i16 + delta as i16 * 12).clamp(12, 84) as u8;
                self.base_midi_c = next;
                Some(TimestampedInput {
                    device_id: self.device_id,
                    timestamp_us,
                    action: InputAction::Control(ControlChange::OctaveShift(delta)),
                })
            }
            KeyBinding::Control(ctrl) => Some(TimestampedInput {
                device_id: self.device_id,
                timestamp_us,
                action: InputAction::Control(ctrl),
            }),
        }
    }

    pub fn on_key_up(&mut self, key: PhysicalKey, timestamp_us: u64) -> Option<TimestampedInput> {
        if let Some(original_pitch) = self.active_keys.remove(&key) {
            return Some(TimestampedInput {
                device_id: self.device_id,
                timestamp_us,
                action: InputAction::NoteOff {
                    pitch: original_pitch,
                    channel: 0,
                },
            });
        }

        if matches!(
            self.keymap.map_key(key),
            Some(KeyBinding::Control(ControlChange::SustainPedal(_)))
        ) && self.sustain_held
        {
            self.sustain_held = false;
            return Some(TimestampedInput {
                device_id: self.device_id,
                timestamp_us,
                action: InputAction::Control(ControlChange::SustainPedal(false)),
            });
        }

        None
    }
}