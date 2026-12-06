use crate::score::SongProject;
use crate::types::Tick;

/// Computes the final note-release tick across all tracks in a project.
pub fn song_end_tick(project: &SongProject) -> Tick {
    project
        .tracks
        .iter()
        .flat_map(|t| t.notes.iter())
        .map(|n| n.end_tick())
        .max()
        .unwrap_or(0)
}

/// Manages an A-B practice loop region over canonical song ticks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SectionLoop {
    point_a: Option<Tick>,
    point_b: Option<Tick>,
    enabled: bool,
}

impl SectionLoop {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn point_a(&self) -> Option<Tick> {
        self.point_a
    }

    pub fn point_b(&self) -> Option<Tick> {
        self.point_b
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Returns true when both endpoints form a valid non-empty span (`A < B`).
    pub fn is_ready(&self) -> bool {
        matches!((self.point_a, self.point_b), (Some(a), Some(b)) if b > a)
    }

    pub fn set_a(&mut self, tick: Tick) {
        self.point_a = Some(tick);
        if let Some(b) = self.point_b
            && b <= tick
        {
            self.point_b = None;
            self.enabled = false;
        }
    }

    /// Sets endpoint B (auto-swaps A and B if B is placed before A) and enables looping.
    pub fn set_b(&mut self, tick: Tick) {
        match self.point_a {
            Some(a) if tick < a => {
                self.point_a = Some(tick);
                self.point_b = Some(a);
                self.enabled = true;
            }
            Some(a) if tick == a => {
                // Avoid zero-length loop
                self.point_b = Some(a.saturating_add(480));
                self.enabled = true;
            }
            Some(_) => {
                self.point_b = Some(tick);
                self.enabled = true;
            }
            None => {
                self.point_a = Some(0);
                self.point_b = Some(tick.max(480));
                self.enabled = true;
            }
        }
    }

    pub fn toggle(&mut self) {
        if self.is_ready() {
            self.enabled = !self.enabled;
        }
    }

    pub fn clear(&mut self) {
        self.point_a = None;
        self.point_b = None;
        self.enabled = false;
    }

    /// If looping is active and playback has reached or passed `B`, returns `Some(A)` to seek back.
    pub fn should_wrap(&self, current_tick: Tick) -> Option<Tick> {
        if !self.enabled {
            return None;
        }
        match (self.point_a, self.point_b) {
            (Some(a), Some(b)) if b > a && current_tick >= b => Some(a),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_loop_wraps_at_b_and_swaps_reversed_endpoints() {
        let mut lp = SectionLoop::new();
        assert!(!lp.is_ready());

        lp.set_a(1920);
        lp.set_b(960); // Reversed -> auto-swaps to [960..1920] and enables
        assert_eq!(lp.point_a(), Some(960));
        assert_eq!(lp.point_b(), Some(1920));
        assert!(lp.is_enabled());

        assert_eq!(lp.should_wrap(1500), None);
        assert_eq!(lp.should_wrap(1920), Some(960));
        assert_eq!(lp.should_wrap(2100), Some(960));

        lp.toggle();
        assert_eq!(lp.should_wrap(2100), None);
    }
}