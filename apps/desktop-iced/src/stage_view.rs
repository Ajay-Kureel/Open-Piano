use iced::alignment::{Horizontal, Vertical};
use iced::border::Radius;
use iced::mouse;
use iced::widget::canvas::{self, Path, Stroke};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};
use piano_core::score::SongProject;
use piano_core::types::{MidiPitch, Tick};
use piano_render::keyboard::KeyboardLayout;
use piano_render::stage::{Rgba, StageConfig, build_stage_frame};

use crate::ui_theme::StageTheme;

const MAX_PARTICLES: usize = 180;

#[derive(Debug, Clone)]
pub enum StageMessage {
    PointerKeyDown(MidiPitch),
    PointerKeyUp(MidiPitch),
}

#[derive(Debug, Clone, Copy)]
pub struct SparkParticle {
    pub pitch: u8,
    pub rel_x: f32, // Horizontal offset in pixels from key center
    pub y_up: f32,  // Distance risen above hit-line
    pub vx: f32,
    pub vy: f32,
    pub age: f32,
    pub lifetime: f32,
    pub radius: f32,
    pub color: Color,
}

/// Drives 60–120 FPS stage animations without heap churn or external RNG crates.
pub struct StageAnimState {
    pub elapsed_secs: f32,
    pub key_glow: [f32; 128],
    pub key_press: [f32; 128],
    pub key_error_flash: [f32; 128],
    pub hit_line_bloom: f32,
    pub particles: Vec<SparkParticle>,
    rng_state: u32,
}

impl Default for StageAnimState {
    fn default() -> Self {
        Self {
            elapsed_secs: 0.0,
            key_glow: [0.0; 128],
            key_press: [0.0; 128],
            key_error_flash: [0.0; 128],
            hit_line_bloom: 0.0,
            particles: Vec::with_capacity(MAX_PARTICLES),
            rng_state: 0x5EED_CAFE,
        }
    }
}

impl StageAnimState {
    fn next_rand_unit(&mut self) -> f32 {
        // Fast xorshift32 -> [0.0, 1.0)
        let mut x = self.rng_state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng_state = x;
        (x as f32) / (u32::MAX as f32)
    }

    pub fn tick(&mut self, dt_secs: f32, user_held: &[bool; 128], auto_held: &[bool; 128]) {
        let dt = dt_secs.clamp(0.0, 0.05);
        self.elapsed_secs += dt;

        let glow_decay = (-dt * 8.5).exp();
        let press_rise = 1.0 - (-dt * 32.0).exp();
        let press_fall = (-dt * 16.0).exp();
        let err_decay = (-dt * 7.5).exp();

        for i in 0..128 {
            if user_held[i] || auto_held[i] {
                self.key_glow[i] = 1.0;
                self.key_press[i] += (1.0 - self.key_press[i]) * press_rise;
            } else {
                self.key_glow[i] *= glow_decay;
                if self.key_glow[i] < 0.005 {
                    self.key_glow[i] = 0.0;
                }
                self.key_press[i] *= press_fall;
                if self.key_press[i] < 0.005 {
                    self.key_press[i] = 0.0;
                }
            }

            if self.key_error_flash[i] > 0.0 {
                self.key_error_flash[i] *= err_decay;
                if self.key_error_flash[i] < 0.01 {
                    self.key_error_flash[i] = 0.0;
                }
            }
        }

        self.hit_line_bloom *= (-dt * 9.0).exp();
        if self.hit_line_bloom < 0.005 {
            self.hit_line_bloom = 0.0;
        }

        let drag = (-dt * 2.4).exp();
        self.particles.retain_mut(|p| {
            p.age += dt;
            if p.age >= p.lifetime {
                return false;
            }
            p.rel_x += p.vx * dt;
            p.y_up += p.vy * dt;
            p.vx *= drag;
            p.vy *= drag;
            true
        });
    }

    pub fn spawn_note_burst(&mut self, pitch: u8, color: Color, count: usize) {
        self.key_glow[pitch as usize] = 1.0;
        self.hit_line_bloom = (self.hit_line_bloom + 0.35).min(1.0);

        for _ in 0..count {
            if self.particles.len() >= MAX_PARTICLES {
                self.particles.remove(0);
            }
            let rx = (self.next_rand_unit() - 0.5) * 14.0;
            let vx = (self.next_rand_unit() - 0.5) * 58.0;
            let vy = 48.0 + self.next_rand_unit() * 95.0;
            let lifetime = 0.42 + self.next_rand_unit() * 0.36;
            let radius = 1.8 + self.next_rand_unit() * 2.4;
            let y_up = 2.0 + self.next_rand_unit() * 6.0;
            self.particles.push(SparkParticle {
                pitch,
                rel_x: rx,
                y_up,
                vx,
                vy,
                age: 0.0,
                lifetime,
                radius,
                color,
            });
        }
    }

    pub fn flash_wrong_key(&mut self, pitch: u8) {
        self.key_error_flash[pitch as usize] = 1.0;
    }

    pub fn clear_effects(&mut self) {
        self.particles.clear();
        self.key_error_flash = [0.0; 128];
        self.hit_line_bloom = 0.0;
    }
}

pub struct PianoStageProgram<'a> {
    pub project: &'a SongProject,
    pub current_tick: Tick,
    pub global_octave_shift: i8,
    pub user_held: &'a [bool; 128],
    pub qwerty_base_c: u8,
    pub is_holding: bool,
    pub stage_theme: StageTheme,
    pub anim: &'a StageAnimState,
    pub config: StageConfig,
}

fn to_color(c: Rgba) -> Color {
    Color::from_rgba(c.r, c.g, c.b, c.a)
}

fn with_alpha(c: Color, alpha: f32) -> Color {
    Color::from_rgba(c.r, c.g, c.b, alpha.clamp(0.0, 1.0))
}

fn lerp_color(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color::from_rgba(
        a.r + (b.r - a.r) * t,
        a.g + (b.g - a.g) * t,
        a.b + (b.b - a.b) * t,
        a.a + (b.a - a.a) * t,
    )
}

fn brighten(c: Color, amount: f32) -> Color {
    Color::from_rgba(
        (c.r + amount).min(1.0),
        (c.g + amount).min(1.0),
        (c.b + amount).min(1.0),
        c.a,
    )
}

impl<'a> canvas::Program<StageMessage> for PianoStageProgram<'a> {
    type State = Option<MidiPitch>;

    fn update(
        &self,
        state: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<StageMessage>> {
        match event {
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let pos = cursor.position_in(bounds)?;
                let layout = KeyboardLayout::build(self.config.range, bounds.width, bounds.height);
                let pitch = layout.hit_test(pos.x, pos.y)?;
                *state = Some(pitch);
                Some(canvas::Action::publish(StageMessage::PointerKeyDown(pitch)))
            }
            canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let pitch = state.take()?;
                Some(canvas::Action::publish(StageMessage::PointerKeyUp(pitch)))
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let stage = build_stage_frame(
            self.project,
            self.current_tick,
            self.global_octave_shift,
            bounds.width,
            bounds.height,
            &self.config,
        );

        let hit_line_y = stage.keyboard.keyboard_top_y;
        let is_dark = self.stage_theme == StageTheme::Midnight;
        let wait_pulse = 0.5 + 0.5 * (self.anim.elapsed_secs * 4.8).sin();

        // Track which keys have an active note touching the hit-line (for Wait-Mode spotlight)
        let mut active_target_key = [false; 128];
        for note in &stage.falling_notes {
            if note.is_active {
                active_target_key[note.pitch as usize] = true;
            }
        }

        // 1. Stage backdrop
        frame.fill_rectangle(
            Point::ORIGIN,
            Size::new(bounds.width, hit_line_y),
            to_color(stage.palette.background),
        );

        // Subtle atmospheric vertical depth bands above the keyboard
        if is_dark {
            frame.fill_rectangle(
                Point::new(0.0, hit_line_y * 0.58),
                Size::new(bounds.width, hit_line_y * 0.42),
                Color::from_rgba(0.08, 0.12, 0.22, 0.24),
            );
            frame.fill_rectangle(
                Point::new(0.0, (hit_line_y - 54.0).max(0.0)),
                Size::new(bounds.width, 54.0_f32.min(hit_line_y)),
                Color::from_rgba(0.22, 0.45, 0.85, 0.07 + self.anim.hit_line_bloom * 0.08),
            );
        }

        // 2. Subtle dark column lanes behind black keys (gives instant spatial pitch orientation)
        let black_lane_color = if is_dark {
            Color::from_rgba(0.02, 0.03, 0.06, 0.42)
        } else {
            Color::from_rgba(0.0, 0.0, 0.0, 0.035)
        };
        for key in stage.keyboard.keys.iter().filter(|k| k.is_black) {
            frame.fill_rectangle(
                Point::new(key.x, 0.0),
                Size::new(key.width, hit_line_y),
                black_lane_color,
            );
        }

        // 3. Vertical octave guide lines (every C)
        let octave_stroke = Stroke::default()
            .with_color(to_color(stage.palette.octave_line))
            .with_width(1.0);
        for &x in &stage.octave_guide_xs {
            let line = Path::line(Point::new(x, 0.0), Point::new(x, hit_line_y));
            frame.stroke(&line, octave_stroke);
        }

        // 4. Horizontal beat & measure gridlines
        for m in &stage.measure_lines {
            let (width, alpha) = if m.is_bar_start {
                (1.4, 0.85)
            } else {
                (0.8, 0.38)
            };
            let stroke = Stroke::default()
                .with_color(with_alpha(to_color(stage.palette.measure_line), alpha))
                .with_width(width);
            let line = Path::line(Point::new(0.0, m.y), Point::new(bounds.width, m.y));
            frame.stroke(&line, stroke);
        }

        // 5. Glowing rounded falling note pills
        for note in &stage.falling_notes {
            let base = to_color(note.color);
            let radius = (note.width * 0.28).clamp(3.0, 7.0);
            let pos = Point::new(note.x, note.y);
            let size = Size::new(note.width, note.height);

            // Soft outer neon halo when active at the hit-line (or pulsing in Wait Mode)
            if note.is_active {
                let halo_expand = if self.is_holding {
                    3.0 + wait_pulse * 3.5
                } else {
                    3.0
                };
                let halo_alpha = if self.is_holding {
                    0.22 + wait_pulse * 0.24
                } else {
                    0.26
                };
                let halo_rect = Path::rounded_rectangle(
                    Point::new(note.x - halo_expand, note.y - halo_expand),
                    Size::new(note.width + halo_expand * 2.0, note.height + halo_expand * 2.0),
                    Radius::from(radius + 3.0),
                );
                frame.fill(&halo_rect, with_alpha(base, halo_alpha));
            }

            // Main rounded pill body
            let pill = Path::rounded_rectangle(pos, size, Radius::from(radius));
            let fill_color = if note.is_active {
                brighten(base, 0.14)
            } else {
                base
            };
            frame.fill(&pill, fill_color);

            // Subtle inner glossy highlight along the left/top edge
            if note.width >= 8.0 && note.height >= 10.0 {
                let sheen = Path::rounded_rectangle(
                    Point::new(note.x + 2.0, note.y + 2.0),
                    Size::new((note.width * 0.28).max(2.0), (note.height - 4.0).max(4.0)),
                    Radius::from((radius - 2.0).max(1.5)),
                );
                frame.fill(&sheen, Color::from_rgba(1.0, 1.0, 1.0, 0.24));
            }

            // Crisp border
            let border_col = if is_dark {
                with_alpha(brighten(base, 0.22), 0.72)
            } else {
                Color::from_rgba(0.14, 0.16, 0.22, 0.65)
            };
            frame.stroke(
                &pill,
                Stroke::default().with_color(border_col).with_width(1.1),
            );

            // Pitch letter inside the note pill
            if note.height >= 17.0 && note.width >= 13.0 {
                frame.fill_text(canvas::Text {
                    content: note.label.to_string(),
                    position: Point::new(note.x + note.width * 0.5, note.y + note.height - 9.5),
                    color: Color::from_rgb8(12, 16, 26),
                    size: iced::Pixels(10.5),
                    align_x: Horizontal::Center.into(),
                    align_y: Vertical::Center,
                    ..canvas::Text::default()
                });
            }
        }

        // 6. Rising spark particles above struck keys
        for p in &self.anim.particles {
            let Some(key_geom) = stage.keyboard.key(p.pitch) else {
                continue;
            };
            let life_frac = 1.0 - (p.age / p.lifetime).clamp(0.0, 1.0);
            let center = Point::new(
                key_geom.x + key_geom.width * 0.5 + p.rel_x,
                (hit_line_y - p.y_up).max(2.0),
            );
            // Soft outer glow
            frame.fill(
                &Path::circle(center, p.radius * 2.2),
                with_alpha(p.color, life_frac * 0.24),
            );
            // Bright spark core
            frame.fill(
                &Path::circle(center, p.radius * life_frac.max(0.35)),
                with_alpha(brighten(p.color, 0.30), life_frac * 0.92),
            );
        }

        // 7. Luminous hit-line laser + classic grand-piano crimson felt rail
        let laser_color = if self.is_holding {
            Color::from_rgba(0.98, 0.70, 0.16, 0.65 + wait_pulse * 0.35)
        } else if is_dark {
            Color::from_rgba(0.38, 0.76, 1.0, 0.55 + self.anim.hit_line_bloom * 0.35)
        } else {
            Color::from_rgba(0.24, 0.28, 0.38, 0.75)
        };
        frame.stroke(
            &Path::line(
                Point::new(0.0, hit_line_y - 3.0),
                Point::new(bounds.width, hit_line_y - 3.0),
            ),
            Stroke::default()
                .with_color(with_alpha(laser_color, 0.25))
                .with_width(6.0),
        );
        frame.stroke(
            &Path::line(
                Point::new(0.0, hit_line_y - 1.5),
                Point::new(bounds.width, hit_line_y - 1.5),
            ),
            Stroke::default().with_color(laser_color).with_width(2.0),
        );

        // Keyboard well background
        frame.fill_rectangle(
            Point::new(0.0, hit_line_y),
            Size::new(bounds.width, stage.keyboard.keyboard_height),
            Color::from_rgb8(14, 16, 22),
        );

        // 8. Sculpted White Piano Keys
        let white_border = Stroke::default()
            .with_color(Color::from_rgb8(36, 40, 52))
            .with_width(1.0);
        let white_bottom_radius = Radius {
            top_left: 0.0,
            top_right: 0.0,
            bottom_right: 5.0,
            bottom_left: 5.0,
        };

        for key in stage.keyboard.keys.iter().filter(|k| !k.is_black) {
            let idx = key.pitch as usize;
            let glow = self.anim.key_glow[idx];
            let press = self.anim.key_press[idx];
            let err = self.anim.key_error_flash[idx];

            let accent = if self.user_held[idx] {
                to_color(stage.palette.user_key_glow)
            } else if key.pitch < 60 {
                to_color(stage.palette.left_hand)
            } else {
                to_color(stage.palette.right_hand)
            };

            let rest_ivory = Color::from_rgb8(248, 249, 252);
            let mut fill = lerp_color(rest_ivory, accent, glow * 0.82);

            // Pulsing Wait-Mode spotlight on required keys
            if self.is_holding && active_target_key[idx] && !self.user_held[idx] {
                fill = lerp_color(fill, accent, 0.30 + wait_pulse * 0.38);
            }
            if err > 0.0 {
                fill = lerp_color(fill, Color::from_rgb8(244, 63, 94), err * 0.72);
            }

            let y_shift = press * 2.5;
            let pos = Point::new(key.x + 0.5, key.y + y_shift);
            let size = Size::new((key.width - 1.0).max(2.0), (key.height - y_shift).max(10.0));
            let key_path = Path::rounded_rectangle(pos, size, white_bottom_radius);
            frame.fill(&key_path, fill);

            // Subtle bottom lip shadow for 3D key depth (disappears as key depresses)
            let lip_height = (6.0 * (1.0 - press * 0.7)).max(1.5);
            let lip_rect = Path::rounded_rectangle(
                Point::new(pos.x, pos.y + size.height - lip_height),
                Size::new(size.width, lip_height),
                white_bottom_radius,
            );
            frame.fill(&lip_rect, Color::from_rgba(0.10, 0.14, 0.24, 0.14));

            // Top fallboard drop shadow
            frame.fill_rectangle(
                pos,
                Size::new(size.width, 7.0),
                Color::from_rgba(0.0, 0.0, 0.0, 0.16),
            );

            frame.stroke(&key_path, white_border);

            // Key labels: C4 & QWERTY anchor Z
            if key.pitch == 60 {
                frame.fill_text(canvas::Text {
                    content: "C4".to_string(),
                    position: Point::new(key.x + key.width * 0.5, key.y + key.height - 15.0),
                    color: Color::from_rgb8(76, 86, 106),
                    size: iced::Pixels(10.5),
                    align_x: Horizontal::Center.into(),
                    align_y: Vertical::Center,
                    ..canvas::Text::default()
                });
            } else if key.pitch == self.qwerty_base_c {
                frame.fill_text(canvas::Text {
                    content: "Z".to_string(),
                    position: Point::new(key.x + key.width * 0.5, key.y + key.height - 15.0),
                    color: Color::from_rgb8(16, 150, 108),
                    size: iced::Pixels(11.0),
                    align_x: Horizontal::Center.into(),
                    align_y: Vertical::Center,
                    ..canvas::Text::default()
                });
            }
        }

        // 9. Sculpted 3D Black Piano Keys (drawn on top with drop shadow & specular bar)
        let black_radius = Radius {
            top_left: 0.0,
            top_right: 0.0,
            bottom_right: 4.0,
            bottom_left: 4.0,
        };

        for key in stage.keyboard.keys.iter().filter(|k| k.is_black) {
            let idx = key.pitch as usize;
            let glow = self.anim.key_glow[idx];
            let press = self.anim.key_press[idx];
            let err = self.anim.key_error_flash[idx];

            let accent = if self.user_held[idx] {
                to_color(stage.palette.user_key_glow)
            } else if key.pitch < 60 {
                to_color(stage.palette.left_hand)
            } else {
                to_color(stage.palette.right_hand)
            };

            let y_shift = press * 2.0;
            let pos = Point::new(key.x, key.y + y_shift);
            let size = Size::new(key.width, (key.height - y_shift).max(8.0));

            // Drop shadow cast onto white keys underneath
            frame.fill(
                &Path::rounded_rectangle(
                    Point::new(pos.x + 2.0, pos.y + 3.0),
                    Size::new(size.width + 1.0, size.height + 2.0),
                    black_radius,
                ),
                Color::from_rgba(0.0, 0.0, 0.0, 0.34),
            );

            let base_ebony = Color::from_rgb8(24, 28, 38);
            let mut fill = lerp_color(base_ebony, accent, glow * 0.85);
            if self.is_holding && active_target_key[idx] && !self.user_held[idx] {
                fill = lerp_color(fill, accent, 0.35 + wait_pulse * 0.42);
            }
            if err > 0.0 {
                fill = lerp_color(fill, Color::from_rgb8(244, 63, 94), err * 0.78);
            }

            let key_path = Path::rounded_rectangle(pos, size, black_radius);
            frame.fill(&key_path, fill);

            // Subtle beveled top face highlight on resting black keys
            if size.width >= 6.0 && size.height >= 16.0 {
                let bevel = Path::rounded_rectangle(
                    Point::new(pos.x + 2.0, pos.y + 2.0),
                    Size::new((size.width - 4.0).max(2.0), (size.height - 10.0).max(4.0)),
                    Radius::from(2.0),
                );
                frame.fill(
                    &bevel,
                    Color::from_rgba(1.0, 1.0, 1.0, if glow > 0.1 { 0.22 } else { 0.07 }),
                );
            }

            let stroke_col = if glow > 0.15 {
                brighten(accent, 0.25)
            } else {
                Color::from_rgb8(10, 12, 18)
            };
            frame.stroke(
                &key_path,
                Stroke::default().with_color(stroke_col).with_width(1.1),
            );
        }

        // 10. Grand-piano deep crimson felt strip right along the top edge of the keys
        frame.fill_rectangle(
            Point::new(0.0, hit_line_y),
            Size::new(bounds.width, 3.0),
            Color::from_rgb8(122, 24, 42),
        );

        vec![frame.into_geometry()]
    }
}