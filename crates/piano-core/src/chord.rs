use crate::score::{SongProject, TrackRole};
use crate::types::{MidiPitch, NoteId, Tick};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChordGate {
    pub anchor_tick: Tick,
    pub required_pitches: Vec<MidiPitch>, // Deduplicated, transposed pitches
    pub note_ids: Vec<NoteId>,
}

/// Builds ordered Wait-Mode gates across all tracks currently marked `UserPractice`.
pub fn build_chord_gates(
    project: &SongProject,
    global_octave_shift: i8,
    chord_epsilon_ms: u64,
) -> Vec<ChordGate> {
    let mut practice_notes: Vec<(Tick, MidiPitch, NoteId)> = Vec::new();

    for track in &project.tracks {
        if track.role != TrackRole::UserPractice {
            continue;
        }
        let semitone_shift = (track.octave_offset + global_octave_shift).saturating_mul(12);
        for note in &track.notes {
            if let Some(pitch) = note.pitch.transpose(semitone_shift) {
                practice_notes.push((note.start_tick, pitch, note.id));
            }
        }
    }

    practice_notes.sort_by_key(|&(tick, pitch, _)| (tick, pitch));

    let mut gates: Vec<ChordGate> = Vec::new();
    for (tick, pitch, note_id) in practice_notes {
        let should_merge = if let Some(last) = gates.last() {
            let max_delta = project
                .tempo_map
                .duration_ms_to_ticks_at(last.anchor_tick, chord_epsilon_ms);
            tick.saturating_sub(last.anchor_tick) <= max_delta
        } else {
            false
        };

        if should_merge {
            let last = gates.last_mut().unwrap();
            if !last.required_pitches.contains(&pitch) {
                last.required_pitches.push(pitch);
            }
            last.note_ids.push(note_id);
        } else {
            gates.push(ChordGate {
                anchor_tick: tick,
                required_pitches: vec![pitch],
                note_ids: vec![note_id],
            });
        }
    }

    gates
}