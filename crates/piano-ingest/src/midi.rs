use std::collections::{HashMap, VecDeque};
use std::fs;

use midly::{MetaMessage, MidiMessage, Smf, Timing, TrackEventKind};
use piano_core::score::{
    Hand, InstrumentProfile, NoteEvent, SongProject, TimeSignature, Track, TrackRole,
};
use piano_core::tempo::{TempoEvent, TempoMap};
use piano_core::types::{MidiPitch, NoteId, Tick, TrackId, Velocity};

use crate::{IngestError, IngestionSource, TrackIngestor};

#[derive(Debug, Default)]
pub struct MidiIngestor;

impl MidiIngestor {
    pub fn new() -> Self {
        Self
    }

    /// Parses raw Standard MIDI File bytes into a canonical `SongProject`.
    pub fn parse_bytes(&self, bytes: &[u8], fallback_title: &str) -> Result<SongProject, IngestError> {
        let smf = Smf::parse(bytes).map_err(|e| IngestError::InvalidMidi(e.to_string()))?;

        let ppq = match smf.header.timing {
            Timing::Metrical(ticks_per_beat) => ticks_per_beat.as_int(),
            Timing::Timecode(_, _) => {
                return Err(IngestError::InvalidMidi(
                    "SMPTE timecode MIDI files are not supported yet".into(),
                ));
            }
        };

        let mut tempo_events: Vec<TempoEvent> = Vec::new();
        let mut time_signatures: Vec<TimeSignature> = Vec::new();
        let mut tracks: Vec<Track> = Vec::new();
        let mut next_note_id: u32 = 1;
        let mut song_title: Option<String> = None;

        for (raw_idx, raw_track) in smf.tracks.iter().enumerate() {
            let mut abs_tick: Tick = 0;
            let mut track_name: Option<String> = None;
            let mut program_by_channel: HashMap<u8, u8> = HashMap::new();
            let mut primary_channel: Option<u8> = None;

            // FIFO queue per (channel, pitch) handles re-triggered overlapping notes cleanly
            let mut open_notes: HashMap<(u8, u8), VecDeque<(Tick, Velocity)>> = HashMap::new();
            let mut notes: Vec<NoteEvent> = Vec::new();

            for event in raw_track {
                abs_tick = abs_tick.saturating_add(event.delta.as_int() as u64);

                match event.kind {
                    TrackEventKind::Meta(meta) => match meta {
                        MetaMessage::Tempo(us_per_beat) => {
                            tempo_events.push(TempoEvent {
                                tick: abs_tick,
                                us_per_beat: us_per_beat.as_int(),
                            });
                        }
                        MetaMessage::TimeSignature(num, denom_pow, _, _) => {
                            let denominator = 1u8.checked_shl(denom_pow as u32).unwrap_or(4);
                            time_signatures.push(TimeSignature {
                                tick: abs_tick,
                                numerator: num,
                                denominator,
                            });
                        }
                        MetaMessage::TrackName(name_bytes) => {
                            let decoded = String::from_utf8_lossy(name_bytes).trim().to_string();
                            if !decoded.is_empty() {
                                if raw_idx == 0 && song_title.is_none() {
                                    song_title = Some(decoded.clone());
                                }
                                track_name = Some(decoded);
                            }
                        }
                        _ => {}
                    },
                    TrackEventKind::Midi { channel, message } => {
                        let ch = channel.as_int();
                        match message {
                            MidiMessage::ProgramChange { program } => {
                                program_by_channel.insert(ch, program.as_int());
                            }
                            MidiMessage::NoteOn { key, vel } if vel.as_int() > 0 => {
                                primary_channel.get_or_insert(ch);
                                open_notes
                                    .entry((ch, key.as_int()))
                                    .or_default()
                                    .push_back((abs_tick, Velocity::new(vel.as_int())));
                            }
                            MidiMessage::NoteOn { key, .. } | MidiMessage::NoteOff { key, .. } => {
                                Self::close_note(
                                    &mut open_notes,
                                    &mut notes,
                                    &mut next_note_id,
                                    ch,
                                    key.as_int(),
                                    abs_tick,
                                );
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }

            // Close any dangling notes that lacked a NoteOff before EndOfTrack
            let dangling_keys: Vec<(u8, u8)> = open_notes.keys().copied().collect();
            for (ch, pitch) in dangling_keys {
                while open_notes.get(&(ch, pitch)).is_some_and(|q| !q.is_empty()) {
                    Self::close_note(
                        &mut open_notes,
                        &mut notes,
                        &mut next_note_id,
                        ch,
                        pitch,
                        abs_tick,
                    );
                }
            }

            if notes.is_empty() {
                continue; // Drop metadata-only tracks (e.g., Format 1 Track 0)
            }

            // Enforce canonical sort invariant: (start_tick, pitch)
            notes.sort_by_key(|n| (n.start_tick, n.pitch));

            let ch = primary_channel.unwrap_or(0);
            let instrument = Self::resolve_instrument(ch, program_by_channel.get(&ch).copied());
            let role = if matches!(instrument, InstrumentProfile::PercussionKit) {
                TrackRole::AutoPlay
            } else {
                TrackRole::UserPractice
            };

            let track_id = TrackId(tracks.len() as u32);
            tracks.push(Track {
                id: track_id,
                name: track_name.unwrap_or_else(|| format!("Track {}", track_id.0 + 1)),
                instrument,
                role,
                octave_offset: 0,
                notes,
            });
        }

        time_signatures.sort_by_key(|ts| ts.tick);
        if time_signatures.is_empty() {
            time_signatures.push(TimeSignature {
                tick: 0,
                numerator: 4,
                denominator: 4,
            });
        }

        Ok(SongProject {
            title: song_title.unwrap_or_else(|| fallback_title.to_string()),
            ppq,
            tempo_map: TempoMap::new(ppq, tempo_events),
            time_signatures,
            tracks,
        })
    }

    fn close_note(
        open_notes: &mut HashMap<(u8, u8), VecDeque<(Tick, Velocity)>>,
        notes: &mut Vec<NoteEvent>,
        next_note_id: &mut u32,
        channel: u8,
        raw_pitch: u8,
        end_tick: Tick,
    ) {
        let Some(queue) = open_notes.get_mut(&(channel, raw_pitch)) else {
            return;
        };
        let Some((start_tick, velocity)) = queue.pop_front() else {
            return;
        };
        let Some(pitch) = MidiPitch::new(raw_pitch) else {
            return;
        };

        let duration_ticks = end_tick.saturating_sub(start_tick).max(1);
        let id = NoteId(*next_note_id);
        *next_note_id += 1;

        notes.push(NoteEvent {
            id,
            pitch,
            start_tick,
            duration_ticks,
            velocity,
            // Kept unassigned here; hand separation runs as a shared post-processing pass
            // across both MIDI and future AI-transcribed tracks.
            hand: Hand::Unassigned,
            finger: None,
        });
    }

    fn resolve_instrument(channel: u8, program: Option<u8>) -> InstrumentProfile {
        if channel == 9 {
            return InstrumentProfile::PercussionKit; // General MIDI Channel 10
        }
        match program.unwrap_or(0) {
            0..=3 => InstrumentProfile::AcousticPiano,
            4..=5 => InstrumentProfile::ElectricPiano,
            other => InstrumentProfile::MidiProgram(other),
        }
    }
}

impl TrackIngestor for MidiIngestor {
    fn supports(&self, source: &IngestionSource) -> bool {
        matches!(source, IngestionSource::MidiFile(_))
    }

    fn ingest(&self, source: &IngestionSource) -> Result<SongProject, IngestError> {
        let IngestionSource::MidiFile(path) = source else {
            return Err(IngestError::UnsupportedSource);
        };
        let bytes = fs::read(path)?;
        let fallback_title = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Untitled");
        self.parse_bytes(&bytes, fallback_title)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_synthetic_midi_with_vel0_note_off() {
        // Minimal Format 0 SMF: PPQ=480, 120 BPM, single C4 quarter note ended via NoteOn vel=0
        let midi_bytes: &[u8] = &[
            b'M', b'T', b'h', b'd', 0, 0, 0, 6, 0, 0, 0, 1, 0x01, 0xE0, // Header
            b'M', b'T', b'r', b'k', 0, 0, 0, 20, // Track length = 20 bytes
            0x00, 0xFF, 0x51, 0x03, 0x07, 0xA1, 0x20, // Tempo 500_000 us (120 BPM)
            0x00, 0x90, 0x3C, 0x64, // Delta 0: NoteOn C4 vel 100
            0x83, 0x60, 0x90, 0x3C, 0x00, // Delta 480: NoteOn C4 vel 0 (NoteOff)
            0x00, 0xFF, 0x2F, 0x00, // End of track
        ];

        let project = MidiIngestor::new()
            .parse_bytes(midi_bytes, "Synthetic")
            .expect("valid synthetic MIDI");

        assert_eq!(project.ppq, 480);
        assert_eq!(project.tracks.len(), 1);
        assert_eq!(project.tracks[0].notes.len(), 1);

        let note = &project.tracks[0].notes[0];
        assert_eq!(note.pitch.raw(), 60);
        assert_eq!(note.start_tick, 0);
        assert_eq!(note.duration_ticks, 480);
        assert_eq!(note.velocity.raw(), 100);
    }
}