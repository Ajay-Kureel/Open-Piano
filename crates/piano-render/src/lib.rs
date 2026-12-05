pub mod keyboard;
pub mod stage;

#[cfg(test)]
mod tests {
    use piano_core::score::{Hand, InstrumentProfile, NoteEvent, SongProject, Track, TrackRole};
    use piano_core::tempo::TempoMap;
    use piano_core::types::{MidiPitch, NoteId, TrackId, Velocity};

    use crate::keyboard::{KeyboardLayout, KeyboardRange};
    use crate::stage::{StageConfig, build_stage_frame};

    #[test]
    fn keyboard_hit_test_prioritizes_black_key_over_white_key() {
        let layout = KeyboardLayout::build(KeyboardRange::COMPACT_61, 1200.0, 600.0);
        let c_sharp_4 = layout.key(61).expect("C#4 in 61-key range");

        let hit = layout
            .hit_test(c_sharp_4.x + c_sharp_4.width * 0.5, c_sharp_4.y + 10.0)
            .expect("should hit C#4");
        assert_eq!(hit.raw(), 61);
    }

    #[test]
    fn viewport_culling_filters_past_and_far_future_notes() {
        let mk = |id, start_tick| NoteEvent {
            id: NoteId(id),
            pitch: MidiPitch::new(60).unwrap(),
            start_tick,
            duration_ticks: 240,
            velocity: Velocity::new(100),
            hand: Hand::Right,
            finger: None,
        };

        let project = SongProject {
            title: "Cull Test".into(),
            ppq: 480,
            tempo_map: TempoMap::new(480, vec![]),
            time_signatures: vec![],
            tracks: vec![Track {
                id: TrackId(0),
                name: "Piano".into(),
                instrument: InstrumentProfile::AcousticPiano,
                role: TrackRole::UserPractice,
                octave_offset: 0,
                notes: vec![
                    mk(1, 0),      // Ended at 240 -> culled at current_tick = 1000
                    mk(2, 1200),   // Inside 8-beat lookahead -> visible
                    mk(3, 50_000), // Far future -> culled
                ],
            }],
        };

        let frame = build_stage_frame(&project, 1000, 0, 1280.0, 720.0, &StageConfig::default());
        assert_eq!(frame.falling_notes.len(), 1);
        assert_eq!(frame.falling_notes[0].label, "C");
    }
}