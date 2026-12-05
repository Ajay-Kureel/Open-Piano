use piano_core::types::{MidiPitch, Velocity};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DeviceId(pub u16);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlChange {
    SustainPedal(bool),
    OctaveShift(i8),
    VelocityPreset(Velocity),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputAction {
    NoteOn {
        pitch: MidiPitch,
        velocity: Velocity,
        channel: u8,
    },
    NoteOff {
        pitch: MidiPitch,
        channel: u8,
    },
    PitchBend(i16),
    Control(ControlChange),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimestampedInput {
    pub device_id: DeviceId,
    pub timestamp_us: u64,
    pub action: InputAction,
}