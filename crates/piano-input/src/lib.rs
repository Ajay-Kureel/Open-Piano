pub mod midi_hw;
pub mod modifier;
pub mod qwerty;
pub mod types;

#[cfg(test)]
mod tests {
    use piano_core::types::MidiPitch;

    use crate::midi_hw::parse_midi_message;
    use crate::modifier::{InputModifier, VelocityCurveModifier};
    use crate::qwerty::{PhysicalKey, QwertyAdapter, TwoRowPianoMap};
    use crate::types::{ControlChange, DeviceId, InputAction, TimestampedInput};

    #[test]
    fn qwerty_suppresses_os_repeat_and_prevents_stuck_notes_on_octave_shift() {
        let mut qwerty = QwertyAdapter::new(DeviceId(1), Box::new(TwoRowPianoMap));

        // Press Z -> C3 (MIDI 48)
        let down1 = qwerty.on_key_down(PhysicalKey::Z, 100).unwrap();
        assert!(matches!(
            down1.action,
            InputAction::NoteOn { pitch, .. } if pitch == MidiPitch::new(48).unwrap()
        ));

        // OS key-repeat while Z is held -> must be dropped
        assert!(qwerty.on_key_down(PhysicalKey::Z, 400).is_none());

        // Shift octave UP while Z is still physically held
        let shift = qwerty.on_key_down(PhysicalKey::Equal, 500).unwrap();
        assert_eq!(shift.action, InputAction::Control(ControlChange::OctaveShift(1)));
        assert_eq!(qwerty.base_midi_c(), 60);

        // Release Z -> must emit NoteOff for ORIGINAL C3 (48), NOT C4 (60)!
        let up = qwerty.on_key_up(PhysicalKey::Z, 800).unwrap();
        assert_eq!(
            up.action,
            InputAction::NoteOff {
                pitch: MidiPitch::new(48).unwrap(),
                channel: 0
            }
        );
    }

    #[test]
    fn midi_parser_handles_vel0_note_off_and_sustain() {
        let off = parse_midi_message(&[0x90, 60, 0]).unwrap();
        assert_eq!(
            off,
            InputAction::NoteOff {
                pitch: MidiPitch::new(60).unwrap(),
                channel: 0
            }
        );

        let sustain = parse_midi_message(&[0xB0, 64, 127]).unwrap();
        assert_eq!(sustain, InputAction::Control(ControlChange::SustainPedal(true)));
    }

    #[test]
    fn velocity_curve_modifier_boosts_soft_strikes_with_low_gamma() {
        let mut curve = VelocityCurveModifier { gamma: 0.5 };
        let input = TimestampedInput {
            device_id: DeviceId(1),
            timestamp_us: 0,
            action: InputAction::NoteOn {
                pitch: MidiPitch::new(60).unwrap(),
                velocity: piano_core::types::Velocity::new(32),
                channel: 0,
            },
        };
        let out = curve.process(input).unwrap();
        match out.action {
            InputAction::NoteOn { velocity, .. } => assert!(velocity.raw() > 55),
            _ => panic!("expected NoteOn"),
        }
    }
}