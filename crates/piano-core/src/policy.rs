use crate::chord::{ChordGate, build_chord_gates};
use crate::score::{SongProject, TrackRole};
use crate::tempo::TempoMap;
use crate::types::{MidiPitch, NoteId, Tick};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LessonMode {
    /// Mode 3: Continuous playback with all tracks auto-played; no grading.
    Demo,
    /// Mode 1: Continuous playback; target tracks muted and graded by timing window.
    Flow,
    /// Mode 2: Playback holds at each ChordGate until required pitches are struck.
    Wait,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockDirective {
    Advance,
    HoldAt(Tick),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteFeedback {
    Hit { note_id: NoteId, timing_error_ms: i32 },
    WrongPitch { pitch: MidiPitch },
    Missed { note_id: NoteId },
}

#[derive(Debug, Clone, Copy)]
pub struct EvalContext<'a> {
    pub current_tick: Tick,
    pub proposed_tick: Tick,
    pub current_us: u64,
    pub proposed_us: u64,
    pub tempo_multiplier: f64,
    pub tempo_map: &'a TempoMap,
}

pub trait LessonPolicy: Send {
    fn mode(&self) -> LessonMode;

    /// Evaluates clock progression and appends any time-triggered feedback (e.g. Missed notes).
    fn evaluate_tick(
        &mut self,
        ctx: &EvalContext<'_>,
        out_feedback: &mut Vec<NoteFeedback>,
    ) -> ClockDirective;

    /// Evaluates a fresh user key strike against the active policy.
    fn on_note_on(
        &mut self,
        pitch: MidiPitch,
        current_us: u64,
        tempo_multiplier: f64,
        tempo_map: &TempoMap,
    ) -> Option<NoteFeedback>;

    /// Resets internal cursors after a seek or restart.
    fn reset(&mut self, seek_tick: Tick);
}

// ---------------------------------------------------------------------------
// 1. DemoPolicy (Mode 3: Listen & Watch)
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct DemoPolicy;

impl LessonPolicy for DemoPolicy {
    fn mode(&self) -> LessonMode {
        LessonMode::Demo
    }

    fn evaluate_tick(
        &mut self,
        _ctx: &EvalContext<'_>,
        _out_feedback: &mut Vec<NoteFeedback>,
    ) -> ClockDirective {
        ClockDirective::Advance
    }

    fn on_note_on(
        &mut self,
        _pitch: MidiPitch,
        _current_us: u64,
        _tempo_multiplier: f64,
        _tempo_map: &TempoMap,
    ) -> Option<NoteFeedback> {
        None
    }

    fn reset(&mut self, _seek_tick: Tick) {}
}

// ---------------------------------------------------------------------------
// 2. FlowPolicy (Mode 1: Continuous Play-Along + Timing Grading)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TargetStatus {
    Pending,
    Hit,
    Missed,
}

#[derive(Debug, Clone)]
struct FlowTarget {
    note_id: NoteId,
    start_tick: Tick,
    start_us: u64,
    pitch: MidiPitch,
    status: TargetStatus,
}

#[derive(Debug)]
pub struct FlowPolicy {
    targets: Vec<FlowTarget>,
    hit_window_ms: u64,
    miss_cursor: usize,
}

impl FlowPolicy {
    pub fn from_project(
        project: &SongProject,
        global_octave_shift: i8,
        hit_window_ms: u64,
    ) -> Self {
        let mut targets = Vec::new();
        for track in &project.tracks {
            if track.role != TrackRole::UserPractice {
                continue;
            }
            let shift = (track.octave_offset + global_octave_shift).saturating_mul(12);
            for note in &track.notes {
                if let Some(pitch) = note.pitch.transpose(shift) {
                    targets.push(FlowTarget {
                        note_id: note.id,
                        start_tick: note.start_tick,
                        start_us: project.tempo_map.tick_to_us(note.start_tick),
                        pitch,
                        status: TargetStatus::Pending,
                    });
                }
            }
        }
        targets.sort_by_key(|t| (t.start_tick, t.pitch));

        Self {
            targets,
            hit_window_ms,
            miss_cursor: 0,
        }
    }

    fn window_score_us(&self, tempo_multiplier: f64) -> i64 {
        ((self.hit_window_ms as f64) * 1_000.0 * tempo_multiplier).round() as i64
    }
}

impl LessonPolicy for FlowPolicy {
    fn mode(&self) -> LessonMode {
        LessonMode::Flow
    }

    fn evaluate_tick(
        &mut self,
        ctx: &EvalContext<'_>,
        out_feedback: &mut Vec<NoteFeedback>,
    ) -> ClockDirective {
        let window_us = self.window_score_us(ctx.tempo_multiplier);
        let proposed_us = ctx.proposed_us as i64;

        while self.miss_cursor < self.targets.len() {
            let target = &mut self.targets[self.miss_cursor];
            let deadline = target.start_us as i64 + window_us;
            if proposed_us <= deadline {
                break;
            }
            if target.status == TargetStatus::Pending {
                target.status = TargetStatus::Missed;
                out_feedback.push(NoteFeedback::Missed {
                    note_id: target.note_id,
                });
            }
            self.miss_cursor += 1;
        }

        ClockDirective::Advance
    }

    fn on_note_on(
        &mut self,
        pitch: MidiPitch,
        current_us: u64,
        tempo_multiplier: f64,
        _tempo_map: &TempoMap,
    ) -> Option<NoteFeedback> {
        let window_us = self.window_score_us(tempo_multiplier);
        let now = current_us as i64;

        for target in &mut self.targets[self.miss_cursor..] {
            let delta = now - target.start_us as i64;
            if delta < -window_us {
                // Remaining targets are too far in the future (list is sorted)
                break;
            }
            if target.status == TargetStatus::Pending
                && target.pitch == pitch
                && delta.abs() <= window_us
            {
                target.status = TargetStatus::Hit;
                let timing_error_ms = (delta as f64 / (1_000.0 * tempo_multiplier)).round() as i32;
                return Some(NoteFeedback::Hit {
                    note_id: target.note_id,
                    timing_error_ms,
                });
            }
        }

        Some(NoteFeedback::WrongPitch { pitch })
    }

    fn reset(&mut self, seek_tick: Tick) {
        self.miss_cursor = self
            .targets
            .partition_point(|t| t.start_tick < seek_tick);
        for target in &mut self.targets[self.miss_cursor..] {
            target.status = TargetStatus::Pending;
        }
    }
}

// ---------------------------------------------------------------------------
// 3. WaitPolicy (Mode 2: Guided Step-Through Chord Gates)
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub struct WaitPolicy {
    gates: Vec<ChordGate>,
    gate_index: usize,
    satisfied: Vec<bool>, // Parallel to gates[gate_index].required_pitches
    early_grace_ms: u64,
}

impl WaitPolicy {
    pub fn from_project(
        project: &SongProject,
        global_octave_shift: i8,
        chord_epsilon_ms: u64,
        early_grace_ms: u64,
    ) -> Self {
        let gates = build_chord_gates(project, global_octave_shift, chord_epsilon_ms);
        let satisfied = gates
            .first()
            .map(|g| vec![false; g.required_pitches.len()])
            .unwrap_or_default();

        Self {
            gates,
            gate_index: 0,
            satisfied,
            early_grace_ms,
        }
    }

    pub fn active_gate(&self) -> Option<&ChordGate> {
        self.gates.get(self.gate_index)
    }

    fn advance_gate(&mut self) {
        self.gate_index += 1;
        self.satisfied = self
            .gates
            .get(self.gate_index)
            .map(|g| vec![false; g.required_pitches.len()])
            .unwrap_or_default();
    }
}

impl LessonPolicy for WaitPolicy {
    fn mode(&self) -> LessonMode {
        LessonMode::Wait
    }

    fn evaluate_tick(
        &mut self,
        _ctx: &EvalContext<'_>,
        _out_feedback: &mut Vec<NoteFeedback>,
    ) -> ClockDirective {
        let Some(gate) = self.gates.get(self.gate_index) else {
            return ClockDirective::Advance;
        };

        if _ctx.proposed_tick >= gate.anchor_tick {
            ClockDirective::HoldAt(gate.anchor_tick)
        } else {
            ClockDirective::Advance
        }
    }

    fn on_note_on(
        &mut self,
        pitch: MidiPitch,
        current_us: u64,
        tempo_multiplier: f64,
        tempo_map: &TempoMap,
    ) -> Option<NoteFeedback> {
        let gate = self.gates.get(self.gate_index)?;
        let gate_us = tempo_map.tick_to_us(gate.anchor_tick);
        let grace_score_us =
            ((self.early_grace_ms as f64) * 1_000.0 * tempo_multiplier).round() as u64;

        // Ignore strikes made far before the next gate arrives
        if current_us.saturating_add(grace_score_us) < gate_us {
            return Some(NoteFeedback::WrongPitch { pitch });
        }

        if let Some(pos) = gate.required_pitches.iter().position(|&p| p == pitch) {
            self.satisfied[pos] = true;
            let note_id = gate
                .note_ids
                .get(pos)
                .copied()
                .unwrap_or(gate.note_ids[0]);
            let timing_error_ms = ((current_us as i64 - gate_us as i64) as f64
                / (1_000.0 * tempo_multiplier))
                .round() as i32;

            if self.satisfied.iter().all(|&done| done) {
                self.advance_gate();
            }

            return Some(NoteFeedback::Hit {
                note_id,
                timing_error_ms,
            });
        }

        Some(NoteFeedback::WrongPitch { pitch })
    }

    fn reset(&mut self, seek_tick: Tick) {
        self.gate_index = self.gates.partition_point(|g| g.anchor_tick < seek_tick);
        self.satisfied = self
            .gates
            .get(self.gate_index)
            .map(|g| vec![false; g.required_pitches.len()])
            .unwrap_or_default();
    }
}