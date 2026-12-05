use iced::alignment::{Horizontal, Vertical};
use iced::mouse;
use iced::widget::canvas::{self, Path, Stroke};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};
use piano_core::score::SongProject;
use piano_core::types::{MidiPitch, Tick};
use piano_render::keyboard::KeyboardLayout;
use piano_render::stage::{Rgba, StageConfig, build_stage_frame};

#[derive(Debug, Clone)]
pub enum StageMessage {
    PointerKeyDown(MidiPitch),
    PointerKeyUp(MidiPitch),
}

pub struct PianoStageProgram<'a> {
    pub project: &'a SongProject,
    pub current_tick: Tick,
    pub global_octave_shift: i8,
    pub user_held: &'a [bool; 128],
    pub auto_held: &'a [bool; 128],
    pub qwerty_base_c: u8,
    pub config: StageConfig,
}

fn to_color(c: Rgba) -> Color {
    Color::from_rgba(c.r, c.g, c.b, c.a)
}

impl<'a> canvas::Program<StageMessage> for PianoStageProgram<'a> {
    type State = Option<MidiPitch>; // Tracks currently mouse-pressed key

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

        // 1. Background
        frame.fill_rectangle(
            Point::ORIGIN,
            bounds.size(),
            to_color(stage.palette.background),
        );

        // 2. Vertical octave guide lines
        let octave_stroke = Stroke::default()
            .with_color(to_color(stage.palette.octave_line))
            .with_width(1.0);
        for &x in &stage.octave_guide_xs {
            let line = Path::line(Point::new(x, 0.0), Point::new(x, hit_line_y));
            frame.stroke(&line, octave_stroke);
        }

        // 3. Horizontal beat & measure lines
        for m in &stage.measure_lines {
            let width = if m.is_bar_start { 1.5 } else { 0.8 };
            let stroke = Stroke::default()
                .with_color(to_color(stage.palette.measure_line))
                .with_width(width);
            let line = Path::line(Point::new(0.0, m.y), Point::new(bounds.width, m.y));
            frame.stroke(&line, stroke);
        }

        // 4. Falling note blocks + note name labels
        let note_border = Stroke::default()
            .with_color(Color::from_rgb8(45, 45, 52))
            .with_width(1.2);
        for note in &stage.falling_notes {
            let pos = Point::new(note.x, note.y);
            let size = Size::new(note.width, note.height);
            frame.fill_rectangle(pos, size, to_color(note.color));
            frame.stroke(&Path::rectangle(pos, size), note_border);

            if note.height >= 16.0 && note.width >= 12.0 {
                frame.fill_text(canvas::Text {
                    content: note.label.to_string(),
                    position: Point::new(note.x + note.width * 0.5, note.y + note.height - 9.0),
                    color: Color::from_rgb8(24, 24, 30),
                    size: iced::Pixels(11.0),
                    align_x: Horizontal::Center.into(),
                    align_y: Vertical::Center,
                    ..canvas::Text::default()
                });
            }
        }

        // 5. Hit-line divider right above the piano keys
        frame.stroke(
            &Path::line(Point::new(0.0, hit_line_y), Point::new(bounds.width, hit_line_y)),
            Stroke::default()
                .with_color(Color::from_rgb8(40, 40, 48))
                .with_width(2.0),
        );

        // 6. White piano keys (drawn first)
        let key_border = Stroke::default()
            .with_color(Color::from_rgb8(50, 50, 58))
            .with_width(1.0);
        for key in stage.keyboard.keys.iter().filter(|k| !k.is_black) {
            let fill = if self.user_held[key.pitch as usize] {
                to_color(stage.palette.user_key_glow)
            } else if self.auto_held[key.pitch as usize] {
                if key.pitch < 60 {
                    to_color(stage.palette.left_hand)
                } else {
                    to_color(stage.palette.right_hand)
                }
            } else {
                Color::WHITE
            };

            let pos = Point::new(key.x, key.y);
            let size = Size::new(key.width, key.height);
            frame.fill_rectangle(pos, size, fill);
            frame.stroke(&Path::rectangle(pos, size), key_border);

            // Label Middle C (C4) and QWERTY anchor C
            if key.pitch == 60 {
                frame.fill_text(canvas::Text {
                    content: "C4".to_string(),
                    position: Point::new(key.x + key.width * 0.5, key.y + key.height - 14.0),
                    color: Color::from_rgb8(110, 110, 120),
                    size: iced::Pixels(11.0),
                    align_x: Horizontal::Center.into(),
                    align_y: Vertical::Center,
                    ..canvas::Text::default()
                });
            } else if key.pitch == self.qwerty_base_c {
                frame.fill_text(canvas::Text {
                    content: "Z".to_string(),
                    position: Point::new(key.x + key.width * 0.5, key.y + key.height - 14.0),
                    color: Color::from_rgb8(30, 130, 90),
                    size: iced::Pixels(11.0),
                    align_x: Horizontal::Center.into(),
                    align_y: Vertical::Center,
                    ..canvas::Text::default()
                });
            }
        }

        // 7. Black piano keys (drawn on top)
        for key in stage.keyboard.keys.iter().filter(|k| k.is_black) {
            let fill = if self.user_held[key.pitch as usize] {
                to_color(stage.palette.user_key_glow)
            } else if self.auto_held[key.pitch as usize] {
                if key.pitch < 60 {
                    to_color(stage.palette.left_hand)
                } else {
                    to_color(stage.palette.right_hand)
                }
            } else {
                Color::from_rgb8(26, 26, 32)
            };

            let pos = Point::new(key.x, key.y);
            let size = Size::new(key.width, key.height);
            frame.fill_rectangle(pos, size, fill);
            frame.stroke(&Path::rectangle(pos, size), key_border);
        }

        vec![frame.into_geometry()]
    }
}