use serde::{Deserialize, Serialize};
use crate::types::Tick;

pub const DEFAULT_US_PER_BEAT: u32 = 500_000; // 120 BPM

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TempoEvent {
    pub tick: Tick,
    pub us_per_beat: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TempoMap {
    ppq: u16,
    events: Vec<TempoEvent>, // Invariant: non-empty, sorted by tick, first event at tick 0
}

impl TempoMap {
    pub fn new(ppq: u16, mut events: Vec<TempoEvent>) -> Self {
        assert!(ppq > 0, "PPQ must be greater than zero");
        events.sort_by_key(|e| e.tick);

        let mut deduped: Vec<TempoEvent> = Vec::with_capacity(events.len());
        for ev in events {
            if let Some(last) = deduped.last_mut()
                && last.tick == ev.tick
            {
                *last = ev; // Keep the latest tempo change at the same tick
            } else {
                deduped.push(ev);
            }
        }
        events = deduped;

        if events.first().is_none_or(|e| e.tick != 0) {
            events.insert(
                0,
                TempoEvent {
                    tick: 0,
                    us_per_beat: DEFAULT_US_PER_BEAT,
                },
            );
        }

        Self { ppq, events }
    }

    pub fn events(&self) -> &[TempoEvent] {
        &self.events
    }

    /// Converts a canonical tick position to canonical 1.0x microseconds.
    pub fn tick_to_us(&self, target_tick: Tick) -> u64 {
        let mut total_us: u128 = 0;
        let ppq = self.ppq as u128;

        for window in self.events.windows(2) {
            let curr = window[0];
            let next = window[1];
            if target_tick <= next.tick {
                let delta = (target_tick - curr.tick) as u128;
                total_us += (delta * curr.us_per_beat as u128) / ppq;
                return total_us as u64;
            }
            let span = (next.tick - curr.tick) as u128;
            total_us += (span * curr.us_per_beat as u128) / ppq;
        }

        let last = self.events.last().unwrap();
        let delta = (target_tick - last.tick) as u128;
        total_us += (delta * last.us_per_beat as u128) / ppq;
        total_us as u64
    }

    /// Converts canonical 1.0x microseconds to the corresponding tick position.
    pub fn us_to_tick(&self, target_us: u64) -> Tick {
        let mut elapsed_us: u128 = 0;
        let ppq = self.ppq as u128;
        let target = target_us as u128;

        for window in self.events.windows(2) {
            let curr = window[0];
            let next = window[1];
            let span_ticks = (next.tick - curr.tick) as u128;
            let span_us = (span_ticks * curr.us_per_beat as u128) / ppq;

            if target < elapsed_us + span_us {
                let rem_us = target - elapsed_us;
                let extra_ticks = (rem_us * ppq) / curr.us_per_beat as u128;
                return curr.tick + extra_ticks as u64;
            }
            elapsed_us += span_us;
        }

        let last = self.events.last().unwrap();
        let rem_us = target - elapsed_us;
        let extra_ticks = (rem_us * ppq) / last.us_per_beat as u128;
        last.tick + extra_ticks as u64
    }

    /// Converts a small real-time window (e.g., 30 ms chord epsilon) to ticks at a given song position.
    pub fn duration_ms_to_ticks_at(&self, tick: Tick, ms: u64) -> Tick {
        let idx = self
            .events
            .partition_point(|e| e.tick <= tick)
            .saturating_sub(1);
        let us_per_beat = self.events[idx].us_per_beat as u128;
        let us = (ms as u128) * 1_000;
        ((us * self.ppq as u128) / us_per_beat) as u64
    }
}