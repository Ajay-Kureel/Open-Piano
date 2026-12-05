use piano_core::score::{
    Hand, InstrumentProfile, NoteEvent, SongProject, TimeSignature, Track, TrackRole,
};
use piano_core::tempo::{DEFAULT_US_PER_BEAT, TempoEvent, TempoMap};
use piano_core::types::{MidiPitch, NoteId, Tick, TrackId, Velocity};

use crate::{IngestError, IngestionSource, TrackIngestor};

const DEFAULT_PPQ: u16 = 480;

#[derive(Debug, Default)]
pub struct TextNotesIngestor;

impl TextNotesIngestor {
    pub fn new() -> Self {
        Self
    }

    pub fn parse_str(&self, input: &str) -> Result<SongProject, IngestError> {
        let mut title = "Custom Piano Notes".to_string();
        let mut us_per_beat = DEFAULT_US_PER_BEAT;
        let mut rh_notes: Vec<NoteEvent> = Vec::new();
        let mut lh_notes: Vec<NoteEvent> = Vec::new();
        let mut rh_cursor: Tick = 0;
        let mut lh_cursor: Tick = 0;
        let mut next_note_id: u32 = 1;

        for raw_segment in input.split(['\n', ';']) {
            let segment = raw_segment.trim();
            if segment.is_empty() || segment.starts_with("//") || segment.starts_with('#') {
                continue;
            }

            if let Some((prefix, body)) = split_directive(segment) {
                match prefix.to_ascii_uppercase().as_str() {
                    "TITLE" => {
                        let cleaned = body.trim();
                        if !cleaned.is_empty() {
                            title = cleaned.to_string();
                        }
                        continue;
                    }
                    "BPM" => {
                        let bpm: f64 = body.trim().parse().map_err(|_| {
                            IngestError::InvalidNotes(format!("invalid BPM value: '{body}'"))
                        })?;
                        if !(20.0..=300.0).contains(&bpm) {
                            return Err(IngestError::InvalidNotes(format!(
                                "BPM must be between 20 and 300, got {bpm}"
                            )));
                        }
                        us_per_beat = (60_000_000.0 / bpm).round() as u32;
                        continue;
                    }
                    "RH" | "RIGHT" => {
                        parse_sequence(
                            body,
                            Hand::Right,
                            &mut rh_cursor,
                            &mut rh_notes,
                            &mut next_note_id,
                        )?;
                        continue;
                    }
                    "LH" | "LEFT" => {
                        parse_sequence(
                            body,
                            Hand::Left,
                            &mut lh_cursor,
                            &mut lh_notes,
                            &mut next_note_id,
                        )?;
                        continue;
                    }
                    _ => {} // Fall through: could be a note with duration like `C4:2`
                }
            }

            parse_sequence(
                segment,
                Hand::Right,
                &mut rh_cursor,
                &mut rh_notes,
                &mut next_note_id,
            )?;
        }

        if rh_notes.is_empty() && lh_notes.is_empty() {
            return Err(IngestError::InvalidNotes(
                "no playable notes found (example: RH: C4 D4 E4 [C4 E4 G4]:2)".into(),
            ));
        }

        let mut tracks = Vec::new();
        let has_both = !rh_notes.is_empty() && !lh_notes.is_empty();

        if !rh_notes.is_empty() {
            rh_notes.sort_by_key(|n| (n.start_tick, n.pitch));
            tracks.push(Track {
                id: TrackId(tracks.len() as u32),
                name: "Right Hand".into(),
                instrument: InstrumentProfile::AcousticPiano,
                role: TrackRole::UserPractice,
                octave_offset: 0,
                notes: rh_notes,
            });
        }

        if !lh_notes.is_empty() {
            lh_notes.sort_by_key(|n| (n.start_tick, n.pitch));
            tracks.push(Track {
                id: TrackId(tracks.len() as u32),
                name: "Left Hand".into(),
                instrument: InstrumentProfile::AcousticPiano,
                role: if has_both {
                    TrackRole::AutoPlay
                } else {
                    TrackRole::UserPractice
                },
                octave_offset: 0,
                notes: lh_notes,
            });
        }

        Ok(SongProject {
            title,
            ppq: DEFAULT_PPQ,
            tempo_map: TempoMap::new(
                DEFAULT_PPQ,
                vec![TempoEvent {
                    tick: 0,
                    us_per_beat,
                }],
            ),
            time_signatures: vec![TimeSignature {
                tick: 0,
                numerator: 4,
                denominator: 4,
            }],
            tracks,
        })
    }
}

impl TrackIngestor for TextNotesIngestor {
    fn supports(&self, source: &IngestionSource) -> bool {
        matches!(source, IngestionSource::TextNotes(_))
    }

    fn ingest(&self, source: &IngestionSource) -> Result<SongProject, IngestError> {
        let IngestionSource::TextNotes(text) = source else {
            return Err(IngestError::UnsupportedSource);
        };
        self.parse_str(text)
    }
}

fn split_directive(segment: &str) -> Option<(&str, &str)> {
    let (lhs, rhs) = segment.split_once(':')?;
    let key = lhs.trim();
    if matches!(
        key.to_ascii_uppercase().as_str(),
        "TITLE" | "BPM" | "RH" | "RIGHT" | "LH" | "LEFT"
    ) {
        Some((key, rhs.trim()))
    } else {
        None
    }
}

fn parse_sequence(
    body: &str,
    hand: Hand,
    cursor: &mut Tick,
    out_notes: &mut Vec<NoteEvent>,
    next_note_id: &mut u32,
) -> Result<(), IngestError> {
    for token in tokenize(body)? {
        let (symbol, beats) = split_duration(&token)?;
        let step_ticks = ((beats * DEFAULT_PPQ as f64).round() as u64).max(1);
        // Leave a tiny 8% visual/audio separation between repeated notes
        let hold_ticks = ((step_ticks as f64 * 0.92).round() as u64).max(1);

        if symbol.eq_ignore_ascii_case("R") || symbol.eq_ignore_ascii_case("REST") {
            *cursor = cursor.saturating_add(step_ticks);
            continue;
        }

        if symbol.starts_with('[') && symbol.ends_with(']') {
            let inner = &symbol[1..symbol.len() - 1];
            let mut pitches = Vec::new();
            for part in inner.split(|c: char| c.is_whitespace() || c == ',') {
                let p = part.trim();
                if !p.is_empty() {
                    pitches.push(parse_pitch(p)?);
                }
            }
            if pitches.is_empty() {
                return Err(IngestError::InvalidNotes("empty chord brackets []".into()));
            }
            for pitch in pitches {
                let id = NoteId(*next_note_id);
                *next_note_id += 1;
                out_notes.push(NoteEvent {
                    id,
                    pitch,
                    start_tick: *cursor,
                    duration_ticks: hold_ticks,
                    velocity: Velocity::new(98),
                    hand,
                    finger: None,
                });
            }
        } else {
            let pitch = parse_pitch(symbol)?;
            let id = NoteId(*next_note_id);
            *next_note_id += 1;
            out_notes.push(NoteEvent {
                id,
                pitch,
                start_tick: *cursor,
                duration_ticks: hold_ticks,
                velocity: Velocity::new(98),
                hand,
                finger: None,
            });
        }

        *cursor = cursor.saturating_add(step_ticks);
    }

    Ok(())
}

/// Splits a sequence into tokens while keeping `[C4 E4 G4]:2` grouped together.
fn tokenize(body: &str) -> Result<Vec<String>, IngestError> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = body.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        while i < chars.len() && (chars[i].is_whitespace() || chars[i] == ',' || chars[i] == '|') {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }

        let start = i;
        if chars[i] == '[' {
            i += 1;
            while i < chars.len() && chars[i] != ']' {
                i += 1;
            }
            if i >= chars.len() {
                return Err(IngestError::InvalidNotes(
                    "unclosed chord bracket '['".into(),
                ));
            }
            i += 1; // consume ']'
            if i < chars.len() && chars[i] == ':' {
                while i < chars.len()
                    && !chars[i].is_whitespace()
                    && chars[i] != ','
                    && chars[i] != '|'
                {
                    i += 1;
                }
            }
        } else {
            while i < chars.len()
                && !chars[i].is_whitespace()
                && chars[i] != ','
                && chars[i] != '|'
            {
                i += 1;
            }
        }

        let tok: String = chars[start..i].iter().collect();
        if !tok.is_empty() {
            tokens.push(tok);
        }
    }

    Ok(tokens)
}

fn split_duration(token: &str) -> Result<(&str, f64), IngestError> {
    if let Some((sym, dur_str)) = token.rsplit_once(':') {
        let beats: f64 = dur_str.parse().map_err(|_| {
            IngestError::InvalidNotes(format!("invalid duration in token '{token}'"))
        })?;
        if !beats.is_finite() || beats <= 0.0 || beats > 32.0 {
            return Err(IngestError::InvalidNotes(format!(
                "duration out of range in token '{token}'"
            )));
        }
        Ok((sym, beats))
    } else {
        Ok((token, 1.0))
    }
}

fn parse_pitch(raw: &str) -> Result<MidiPitch, IngestError> {
    let bytes = raw.as_bytes();
    if bytes.len() < 2 {
        return Err(IngestError::InvalidNotes(format!("invalid note '{raw}'")));
    }

    let base_semitone: i16 = match (bytes[0] as char).to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return Err(IngestError::InvalidNotes(format!("invalid note '{raw}'"))),
    };

    let (accidental, oct_idx): (i16, usize) = match bytes[1] as char {
        '#' => (1, 2),
        'b' | 'B' => (-1, 2),
        _ => (0, 1),
    };

    let octave: i16 = raw[oct_idx..].parse().map_err(|_| {
        IngestError::InvalidNotes(format!("missing/invalid octave in note '{raw}'"))
    })?;

    let midi = (octave + 1) * 12 + base_semitone + accidental;
    if !(0..=127).contains(&midi) {
        return Err(IngestError::InvalidNotes(format!(
            "note '{raw}' is outside MIDI range 0..=127"
        )));
    }

    Ok(MidiPitch::new(midi as u8).unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_two_hand_chords_accidentals_and_rests() {
        let text = "TITLE: Mini Study; BPM: 120; RH: C4 D#4:0.5 R:0.5 [C4 E4 G4]:2; LH: Bb2:2 C3:2";
        let project = TextNotesIngestor::new()
            .parse_str(text)
            .expect("valid text notes");

        assert_eq!(project.title, "Mini Study");
        assert_eq!(project.tracks.len(), 2);

        let rh = &project.tracks[0];
        assert_eq!(rh.role, TrackRole::UserPractice);
        assert_eq!(rh.notes.len(), 5); // C4 + D#4 + 3 chord notes
        assert_eq!(rh.notes[0].pitch.raw(), 60);
        assert_eq!(rh.notes[1].pitch.raw(), 63);
        assert_eq!(rh.notes[1].start_tick, 480);
        // After D#4 (240) + Rest (240), chord begins at tick 960
        assert_eq!(rh.notes[2].start_tick, 960);

        let lh = &project.tracks[1];
        assert_eq!(lh.role, TrackRole::AutoPlay);
        assert_eq!(lh.notes[0].pitch.raw(), 46); // Bb2
        assert_eq!(lh.notes[1].start_tick, 960);
    }
}