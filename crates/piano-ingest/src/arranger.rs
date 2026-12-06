use piano_core::score::{
    Hand, InstrumentProfile, NoteEvent, SongProject, TimeSignature, Track, TrackRole,
};
use piano_core::tempo::{TempoEvent, TempoMap};
use piano_core::types::{MidiPitch, NoteId, Tick, TrackId, Velocity};

pub const ARRANGER_PPQ: u16 = 480;

const MAJOR_PROFILE: [f64; 12] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];
const MINOR_PROFILE: [f64; 12] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];
const MAJOR_SCALE_INTERVALS: [u8; 7] = [0, 2, 4, 5, 7, 9, 11];
const MINOR_SCALE_INTERVALS: [u8; 7] = [0, 2, 3, 5, 7, 8, 10];

#[derive(Debug, Clone, Copy)]
pub struct RawStemNote {
    pub pitch: u8,
    pub start_sec: f64,
    pub duration_sec: f64,
    pub strength: f32, // Normalized 0.0..=1.0
}

#[derive(Debug, Clone)]
pub struct StemNoteBundle {
    pub title: String,
    pub bpm: f64,
    pub vocals: Vec<RawStemNote>,
    pub bass: Vec<RawStemNote>,
    pub harmony: Vec<RawStemNote>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetectedKey {
    pub tonic: u8,
    pub is_minor: bool,
}

impl DetectedKey {
    pub fn contains_pitch(self, midi_pitch: u8) -> bool {
        let interval = (midi_pitch + 12 - self.tonic) % 12;
        if self.is_minor {
            MINOR_SCALE_INTERVALS.contains(&interval)
        } else {
            MAJOR_SCALE_INTERVALS.contains(&interval)
        }
    }

    pub fn label(self) -> String {
        const NAMES: [&str; 12] = [
            "C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
        ];
        let mode = if self.is_minor { "min" } else { "maj" };
        format!("{} {mode}", NAMES[(self.tonic % 12) as usize])
    }
}

pub struct PianoArranger;

impl PianoArranger {
    /// Arranges separated vocal, bass, and harmony notes into a playable two-hand `SongProject`.
    pub fn arrange_cover(bundle: &StemNoteBundle) -> SongProject {
        let bpm = bundle.bpm.clamp(60.0, 180.0);
        let us_per_beat = (60_000_000.0 / bpm).round() as u32;
        let tempo_map = TempoMap::new(
            ARRANGER_PPQ,
            vec![TempoEvent {
                tick: 0,
                us_per_beat,
            }],
        );

        let key = detect_key(&bundle.vocals, &bundle.bass, &bundle.harmony);

        let melody_source = if bundle.vocals.len() >= 4 || bundle.harmony.is_empty() {
            &bundle.vocals
        } else {
            &bundle.harmony
        };
        let rh_clean = arrange_right_hand(melody_source, key);
        let lh_clean = arrange_left_hand(&bundle.bass, &bundle.harmony, &rh_clean, key);

        let mut next_id = 1u32;
        let rh_notes = convert_to_events(&rh_clean, &tempo_map, Hand::Right, &mut next_id);
        let lh_notes = convert_to_events(&lh_clean, &tempo_map, Hand::Left, &mut next_id);

        let mut tracks = Vec::new();
        let has_both = !rh_notes.is_empty() && !lh_notes.is_empty();

        if !rh_notes.is_empty() {
            tracks.push(Track {
                id: TrackId(tracks.len() as u32),
                name: "Right Hand (Melody)".into(),
                instrument: InstrumentProfile::AcousticPiano,
                role: TrackRole::UserPractice,
                octave_offset: 0,
                notes: rh_notes,
            });
        }

        if !lh_notes.is_empty() {
            tracks.push(Track {
                id: TrackId(tracks.len() as u32),
                name: "Left Hand (Bass & Chords)".into(),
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

        SongProject {
            title: format!("{} [{} Cover]", bundle.title, key.label()),
            ppq: ARRANGER_PPQ,
            tempo_map,
            time_signatures: vec![TimeSignature {
                tick: 0,
                numerator: 4,
                denominator: 4,
            }],
            tracks,
        }
    }
}

pub fn detect_key(
    vocals: &[RawStemNote],
    bass: &[RawStemNote],
    harmony: &[RawStemNote],
) -> DetectedKey {
    let mut hist = [0.0_f64; 12];
    let mut add = |notes: &[RawStemNote], weight: f64| {
        for n in notes {
            hist[(n.pitch % 12) as usize] += n.duration_sec * n.strength as f64 * weight;
        }
    };

    add(vocals, 1.5);
    add(bass, 2.0);
    add(harmony, 1.0);

    let total: f64 = hist.iter().sum();
    if total <= 1e-6 {
        return DetectedKey {
            tonic: 0,
            is_minor: false,
        };
    }

    let mut best_key = DetectedKey {
        tonic: 0,
        is_minor: false,
    };
    let mut best_corr = f64::NEG_INFINITY;

    for tonic in 0..12u8 {
        let maj = pearson_shifted(&hist, &MAJOR_PROFILE, tonic as usize);
        if maj > best_corr {
            best_corr = maj;
            best_key = DetectedKey {
                tonic,
                is_minor: false,
            };
        }
        let min = pearson_shifted(&hist, &MINOR_PROFILE, tonic as usize);
        if min > best_corr {
            best_corr = min;
            best_key = DetectedKey {
                tonic,
                is_minor: true,
            };
        }
    }

    best_key
}

fn pearson_shifted(hist: &[f64; 12], profile: &[f64; 12], tonic: usize) -> f64 {
    let mean_h = hist.iter().sum::<f64>() / 12.0;
    let mean_p = profile.iter().sum::<f64>() / 12.0;

    let mut num = 0.0;
    let mut den_h = 0.0;
    let mut den_p = 0.0;
    for i in 0..12 {
        let dh = hist[(i + tonic) % 12] - mean_h;
        let dp = profile[i] - mean_p;
        num += dh * dp;
        den_h += dh * dh;
        den_p += dp * dp;
    }

    let denom = (den_h * den_p).sqrt();
    if denom > 1e-12 { num / denom } else { 0.0 }
}

/// Computes ONE uniform octave shift (in semitones) so the track's median sits in `[target_lo, target_hi]`
/// without breaking melodic contour across octave boundaries.
fn compute_uniform_octave_shift(notes: &[RawStemNote], target_lo: i16, target_hi: i16) -> i16 {
    if notes.is_empty() {
        return 0;
    }
    let mut pitches: Vec<u8> = notes.iter().map(|n| n.pitch).collect();
    pitches.sort_unstable();
    let median = pitches[pitches.len() / 2] as i16;

    let mut shift = 0i16;
    while median + shift < target_lo {
        shift += 12;
    }
    while median + shift > target_hi {
        shift -= 12;
    }
    shift
}

fn shift_pitch_preserving_range(pitch: u8, uniform_shift: i16, min_p: u8, max_p: u8) -> u8 {
    let mut p = (pitch as i16 + uniform_shift).clamp(21, 108) as u8;
    while p < min_p {
        p = p.saturating_add(12);
    }
    while p > max_p {
        p = p.saturating_sub(12);
    }
    p
}

/// Cleans vocal/lead notes into a contour-preserving, playable Right Hand melody.
fn arrange_right_hand(raw: &[RawStemNote], key: DetectedKey) -> Vec<RawStemNote> {
    // Only filter weak, short out-of-key ghosts so real passing accidentals survive
    let filtered: Vec<RawStemNote> = raw
        .iter()
        .copied()
        .filter(|n| {
            if n.duration_sec < 0.075 {
                return false;
            }
            if !key.contains_pitch(n.pitch) && n.duration_sec < 0.14 && n.strength < 0.40 {
                return false;
            }
            true
        })
        .collect();

    // Shift whole melody uniformly into comfortable Right-Hand center (C4..=G5), allowing dips down to C3
    let uniform_shift = compute_uniform_octave_shift(&filtered, 60, 79);

    let mut notes: Vec<RawStemNote> = filtered
        .into_iter()
        .map(|mut n| {
            n.pitch = shift_pitch_preserving_range(n.pitch, uniform_shift, 48, 96);
            n
        })
        .collect();

    notes.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));

    // Pass 1: Vibrato & breath-gap smoother
    let mut smoothed: Vec<RawStemNote> = Vec::with_capacity(notes.len());
    for n in notes {
        if let Some(prev) = smoothed.last_mut() {
            let prev_end = prev.start_sec + prev.duration_sec;
            let gap = n.start_sec - prev_end;
            let pitch_diff = (n.pitch as i16 - prev.pitch as i16).abs();

            if pitch_diff == 0 && gap <= 0.06 {
                let new_end = prev_end.max(n.start_sec + n.duration_sec);
                prev.duration_sec = new_end - prev.start_sec;
                prev.strength = prev.strength.max(n.strength);
                continue;
            }
            if pitch_diff == 1 && gap <= 0.04 && n.duration_sec < 0.10 && n.strength <= prev.strength
            {
                let new_end = prev_end.max(n.start_sec + n.duration_sec);
                prev.duration_sec = new_end - prev.start_sec;
                continue;
            }
        }
        smoothed.push(n);
    }

    // Pass 2: Monophonic skyline (keeps strongest/highest lead voice clean)
    let mut skyline: Vec<RawStemNote> = Vec::with_capacity(smoothed.len());
    for n in smoothed {
        if let Some(prev) = skyline.last_mut() {
            let prev_end = prev.start_sec + prev.duration_sec;
            if (n.start_sec - prev.start_sec).abs() < 0.055 {
                if n.strength > prev.strength + 0.12
                    || (n.pitch > prev.pitch && n.strength >= prev.strength - 0.10)
                {
                    *prev = n;
                }
                continue;
            }
            if prev_end > n.start_sec {
                prev.duration_sec = (n.start_sec - prev.start_sec - 0.015).max(0.06);
            }
        }
        skyline.push(n);
    }

    skyline
}

/// Combines isolated bass roots + sparse in-key harmony within a playable 1-octave Left-Hand span.
fn arrange_left_hand(
    bass: &[RawStemNote],
    harmony: &[RawStemNote],
    rh_melody: &[RawStemNote],
    key: DetectedKey,
) -> Vec<RawStemNote> {
    let bass_filtered: Vec<RawStemNote> = bass
        .iter()
        .copied()
        .filter(|n| n.duration_sec >= 0.10 && (key.contains_pitch(n.pitch) || n.strength > 0.50))
        .collect();

    let bass_shift = compute_uniform_octave_shift(&bass_filtered, 38, 52);
    let mut bass_clean: Vec<RawStemNote> = bass_filtered
        .into_iter()
        .map(|mut n| {
            n.pitch = shift_pitch_preserving_range(n.pitch, bass_shift, 36, 59);
            n
        })
        .collect();

    bass_clean.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));

    let mut mono_bass: Vec<RawStemNote> = Vec::with_capacity(bass_clean.len());
    for n in bass_clean {
        if let Some(prev) = mono_bass.last_mut() {
            if (n.start_sec - prev.start_sec).abs() < 0.07 {
                if n.strength > prev.strength {
                    *prev = n;
                }
                continue;
            }
            let prev_end = prev.start_sec + prev.duration_sec;
            if prev_end > n.start_sec {
                prev.duration_sec = (n.start_sec - prev.start_sec - 0.02).max(0.08);
            }
        }
        mono_bass.push(n);
    }

    let harmony_filtered: Vec<RawStemNote> = harmony
        .iter()
        .copied()
        .filter(|n| n.duration_sec >= 0.14 && key.contains_pitch(n.pitch) && n.strength >= 0.35)
        .collect();

    let harmony_shift = compute_uniform_octave_shift(&harmony_filtered, 48, 67);
    let mut harmony_candidates: Vec<RawStemNote> = harmony_filtered
        .into_iter()
        .map(|mut n| {
            n.pitch = shift_pitch_preserving_range(n.pitch, harmony_shift, 43, 64);
            n
        })
        .collect();

    harmony_candidates.sort_by(|a, b| {
        a.start_sec
            .total_cmp(&b.start_sec)
            .then_with(|| b.strength.total_cmp(&a.strength))
    });

    let mut result = mono_bass.clone();
    let mut last_harmony_time = -1.0_f64;
    let mut added_in_cluster = 0usize;

    for h in harmony_candidates {
        if (h.start_sec - last_harmony_time).abs() > 0.12 {
            last_harmony_time = h.start_sec;
            added_in_cluster = 0;
        }
        if added_in_cluster >= 2 {
            continue;
        }

        let collides_rh = rh_melody.iter().any(|r| {
            let r_end = r.start_sec + r.duration_sec;
            r.start_sec <= h.start_sec + 0.05
                && r_end >= h.start_sec
                && h.pitch >= r.pitch.saturating_sub(2)
        });
        if collides_rh {
            continue;
        }

        if let Some(b) = mono_bass.iter().find(|b| {
            b.start_sec <= h.start_sec + 0.05 && (b.start_sec + b.duration_sec) >= h.start_sec
        }) {
            let span = h.pitch as i16 - b.pitch as i16;
            if span <= 0 || span > 12 {
                continue;
            }
        }

        result.push(h);
        added_in_cluster += 1;
    }

    result.sort_by(|a, b| {
        a.start_sec
            .total_cmp(&b.start_sec)
            .then_with(|| a.pitch.cmp(&b.pitch))
    });
    result
}

/// Converts exact timestamps into canonical ticks (preserving real musical micro-timing)
/// with a 1-beat lead-in and 35ms duplicate suppression.
fn convert_to_events(
    raw: &[RawStemNote],
    tempo_map: &TempoMap,
    hand: Hand,
    next_id: &mut u32,
) -> Vec<NoteEvent> {
    let lead_in: Tick = ARRANGER_PPQ as Tick;
    let min_dur_ticks: Tick = (ARRANGER_PPQ / 8) as Tick; // 60 ticks
    let dedup_ticks: Tick = tempo_map.duration_ms_to_ticks_at(0, 35).max(16);

    let mut events: Vec<NoteEvent> = Vec::with_capacity(raw.len());
    for n in raw {
        let Some(pitch) = MidiPitch::new(n.pitch) else {
            continue;
        };

        let start_tick = tempo_map
            .us_to_tick((n.start_sec.max(0.0) * 1_000_000.0).round() as u64)
            .saturating_add(lead_in);
        let end_tick = tempo_map
            .us_to_tick(((n.start_sec + n.duration_sec).max(0.0) * 1_000_000.0).round() as u64)
            .saturating_add(lead_in);
        let duration_ticks = end_tick.saturating_sub(start_tick).max(min_dur_ticks);

        // Drop duplicate identical pitch triggered within 35ms
        if events
            .iter()
            .rev()
            .take(8)
            .any(|e| e.pitch == pitch && start_tick.abs_diff(e.start_tick) <= dedup_ticks)
        {
            continue;
        }

        let vel = ((n.strength.clamp(0.25, 1.0) * 105.0).round() as u8).clamp(52, 115);
        let id = NoteId(*next_id);
        *next_id += 1;

        events.push(NoteEvent {
            id,
            pitch,
            start_tick,
            duration_ticks,
            velocity: Velocity::new(vel),
            hand,
            finger: None,
        });
    }

    events.sort_by_key(|e| (e.start_tick, e.pitch));
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_detector_identifies_c_major() {
        let melody = vec![
            RawStemNote { pitch: 60, start_sec: 0.0, duration_sec: 0.5, strength: 0.9 },
            RawStemNote { pitch: 64, start_sec: 0.5, duration_sec: 0.5, strength: 0.9 },
            RawStemNote { pitch: 67, start_sec: 1.0, duration_sec: 0.5, strength: 0.9 },
            RawStemNote { pitch: 65, start_sec: 1.5, duration_sec: 0.5, strength: 0.8 },
            RawStemNote { pitch: 60, start_sec: 2.0, duration_sec: 1.0, strength: 0.95 },
        ];
        let key = detect_key(&melody, &[], &[]);
        assert_eq!(key, DetectedKey { tonic: 0, is_minor: false });
    }

    #[test]
    fn arranger_preserves_melody_contour_across_middle_c() {
        // Descending phrase E4 -> D4 -> C4 -> B3 -> A3 must NOT jump up to B4/A4!
        let bundle = StemNoteBundle {
            title: "Contour Test".into(),
            bpm: 120.0,
            vocals: vec![
                RawStemNote { pitch: 64, start_sec: 0.0, duration_sec: 0.4, strength: 0.9 },
                RawStemNote { pitch: 62, start_sec: 0.5, duration_sec: 0.4, strength: 0.9 },
                RawStemNote { pitch: 60, start_sec: 1.0, duration_sec: 0.4, strength: 0.9 },
                RawStemNote { pitch: 59, start_sec: 1.5, duration_sec: 0.4, strength: 0.9 },
                RawStemNote { pitch: 57, start_sec: 2.0, duration_sec: 0.4, strength: 0.9 },
            ],
            bass: vec![],
            harmony: vec![],
        };

        let project = PianoArranger::arrange_cover(&bundle);
        let pitches: Vec<u8> = project.tracks[0].notes.iter().map(|n| n.pitch.raw()).collect();
        assert_eq!(pitches, vec![64, 62, 60, 59, 57]);
    }

    #[test]
    fn arranger_absorbs_vocal_vibrato_and_caps_left_hand_span() {
        let bundle = StemNoteBundle {
            title: "Ballad".into(),
            bpm: 120.0,
            vocals: vec![
                RawStemNote { pitch: 60, start_sec: 0.0, duration_sec: 0.4, strength: 0.9 },
                RawStemNote { pitch: 61, start_sec: 0.41, duration_sec: 0.06, strength: 0.6 },
                RawStemNote { pitch: 60, start_sec: 0.48, duration_sec: 0.4, strength: 0.9 },
                RawStemNote { pitch: 64, start_sec: 1.0, duration_sec: 0.5, strength: 0.9 },
            ],
            bass: vec![
                RawStemNote { pitch: 48, start_sec: 0.0, duration_sec: 1.0, strength: 0.95 },
            ],
            harmony: vec![
                RawStemNote { pitch: 55, start_sec: 0.0, duration_sec: 0.8, strength: 0.7 },
                RawStemNote { pitch: 64, start_sec: 0.0, duration_sec: 0.8, strength: 0.7 },
            ],
        };

        let project = PianoArranger::arrange_cover(&bundle);
        assert_eq!(project.tracks.len(), 2);

        let rh_pitches: Vec<u8> = project.tracks[0].notes.iter().map(|n| n.pitch.raw()).collect();
        assert!(!rh_pitches.contains(&61), "vibrato C#4 should be absorbed: {rh_pitches:?}");

        let lh_pitches: Vec<u8> = project.tracks[1].notes.iter().map(|n| n.pitch.raw()).collect();
        assert!(lh_pitches.contains(&48));
        assert!(lh_pitches.contains(&55));
        assert!(!lh_pitches.contains(&64));
    }
}