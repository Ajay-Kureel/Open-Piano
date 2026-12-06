use std::fs;
use std::path::Path;

use midly::num::{u4, u7, u15, u24, u28};
use midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};
use piano_core::score::SongProject;
use piano_core::types::Tick;

use crate::IngestError;

/// Serializes a canonical `SongProject` into Standard MIDI File (SMF Type 1) bytes.
pub fn export_project_to_midi_bytes(
    project: &SongProject,
    global_octave_shift: i8,
) -> Result<Vec<u8>, IngestError> {
    let ppq = project.ppq.clamp(1, 0x7FFF);
    let header = Header::new(Format::Parallel, Timing::Metrical(u15::new(ppq)));
    let mut smf = Smf::new(header);

    // -----------------------------------------------------------------------
    // Track 0: Conductor track (title, time signatures, tempo map)
    // -----------------------------------------------------------------------
    let mut conductor_abs: Vec<(Tick, u8, TrackEventKind<'_>)> = Vec::new();
    conductor_abs.push((
        0,
        0,
        TrackEventKind::Meta(MetaMessage::TrackName(project.title.as_bytes())),
    ));

    if project.time_signatures.is_empty() {
        conductor_abs.push((
            0,
            1,
            TrackEventKind::Meta(MetaMessage::TimeSignature(4, 2, 24, 8)),
        ));
    } else {
        for ts in &project.time_signatures {
            let denom_pow = ts.denominator.max(1).trailing_zeros() as u8;
            conductor_abs.push((
                ts.tick,
                1,
                TrackEventKind::Meta(MetaMessage::TimeSignature(
                    ts.numerator.max(1),
                    denom_pow,
                    24,
                    8,
                )),
            ));
        }
    }

    for tempo in project.tempo_map.events() {
        conductor_abs.push((
            tempo.tick,
            2,
            TrackEventKind::Meta(MetaMessage::Tempo(u24::new(
                tempo.us_per_beat.min(0x00FF_FFFF),
            ))),
        ));
    }

    conductor_abs.sort_by_key(|(tick, order, _)| (*tick, *order));
    smf.tracks.push(to_delta_track(
        conductor_abs.into_iter().map(|(t, _, kind)| (t, kind)),
    ));

    // -----------------------------------------------------------------------
    // Track 1..N: Individual hand / instrument tracks
    // -----------------------------------------------------------------------
    for (idx, track) in project.tracks.iter().enumerate() {
        // Assign channels 0..=15 while skipping GM percussion channel 9 (10 in 1-based MIDI)
        let ch_slot = (idx % 15) as u8;
        let channel = u4::new(if ch_slot >= 9 { ch_slot + 1 } else { ch_slot });

        let mut events_abs: Vec<(Tick, u8, u8, TrackEventKind<'_>)> =
            Vec::with_capacity(track.notes.len() * 2 + 2);

        events_abs.push((
            0,
            0,
            0,
            TrackEventKind::Meta(MetaMessage::TrackName(track.name.as_bytes())),
        ));
        events_abs.push((
            0,
            1,
            0,
            TrackEventKind::Midi {
                channel,
                message: MidiMessage::ProgramChange {
                    program: u7::new(0), // Acoustic Grand Piano
                },
            },
        ));

        let semitone_shift = (track.octave_offset + global_octave_shift).saturating_mul(12);

        for note in &track.notes {
            let Some(transposed) = note.pitch.transpose(semitone_shift) else {
                continue;
            };
            let pitch = transposed.raw().min(127);
            let vel = note.velocity.raw().clamp(1, 127);
            let end_tick = note.end_tick().max(note.start_tick.saturating_add(1));

            // Order 2 = NoteOff, Order 3 = NoteOn so re-strikes at the same tick release cleanly first
            events_abs.push((
                note.start_tick,
                3,
                pitch,
                TrackEventKind::Midi {
                    channel,
                    message: MidiMessage::NoteOn {
                        key: u7::new(pitch),
                        vel: u7::new(vel),
                    },
                },
            ));
            events_abs.push((
                end_tick,
                2,
                pitch,
                TrackEventKind::Midi {
                    channel,
                    message: MidiMessage::NoteOff {
                        key: u7::new(pitch),
                        vel: u7::new(0),
                    },
                },
            ));
        }

        events_abs.sort_by_key(|(tick, order, pitch, _)| (*tick, *order, *pitch));
        smf.tracks.push(to_delta_track(
            events_abs.into_iter().map(|(t, _, _, kind)| (t, kind)),
        ));
    }

    let mut out = Vec::new();
    smf.write_std(&mut out)?;
    Ok(out)
}

/// Exports a `SongProject` directly to a `.mid` file on disk.
pub fn export_project_to_midi_file(
    project: &SongProject,
    path: &Path,
    global_octave_shift: i8,
) -> Result<(), IngestError> {
    let bytes = export_project_to_midi_bytes(project, global_octave_shift)?;
    fs::write(path, bytes)?;
    Ok(())
}

/// Sanitizes a song title into a safe cross-platform `.mid` filename stem.
pub fn sanitize_midi_filename(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            other => other,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "open-piano-export.mid".to_string()
    } else {
        format!("{trimmed}.mid")
    }
}

fn to_delta_track<'a, I>(abs_events: I) -> Vec<TrackEvent<'a>>
where
    I: IntoIterator<Item = (Tick, TrackEventKind<'a>)>,
{
    let mut track = Vec::new();
    let mut prev_tick: Tick = 0;

    for (tick, kind) in abs_events {
        let delta = tick.saturating_sub(prev_tick).min(0x0FFF_FFFF) as u32;
        prev_tick = tick;
        track.push(TrackEvent {
            delta: u28::new(delta),
            kind,
        });
    }

    track.push(TrackEvent {
        delta: u28::new(0),
        kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
    });
    track
}

#[cfg(test)]
mod tests {
    use piano_core::score::{Hand, InstrumentProfile, NoteEvent, TimeSignature, Track, TrackRole};
    use piano_core::tempo::{TempoEvent, TempoMap};
    use piano_core::types::{MidiPitch, NoteId, TrackId, Velocity};

    use super::*;

    #[test]
    fn exports_valid_smf_type1_with_transposition_and_both_hands() {
        let project = SongProject {
            title: "Export: Test/Song".into(),
            ppq: 480,
            tempo_map: TempoMap::new(
                480,
                vec![TempoEvent {
                    tick: 0,
                    us_per_beat: 500_000,
                }],
            ),
            time_signatures: vec![TimeSignature {
                tick: 0,
                numerator: 4,
                denominator: 4,
            }],
            tracks: vec![
                Track {
                    id: TrackId(0),
                    name: "Right Hand".into(),
                    instrument: InstrumentProfile::AcousticPiano,
                    role: TrackRole::UserPractice,
                    octave_offset: 0,
                    notes: vec![NoteEvent {
                        id: NoteId(1),
                        pitch: MidiPitch::new(60).unwrap(),
                        start_tick: 480,
                        duration_ticks: 480,
                        velocity: Velocity::new(100),
                        hand: Hand::Right,
                        finger: None,
                    }],
                },
                Track {
                    id: TrackId(1),
                    name: "Left Hand".into(),
                    instrument: InstrumentProfile::AcousticPiano,
                    role: TrackRole::AutoPlay,
                    octave_offset: 0,
                    notes: vec![NoteEvent {
                        id: NoteId(2),
                        pitch: MidiPitch::new(48).unwrap(),
                        start_tick: 480,
                        duration_ticks: 960,
                        velocity: Velocity::new(90),
                        hand: Hand::Left,
                        finger: None,
                    }],
                },
            ],
        };

        let bytes = export_project_to_midi_bytes(&project, 1).expect("export midi bytes");
        let parsed = Smf::parse(&bytes).expect("exported MIDI must parse cleanly");

        assert_eq!(parsed.header.format, Format::Parallel);
        assert_eq!(parsed.tracks.len(), 3); // Conductor + RH + LH

        // Verify global_octave_shift (+1) transposed C4 (60) -> C5 (72)
        let rh_has_c5 = parsed.tracks[1].iter().any(|ev| {
            matches!(
                ev.kind,
                TrackEventKind::Midi {
                    message: MidiMessage::NoteOn { key, .. },
                    ..
                } if key.as_int() == 72
            )
        });
        assert!(rh_has_c5, "expected transposed C5 on Right Hand track");
        assert_eq!(sanitize_midi_filename(&project.title), "Export_ Test_Song.mid");
    }
}