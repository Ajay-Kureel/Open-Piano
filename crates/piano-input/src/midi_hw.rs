use midir::{Ignore, MidiInput, MidiInputConnection};
use piano_core::types::{MidiPitch, Velocity};
use thiserror::Error;

use crate::types::{ControlChange, DeviceId, InputAction, TimestampedInput};

#[derive(Debug, Error)]
pub enum MidiHwError {
    #[error("failed to initialize MIDI subsystem: {0}")]
    Init(String),
    #[error("MIDI port index {0} is out of range")]
    InvalidPort(usize),
    #[error("failed to connect to MIDI port: {0}")]
    Connect(String),
}

#[derive(Debug, Clone)]
pub struct MidiPortInfo {
    pub index: usize,
    pub name: String,
}

/// Enumerates all currently connected hardware/virtual MIDI input ports.
pub fn list_midi_input_ports() -> Result<Vec<MidiPortInfo>, MidiHwError> {
    let midi_in = MidiInput::new("open-piano-scan").map_err(|e| MidiHwError::Init(e.to_string()))?;
    let mut list = Vec::new();
    for (index, port) in midi_in.ports().iter().enumerate() {
        let name = midi_in
            .port_name(port)
            .unwrap_or_else(|_| format!("MIDI Port {index}"));
        list.push(MidiPortInfo { index, name });
    }
    Ok(list)
}

pub struct MidiHardwareAdapter {
    _connection: MidiInputConnection<()>,
    pub port_name: String,
}

impl MidiHardwareAdapter {
    /// Connects to a MIDI port by index and forwards normalized `TimestampedInput` events to `on_event`.
    pub fn connect<F>(
        device_id: DeviceId,
        port_index: usize,
        mut on_event: F,
    ) -> Result<Self, MidiHwError>
    where
        F: FnMut(TimestampedInput) + Send + 'static,
    {
        let mut midi_in =
            MidiInput::new("open-piano-input").map_err(|e| MidiHwError::Init(e.to_string()))?;
        midi_in.ignore(Ignore::SysexAndTime);

        let ports = midi_in.ports();
        let port = ports
            .get(port_index)
            .ok_or(MidiHwError::InvalidPort(port_index))?;
        let port_name = midi_in
            .port_name(port)
            .unwrap_or_else(|_| format!("MIDI Port {port_index}"));

        let connection = midi_in
            .connect(
                port,
                "open-piano-midi",
                move |timestamp_us, bytes, _| {
                    if let Some(action) = parse_midi_message(bytes) {
                        on_event(TimestampedInput {
                            device_id,
                            timestamp_us,
                            action,
                        });
                    }
                },
                (),
            )
            .map_err(|e| MidiHwError::Connect(e.to_string()))?;

        Ok(Self {
            _connection: connection,
            port_name,
        })
    }
}

pub fn parse_midi_message(bytes: &[u8]) -> Option<InputAction> {
    if bytes.len() < 3 {
        return None;
    }
    let status = bytes[0] & 0xF0;
    let channel = bytes[0] & 0x0F;

    match status {
        0x90 => {
            let pitch = MidiPitch::new(bytes[1])?;
            let vel = bytes[2];
            if vel == 0 {
                Some(InputAction::NoteOff { pitch, channel })
            } else {
                Some(InputAction::NoteOn {
                    pitch,
                    velocity: Velocity::new(vel),
                    channel,
                })
            }
        }
        0x80 => {
            let pitch = MidiPitch::new(bytes[1])?;
            Some(InputAction::NoteOff { pitch, channel })
        }
        0xB0 if bytes[1] == 64 => Some(InputAction::Control(ControlChange::SustainPedal(
            bytes[2] >= 64,
        ))),
        0xE0 => {
            let raw = ((bytes[2] as i16) << 7) | (bytes[1] as i16);
            Some(InputAction::PitchBend(raw - 8192))
        }
        _ => None,
    }
}