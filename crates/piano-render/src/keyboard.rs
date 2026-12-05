use piano_core::types::MidiPitch;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyboardRange {
    pub lowest: u8,
    pub highest: u8,
}

impl KeyboardRange {
    /// 61-key range (C2..=C7): crisp key sizing for laptop screens and QWERTY play.
    pub const COMPACT_61: Self = Self {
        lowest: 36,
        highest: 96,
    };

    /// Standard 88-key grand piano range (A0..=C8).
    pub const FULL_88: Self = Self {
        lowest: 21,
        highest: 108,
    };
}

pub fn is_black_key(pitch: u8) -> bool {
    matches!(pitch % 12, 1 | 3 | 6 | 8 | 10)
}

pub fn pitch_name_short(pitch: u8) -> &'static str {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    NAMES[(pitch % 12) as usize]
}

pub fn pitch_name_with_octave(pitch: u8) -> String {
    let octave = (pitch as i32 / 12) - 1;
    format!("{}{}", pitch_name_short(pitch), octave)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyGeometry {
    pub pitch: u8,
    pub is_black: bool,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone)]
pub struct KeyboardLayout {
    pub range: KeyboardRange,
    pub white_key_width: f32,
    pub keyboard_top_y: f32,
    pub keyboard_height: f32,
    pub keys: Vec<KeyGeometry>,
    index_by_pitch: [Option<usize>; 128],
}

impl KeyboardLayout {
    pub fn build(range: KeyboardRange, stage_width: f32, stage_height: f32) -> Self {
        let white_count = (range.lowest..=range.highest)
            .filter(|&p| !is_black_key(p))
            .count()
            .max(1);

        let keyboard_height = (stage_height * 0.24).clamp(110.0, 190.0);
        let keyboard_top_y = (stage_height - keyboard_height).max(0.0);
        let white_key_width = stage_width / white_count as f32;
        let black_key_width = white_key_width * 0.62;
        let black_key_height = keyboard_height * 0.62;

        let mut keys = Vec::with_capacity((range.highest - range.lowest + 1) as usize);
        let mut index_by_pitch = [None; 128];
        let mut white_idx: usize = 0;

        for pitch in range.lowest..=range.highest {
            let geom = if is_black_key(pitch) {
                // Black key straddles the boundary between the previous white key and the next
                let boundary_x = white_idx as f32 * white_key_width;
                KeyGeometry {
                    pitch,
                    is_black: true,
                    x: boundary_x - black_key_width * 0.5,
                    y: keyboard_top_y,
                    width: black_key_width,
                    height: black_key_height,
                }
            } else {
                let x = white_idx as f32 * white_key_width;
                white_idx += 1;
                KeyGeometry {
                    pitch,
                    is_black: false,
                    x,
                    y: keyboard_top_y,
                    width: white_key_width,
                    height: keyboard_height,
                }
            };

            let idx = keys.len();
            keys.push(geom);
            index_by_pitch[pitch as usize] = Some(idx);
        }

        Self {
            range,
            white_key_width,
            keyboard_top_y,
            keyboard_height,
            keys,
            index_by_pitch,
        }
    }

    pub fn key(&self, pitch: u8) -> Option<&KeyGeometry> {
        self.index_by_pitch
            .get(pitch as usize)
            .and_then(|opt| *opt)
            .map(|idx| &self.keys[idx])
    }

    /// Hit-tests a pointer coordinate, prioritizing black keys drawn on top of white keys.
    pub fn hit_test(&self, px: f32, py: f32) -> Option<MidiPitch> {
        if py < self.keyboard_top_y || py > self.keyboard_top_y + self.keyboard_height {
            return None;
        }
        for key in self.keys.iter().filter(|k| k.is_black) {
            if px >= key.x && px <= key.x + key.width && py >= key.y && py <= key.y + key.height {
                return MidiPitch::new(key.pitch);
            }
        }
        for key in self.keys.iter().filter(|k| !k.is_black) {
            if px >= key.x && px <= key.x + key.width && py >= key.y && py <= key.y + key.height {
                return MidiPitch::new(key.pitch);
            }
        }
        None
    }
}