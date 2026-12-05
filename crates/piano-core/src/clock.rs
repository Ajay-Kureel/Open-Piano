use crate::tempo::TempoMap;
use crate::types::Tick;

#[derive(Debug, Clone)]
pub struct PlaybackClock {
    score_us: f64,         // Current position in canonical 1.0x microseconds
    tempo_multiplier: f64, // Clamped 0.25..=2.0 (0.5 = half speed)
    playing: bool,
}

impl PlaybackClock {
    pub fn new() -> Self {
        Self {
            score_us: 0.0,
            tempo_multiplier: 1.0,
            playing: false,
        }
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn tempo_multiplier(&self) -> f64 {
        self.tempo_multiplier
    }

    pub fn score_us(&self) -> u64 {
        self.score_us.max(0.0) as u64
    }

    pub fn set_tempo_multiplier(&mut self, mult: f64) {
        self.tempo_multiplier = mult.clamp(0.25, 2.0);
    }

    pub fn play(&mut self) {
        self.playing = true;
    }

    pub fn pause(&mut self) {
        self.playing = false;
    }

    pub fn seek_tick(&mut self, tick: Tick, tempo_map: &TempoMap) {
        self.score_us = tempo_map.tick_to_us(tick) as f64;
    }

    /// Snaps the clock to a specific gate tick without pausing playback intent.
    pub fn clamp_to_tick(&mut self, tick: Tick, tempo_map: &TempoMap) {
        self.score_us = tempo_map.tick_to_us(tick) as f64;
    }

    /// Computes proposed next tick without mutating state yet (so LessonPolicy can HoldAt).
    pub fn preview_advance(&self, wall_delta_us: u64, tempo_map: &TempoMap) -> Tick {
        if !self.playing {
            return self.current_tick(tempo_map);
        }
        let next_us = self.score_us + (wall_delta_us as f64 * self.tempo_multiplier);
        tempo_map.us_to_tick(next_us as u64)
    }

    pub fn commit_advance(&mut self, wall_delta_us: u64) {
        if self.playing {
            self.score_us += wall_delta_us as f64 * self.tempo_multiplier;
        }
    }

    pub fn current_tick(&self, tempo_map: &TempoMap) -> Tick {
        tempo_map.us_to_tick(self.score_us())
    }
}

impl Default for PlaybackClock {
    fn default() -> Self {
        Self::new()
    }
}