pub mod chord;
pub mod clock;
pub mod policy;
pub mod score;
pub mod tempo;
pub mod types;

#[cfg(test)]
mod tests {
    use crate::chord::build_chord_gates;
    use crate::clock::PlaybackClock;
    use crate::score::{Hand, InstrumentProfile, NoteEvent, SongProject, Track, TrackRole};
    use crate::tempo::{TempoEvent, TempoMap};
    use crate::types::{MidiPitch, NoteId, TrackId, Velocity};

    #[test]
    fn tempo_map_roundtrip_with_bpm_change() {
        // PPQ 480: 120 BPM (500_000 us/beat) from tick 0, 60 BPM (1_000_000 us/beat) from tick 480
        let map = TempoMap::new(
            480,
            vec![
                TempoEvent { tick: 0, us_per_beat: 500_000 },
                TempoEvent { tick: 480, us_per_beat: 1_000_000 },
            ],
        );

        assert_eq!(map.tick_to_us(480), 500_000);
        assert_eq!(map.tick_to_us(960), 1_500_000);
        assert_eq!(map.us_to_tick(500_000), 480);
        assert_eq!(map.us_to_tick(1_500_000), 960);
    }

    #[test]
    fn playback_clock_half_speed() {
        let map = TempoMap::new(480, vec![TempoEvent { tick: 0, us_per_beat: 500_000 }]);
        let mut clock = PlaybackClock::new();
        clock.set_tempo_multiplier(0.5);
        clock.play();

        // 1 real second at 0.5x speed = 0.5 canonical seconds = 1 beat (480 ticks) at 120 BPM
        let preview = clock.preview_advance(1_000_000, &map);
        assert_eq!(preview, 480);
        clock.commit_advance(1_000_000);
        assert_eq!(clock.current_tick(&map), 480);
    }

    #[test]
    fn chord_gate_clusters_micro_timing() {
        let make_note = |id, pitch, start_tick| NoteEvent {
            id: NoteId(id),
            pitch: MidiPitch::new(pitch).unwrap(),
            start_tick,
            duration_ticks: 240,
            velocity: Velocity::new(100),
            hand: Hand::Right,
            finger: None,
        };

        let project = SongProject {
            title: "Test".into(),
            ppq: 480,
            tempo_map: TempoMap::new(480, vec![]), // 120 BPM -> 30 ms ≈ 28 ticks
            time_signatures: vec![],
            tracks: vec![Track {
                id: TrackId(0),
                name: "Piano".into(),
                instrument: InstrumentProfile::AcousticPiano,
                role: TrackRole::UserPractice,
                octave_offset: 0,
                notes: vec![
                    make_note(1, 60, 480),
                    make_note(2, 64, 485),
                    make_note(3, 67, 492),
                    make_note(4, 72, 960),
                ],
            }],
        };

        let gates = build_chord_gates(&project, 0, 30);
        assert_eq!(gates.len(), 2);
        assert_eq!(gates[0].anchor_tick, 480);
        assert_eq!(gates[0].required_pitches.len(), 3);
        assert_eq!(gates[1].anchor_tick, 960);
        assert_eq!(gates[1].required_pitches.len(), 1);
    }

    #[test]
    fn pitch_transpose_bounds() {
        let high = MidiPitch::new(120).unwrap();
        assert_eq!(high.transpose(12), None);
        assert_eq!(high.transpose(-12), MidiPitch::new(108));
    }
}