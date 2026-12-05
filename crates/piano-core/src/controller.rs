use crate::clock::PlaybackClock;
use crate::policy::{
    ClockDirective, DemoPolicy, EvalContext, FlowPolicy, LessonMode, LessonPolicy, NoteFeedback,
    WaitPolicy,
};
use crate::score::{SongProject, TrackRole};
use crate::types::{MidiPitch, Tick, TrackId, Velocity};

pub const DEFAULT_CHORD_EPSILON_MS: u64 = 30;
pub const DEFAULT_HIT_WINDOW_MS: u64 = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoPlayEvent {
    NoteOn {
        track_id: TrackId,
        pitch: MidiPitch,
        velocity: Velocity,
    },
    NoteOff {
        track_id: TrackId,
        pitch: MidiPitch,
    },
    AllNotesOff,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionStats {
    pub hits: u32,
    pub misses: u32,
    pub wrong_pitches: u32,
    pub current_streak: u32,
    pub best_streak: u32,
}

impl SessionStats {
    pub fn record(&mut self, feedback: NoteFeedback) {
        match feedback {
            NoteFeedback::Hit { .. } => {
                self.hits += 1;
                self.current_streak += 1;
                self.best_streak = self.best_streak.max(self.current_streak);
            }
            NoteFeedback::Missed { .. } => {
                self.misses += 1;
                self.current_streak = 0;
            }
            NoteFeedback::WrongPitch { .. } => {
                self.wrong_pitches += 1;
                self.current_streak = 0;
            }
        }
    }

    pub fn accuracy_percent(&self) -> f32 {
        let total = self.hits + self.misses;
        if total == 0 {
            100.0
        } else {
            (self.hits as f32 / total as f32) * 100.0
        }
    }
}

#[derive(Debug, Default)]
pub struct StepOutput {
    pub current_tick: Tick,
    /// True when WaitPolicy is holding the clock (signals piano-audio to fade backing stems).
    pub is_holding: bool,
    pub auto_play_events: Vec<AutoPlayEvent>,
    pub feedback: Vec<NoteFeedback>,
}

#[derive(Debug, Clone, Copy)]
struct ActiveAutoNote {
    end_tick: Tick,
    track_id: TrackId,
    pitch: MidiPitch,
}

pub struct LessonController {
    project: SongProject,
    clock: PlaybackClock,
    policy: Box<dyn LessonPolicy>,
    global_octave_shift: i8,
    chord_epsilon_ms: u64,
    hit_window_ms: u64,
    last_dispatched_tick: Option<Tick>,
    active_auto_notes: Vec<ActiveAutoNote>,
    stats: SessionStats,
}

impl LessonController {
    pub fn new(project: SongProject, mode: LessonMode) -> Self {
        let policy = Self::build_policy(
            &project,
            mode,
            0,
            DEFAULT_CHORD_EPSILON_MS,
            DEFAULT_HIT_WINDOW_MS,
        );

        Self {
            project,
            clock: PlaybackClock::new(),
            policy,
            global_octave_shift: 0,
            chord_epsilon_ms: DEFAULT_CHORD_EPSILON_MS,
            hit_window_ms: DEFAULT_HIT_WINDOW_MS,
            last_dispatched_tick: None,
            active_auto_notes: Vec::new(),
            stats: SessionStats::default(),
        }
    }

    fn build_policy(
        project: &SongProject,
        mode: LessonMode,
        global_octave_shift: i8,
        chord_epsilon_ms: u64,
        hit_window_ms: u64,
    ) -> Box<dyn LessonPolicy> {
        match mode {
            LessonMode::Demo => Box::new(DemoPolicy),
            LessonMode::Flow => Box::new(FlowPolicy::from_project(
                project,
                global_octave_shift,
                hit_window_ms,
            )),
            LessonMode::Wait => Box::new(WaitPolicy::from_project(
                project,
                global_octave_shift,
                chord_epsilon_ms,
                hit_window_ms,
            )),
        }
    }

    pub fn project(&self) -> &SongProject {
        &self.project
    }

    pub fn stats(&self) -> SessionStats {
        self.stats
    }

    pub fn mode(&self) -> LessonMode {
        self.policy.mode()
    }

    pub fn current_tick(&self) -> Tick {
        self.clock.current_tick(&self.project.tempo_map)
    }

    pub fn play(&mut self) {
        self.clock.play();
    }

    pub fn pause(&mut self) -> Vec<AutoPlayEvent> {
        self.clock.pause();
        self.silence_active_auto_notes()
    }

    pub fn set_tempo_multiplier(&mut self, mult: f64) {
        self.clock.set_tempo_multiplier(mult);
    }

    pub fn set_global_octave_shift(&mut self, octaves: i8) -> Vec<AutoPlayEvent> {
        self.global_octave_shift = octaves.clamp(-3, 3);
        let tick = self.current_tick();
        self.rebuild_policy(self.policy.mode(), tick);
        self.silence_active_auto_notes()
    }

    pub fn set_track_role(&mut self, track_id: TrackId, role: TrackRole) -> Vec<AutoPlayEvent> {
        if let Some(track) = self.project.tracks.iter_mut().find(|t| t.id == track_id) {
            track.role = role;
        }
        let tick = self.current_tick();
        self.rebuild_policy(self.policy.mode(), tick);
        self.silence_active_auto_notes()
    }

    pub fn set_mode(&mut self, mode: LessonMode) -> Vec<AutoPlayEvent> {
        let tick = self.current_tick();
        self.rebuild_policy(mode, tick);
        self.silence_active_auto_notes()
    }

    pub fn seek(&mut self, tick: Tick) -> Vec<AutoPlayEvent> {
        self.clock.seek_tick(tick, &self.project.tempo_map);
        self.policy.reset(tick);
        self.last_dispatched_tick = None;
        self.silence_active_auto_notes()
    }

    /// Advances the lesson by `wall_delta_us` (called from the UI/audio loop).
    pub fn step(&mut self, wall_delta_us: u64) -> StepOutput {
        let mut output = StepOutput {
            current_tick: self.current_tick(),
            ..Default::default()
        };

        if !self.clock.is_playing() {
            return output;
        }

        let current_tick = self.clock.current_tick(&self.project.tempo_map);
        let proposed_tick = self
            .clock
            .preview_advance(wall_delta_us, &self.project.tempo_map);
        let current_us = self.clock.score_us();
        let proposed_us =
            current_us + ((wall_delta_us as f64) * self.clock.tempo_multiplier()) as u64;

        let ctx = EvalContext {
            current_tick,
            proposed_tick,
            current_us,
            proposed_us,
            tempo_multiplier: self.clock.tempo_multiplier(),
            tempo_map: &self.project.tempo_map,
        };

        let directive = self.policy.evaluate_tick(&ctx, &mut output.feedback);
        for fb in &output.feedback {
            self.stats.record(*fb);
        }

        match directive {
            ClockDirective::Advance => {
                self.clock.commit_advance(wall_delta_us);
                output.is_holding = false;
            }
            ClockDirective::HoldAt(gate_tick) => {
                self.clock.clamp_to_tick(gate_tick, &self.project.tempo_map);
                output.is_holding = true;
            }
        }

        let new_tick = self.clock.current_tick(&self.project.tempo_map);
        output.current_tick = new_tick;
        self.collect_autoplay_events(new_tick, &mut output.auto_play_events);

        output
    }

    /// Routes a real-time user key strike (QWERTY or MIDI) into the active LessonPolicy.
    pub fn on_user_note_on(&mut self, pitch: MidiPitch) -> Option<NoteFeedback> {
        let feedback = self.policy.on_note_on(
            pitch,
            self.clock.score_us(),
            self.clock.tempo_multiplier(),
            &self.project.tempo_map,
        );
        if let Some(fb) = feedback {
            self.stats.record(fb);
        }
        feedback
    }

    fn rebuild_policy(&mut self, mode: LessonMode, seek_tick: Tick) {
        self.policy = Self::build_policy(
            &self.project,
            mode,
            self.global_octave_shift,
            self.chord_epsilon_ms,
            self.hit_window_ms,
        );
        self.policy.reset(seek_tick);
    }

    fn silence_active_auto_notes(&mut self) -> Vec<AutoPlayEvent> {
        if self.active_auto_notes.is_empty() {
            return Vec::new();
        }
        self.active_auto_notes.clear();
        vec![AutoPlayEvent::AllNotesOff]
    }

    fn should_autoplay(&self, role: TrackRole) -> bool {
        match self.policy.mode() {
            LessonMode::Demo => role != TrackRole::Muted,
            LessonMode::Flow | LessonMode::Wait => role == TrackRole::AutoPlay,
        }
    }

    fn collect_autoplay_events(&mut self, new_tick: Tick, out: &mut Vec<AutoPlayEvent>) {
        // 1. Release finished auto-played notes
        let mut idx = 0;
        while idx < self.active_auto_notes.len() {
            if self.active_auto_notes[idx].end_tick <= new_tick {
                let done = self.active_auto_notes.swap_remove(idx);
                out.push(AutoPlayEvent::NoteOff {
                    track_id: done.track_id,
                    pitch: done.pitch,
                });
            } else {
                idx += 1;
            }
        }

        // Avoid duplicate NoteOn triggers when held on the same tick
        if self.last_dispatched_tick == Some(new_tick) {
            return;
        }

        let start_bound = self.last_dispatched_tick;
        for track in &self.project.tracks {
            if !self.should_autoplay(track.role) {
                continue;
            }

            let semitone_shift = (track.octave_offset + self.global_octave_shift).saturating_mul(12);

            // Binary-search directly into the sorted note slice
            let first_idx = match start_bound {
                None => 0,
                Some(prev) => track.notes.partition_point(|n| n.start_tick <= prev),
            };

            for note in &track.notes[first_idx..] {
                if note.start_tick > new_tick {
                    break;
                }
                if let Some(pitch) = note.pitch.transpose(semitone_shift) {
                    out.push(AutoPlayEvent::NoteOn {
                        track_id: track.id,
                        pitch,
                        velocity: note.velocity,
                    });
                    self.active_auto_notes.push(ActiveAutoNote {
                        end_tick: note.end_tick(),
                        track_id: track.id,
                        pitch,
                    });
                }
            }
        }

        self.last_dispatched_tick = Some(new_tick);
    }

    pub fn is_playing(&self) -> bool {
        self.clock.is_playing()
    }

    pub fn tempo_multiplier(&self) -> f64 {
        self.clock.tempo_multiplier()
    }

    pub fn global_octave_shift(&self) -> i8 {
        self.global_octave_shift
    }
}