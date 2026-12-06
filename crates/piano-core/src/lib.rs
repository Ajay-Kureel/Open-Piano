pub mod chord;
pub mod clock;
pub mod controller;
pub mod policy;
pub mod score;
pub mod tempo;
pub mod types;
pub mod practice;
#[cfg(test)]
mod tests {
    use crate::chord::build_chord_gates;
    use crate::clock::PlaybackClock;
    use crate::score::{Hand, InstrumentProfile, NoteEvent, SongProject, Track, TrackRole};
    use crate::tempo::{TempoEvent, TempoMap};
    use crate::types::{MidiPitch, NoteId, TrackId, Velocity};
    use crate::controller::{AutoPlayEvent, LessonController};
    use crate::policy::{LessonMode, NoteFeedback};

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

    fn sample_two_hand_project() -> SongProject {
        let note = |id, pitch, start_tick, dur, hand| NoteEvent {
            id: NoteId(id),
            pitch: MidiPitch::new(pitch).unwrap(),
            start_tick,
            duration_ticks: dur,
            velocity: Velocity::new(100),
            hand,
            finger: None,
        };

        SongProject {
            title: "Two Hand Study".into(),
            ppq: 480,
            tempo_map: TempoMap::new(480, vec![]), // 120 BPM: 480 ticks = 500_000 us
            time_signatures: vec![],
            tracks: vec![
                // Track 0: Right hand (rolled C+E chord at tick 480, then repeated C at tick 960)
                Track {
                    id: TrackId(0),
                    name: "Right Hand".into(),
                    instrument: InstrumentProfile::AcousticPiano,
                    role: TrackRole::UserPractice,
                    octave_offset: 0,
                    notes: vec![
                        note(1, 60, 480, 240, Hand::Right),
                        note(2, 64, 486, 240, Hand::Right),
                        note(3, 60, 960, 240, Hand::Right),
                    ],
                },
                // Track 1: Left hand bass note at tick 480
                Track {
                    id: TrackId(1),
                    name: "Left Hand".into(),
                    instrument: InstrumentProfile::AcousticPiano,
                    role: TrackRole::AutoPlay,
                    octave_offset: 0,
                    notes: vec![note(4, 48, 480, 480, Hand::Left)],
                },
            ],
        }
    }

    #[test]
    fn demo_mode_autoplays_all_tracks_and_ignores_input() {
        let mut ctrl = LessonController::new(sample_two_hand_project(), LessonMode::Demo);
        ctrl.play();

        let step = ctrl.step(550_000); // Passes tick 480 and 486
        assert!(!step.is_holding);
        assert_eq!(step.auto_play_events.len(), 3); // C4, E4, and Left-Hand C3 all auto-play
        assert_eq!(ctrl.on_user_note_on(MidiPitch::new(60).unwrap()), None);
    }

    #[test]
    fn wait_mode_holds_for_chord_while_left_hand_autoplays() {
        let mut ctrl = LessonController::new(sample_two_hand_project(), LessonMode::Wait);
        ctrl.play();

        // Advance past tick 480 -> must hold at anchor 480, and trigger ONLY Left-Hand C3 autoplay
        let step1 = ctrl.step(600_000);
        assert!(step1.is_holding);
        assert_eq!(step1.current_tick, 480);
        assert_eq!(
            step1.auto_play_events,
            vec![AutoPlayEvent::NoteOn {
                track_id: TrackId(1),
                pitch: MidiPitch::new(48).unwrap(),
                velocity: Velocity::new(100),
            }]
        );

        // Wrong pitch keeps gate locked
        let wrong = ctrl.on_user_note_on(MidiPitch::new(62).unwrap());
        assert!(matches!(wrong, Some(NoteFeedback::WrongPitch { .. })));
        assert!(ctrl.step(100_000).is_holding);

        // Strike first chord note (C4) -> still waiting for E4
        let hit1 = ctrl.on_user_note_on(MidiPitch::new(60).unwrap());
        assert!(matches!(hit1, Some(NoteFeedback::Hit { .. })));
        assert!(ctrl.step(100_000).is_holding);

        // Strike second chord note (E4) -> gate unlocks, clock advances!
        let hit2 = ctrl.on_user_note_on(MidiPitch::new(64).unwrap());
        assert!(matches!(hit2, Some(NoteFeedback::Hit { .. })));
        let step_after = ctrl.step(100_000);
        assert!(!step_after.is_holding);
        assert!(step_after.current_tick > 480);
    }

    #[test]
    fn wait_mode_requires_fresh_strike_for_next_gate() {
        let mut ctrl = LessonController::new(sample_two_hand_project(), LessonMode::Wait);
        ctrl.play();

        ctrl.step(600_000); // Hold at gate 0 (480: C4+E4)
        ctrl.on_user_note_on(MidiPitch::new(60).unwrap());
        ctrl.on_user_note_on(MidiPitch::new(64).unwrap());

        // Advance to gate 1 (960: C4 again) -> must hold until C4 is struck freshly
        let step_gate2 = ctrl.step(600_000);
        assert!(step_gate2.is_holding);
        assert_eq!(step_gate2.current_tick, 960);

        ctrl.on_user_note_on(MidiPitch::new(60).unwrap());
        assert!(!ctrl.step(100_000).is_holding);
    }

    #[test]
    fn flow_mode_grades_hits_and_emits_misses() {
        let mut ctrl = LessonController::new(sample_two_hand_project(), LessonMode::Flow);
        ctrl.play();

        // Advance right onto tick 480 (500_000 us)
        let s1 = ctrl.step(500_000);
        assert!(!s1.is_holding);
        assert!(s1.feedback.is_empty());

        // User hits C4 on time, forgets E4
        let fb = ctrl.on_user_note_on(MidiPitch::new(60).unwrap());
        assert!(matches!(fb, Some(NoteFeedback::Hit { note_id: NoteId(1), .. })));

        // Advance 200ms past E4's hit window -> E4 must register as Missed
        let s2 = ctrl.step(200_000);
        assert_eq!(s2.feedback, vec![NoteFeedback::Missed { note_id: NoteId(2) }]);
        assert_eq!(ctrl.stats().hits, 1);
        assert_eq!(ctrl.stats().misses, 1);
    }
}