use piano_core::score::{Hand, SongProject, TrackRole};
use piano_core::types::Tick;

use crate::keyboard::{KeyboardLayout, KeyboardRange, pitch_name_short};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const fn from_rgb8(r: u8, g: u8, b: u8) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct StagePalette {
    pub background: Rgba,
    pub left_hand: Rgba,
    pub right_hand: Rgba,
    pub user_key_glow: Rgba,
    pub measure_line: Rgba,
    pub octave_line: Rgba,
}

impl Default for StagePalette {
    fn default() -> Self {
        Self {
            background: Rgba::from_rgb8(245, 245, 240),    // Crisp light parchment backdrop
            left_hand: Rgba::from_rgb8(226, 245, 58),      // High-contrast lime yellow
            right_hand: Rgba::from_rgb8(174, 180, 248),    // Periwinkle lavender
            user_key_glow: Rgba::from_rgb8(82, 214, 146),  // Emerald highlight for live user keys
            measure_line: Rgba::from_rgb8(215, 215, 206),
            octave_line: Rgba::from_rgb8(225, 225, 218),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct StageConfig {
    pub range: KeyboardRange,
    /// How many canonical quarter-note beats remain visible above the keyboard.
    pub lookahead_beats: f32,
    pub palette: StagePalette,
}

impl Default for StageConfig {
    fn default() -> Self {
        Self {
            range: KeyboardRange::COMPACT_61,
            lookahead_beats: 8.0,
            palette: StagePalette::default(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct FallingNoteRect {
    pub pitch: u8,
    pub label: &'static str,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub color: Rgba,
    pub is_active: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct MeasureLine {
    pub y: f32,
    pub is_bar_start: bool,
}

#[derive(Debug, Clone)]
pub struct StageFrame {
    pub width: f32,
    pub height: f32,
    pub keyboard: KeyboardLayout,
    pub measure_lines: Vec<MeasureLine>,
    pub octave_guide_xs: Vec<f32>,
    pub falling_notes: Vec<FallingNoteRect>,
    pub palette: StagePalette,
}

/// Builds a complete framework-agnostic render snapshot for a single frame.
pub fn build_stage_frame(
    project: &SongProject,
    current_tick: Tick,
    global_octave_shift: i8,
    width: f32,
    height: f32,
    config: &StageConfig,
) -> StageFrame {
    let keyboard = KeyboardLayout::build(config.range, width, height);
    let hit_line_y = keyboard.keyboard_top_y;
    let ppq = project.ppq.max(1) as f32;
    let visible_ticks = (config.lookahead_beats * ppq).max(1.0);
    let pixels_per_tick = hit_line_y / visible_ticks;

    let window_end_tick = current_tick.saturating_add(visible_ticks as Tick);

    // 1. Vertical octave guides at every C key
    let octave_guide_xs: Vec<f32> = keyboard
        .keys
        .iter()
        .filter(|k| k.pitch % 12 == 0)
        .map(|k| k.x)
        .collect();

    // 2. Horizontal beat and measure gridlines
    let beats_per_bar = project
        .time_signatures
        .first()
        .map(|ts| ts.numerator.max(1) as Tick)
        .unwrap_or(4);
    let ticks_per_beat = project.ppq.max(1) as Tick;
    let first_beat = current_tick / ticks_per_beat;
    let last_beat = (window_end_tick / ticks_per_beat) + 1;

    let mut measure_lines = Vec::new();
    for beat in first_beat..=last_beat {
        let tick = beat * ticks_per_beat;
        let y = hit_line_y - (tick as f32 - current_tick as f32) * pixels_per_tick;
        if y >= 0.0 && y <= hit_line_y {
            measure_lines.push(MeasureLine {
                y,
                is_bar_start: beat % beats_per_bar == 0,
            });
        }
    }

    // 3. Viewport-culled falling note blocks
    let mut falling_notes = Vec::new();
    for track in &project.tracks {
        if track.role == TrackRole::Muted {
            continue;
        }
        let semitone_shift = (track.octave_offset + global_octave_shift).saturating_mul(12);

        // Notes are sorted by start_tick: stop immediately once past the top of the screen
        for note in &track.notes {
            if note.start_tick > window_end_tick {
                break;
            }
            let end_tick = note.end_tick();
            if end_tick < current_tick {
                continue;
            }

            let Some(transposed) = note.pitch.transpose(semitone_shift) else {
                continue;
            };
            let Some(key_geom) = keyboard.key(transposed.raw()) else {
                continue;
            };

            let bottom_y = hit_line_y - (note.start_tick as f32 - current_tick as f32) * pixels_per_tick;
            let top_y = hit_line_y - (end_tick as f32 - current_tick as f32) * pixels_per_tick;

            let clamped_top = top_y.max(0.0);
            let clamped_bottom = bottom_y.min(hit_line_y);
            let rect_height = (clamped_bottom - clamped_top).max(6.0);

            let color = match note.hand {
                Hand::Left => config.palette.left_hand,
                Hand::Right => config.palette.right_hand,
                Hand::Both | Hand::Unassigned => {
                    if transposed.raw() < 60 {
                        config.palette.left_hand
                    } else {
                        config.palette.right_hand
                    }
                }
            };

            let pad = if key_geom.is_black { 1.0 } else { 2.0 };
            falling_notes.push(FallingNoteRect {
                pitch: transposed.raw(),
                label: pitch_name_short(transposed.raw()),
                x: key_geom.x + pad,
                y: clamped_top,
                width: (key_geom.width - pad * 2.0).max(4.0),
                height: rect_height,
                color,
                is_active: note.start_tick <= current_tick && end_tick >= current_tick,
            });
        }
    }

    StageFrame {
        width,
        height,
        keyboard,
        measure_lines,
        octave_guide_xs,
        falling_notes,
        palette: config.palette,
    }
}