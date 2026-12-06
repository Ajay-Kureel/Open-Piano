use iced::border::Radius;
use iced::widget::{button, container, text_input};
use iced::{Background, Border, Color, Shadow, Theme, Vector};
use piano_core::score::TrackRole;
use piano_render::stage::{Rgba, StagePalette};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageTheme {
    Midnight,
    Ivory,
}

impl StageTheme {
    pub fn toggle(self) -> Self {
        match self {
            Self::Midnight => Self::Ivory,
            Self::Ivory => Self::Midnight,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Midnight => "Midnight",
            Self::Ivory => "Ivory",
        }
    }

    pub fn iced_theme(self) -> Theme {
        match self {
            Self::Midnight => Theme::TokyoNight,
            Self::Ivory => Theme::Light,
        }
    }

    pub fn stage_palette(self) -> StagePalette {
        match self {
            Self::Midnight => StagePalette {
                background: Rgba::from_rgb8(11, 15, 26),     // Deep midnight studio
                left_hand: Rgba::from_rgb8(245, 185, 66),   // Warm studio gold (Left Hand)
                right_hand: Rgba::from_rgb8(76, 195, 255),  // Luminous sky cyan (Right Hand)
                user_key_glow: Rgba::from_rgb8(52, 211, 153), // Emerald glow for live user keys
                measure_line: Rgba::from_rgb8(34, 45, 70),
                octave_line: Rgba::from_rgb8(26, 35, 56),
            },
            Self::Ivory => StagePalette {
                background: Rgba::from_rgb8(244, 243, 238),
                left_hand: Rgba::from_rgb8(216, 232, 48),
                right_hand: Rgba::from_rgb8(136, 146, 250),
                user_key_glow: Rgba::from_rgb8(16, 185, 129),
                measure_line: Rgba::from_rgb8(212, 212, 204),
                octave_line: Rgba::from_rgb8(224, 224, 216),
            },
        }
    }
}

// Core studio accent tokens
pub const BG_HEADER: Color = Color::from_rgb(0.055, 0.075, 0.125);
pub const BG_TIMELINE: Color = Color::from_rgb(0.039, 0.055, 0.094);
pub const BG_STATUS: Color = Color::from_rgb(0.047, 0.067, 0.114);
pub const BG_CARD: Color = Color::from_rgb(0.075, 0.102, 0.169);
pub const BG_PILL_TRAY: Color = Color::from_rgb(0.035, 0.047, 0.082);
pub const BG_CONTROL: Color = Color::from_rgb(0.110, 0.145, 0.227);
pub const BG_CONTROL_HOVER: Color = Color::from_rgb(0.153, 0.200, 0.306);

pub const BORDER_SUBTLE: Color = Color::from_rgb(0.145, 0.192, 0.294);
pub const BORDER_GLOW: Color = Color::from_rgb(0.243, 0.322, 0.490);

pub const TEXT_PRIMARY: Color = Color::from_rgb(0.937, 0.953, 0.996);
pub const TEXT_MUTED: Color = Color::from_rgb(0.580, 0.639, 0.757);

pub const ACCENT_INDIGO: Color = Color::from_rgb(0.388, 0.400, 0.945);
pub const ACCENT_INDIGO_HOVER: Color = Color::from_rgb(0.478, 0.490, 0.980);
pub const ACCENT_EMERALD: Color = Color::from_rgb(0.063, 0.725, 0.506);
pub const ACCENT_EMERALD_HOVER: Color = Color::from_rgb(0.133, 0.808, 0.584);
pub const ACCENT_AMBER: Color = Color::from_rgb(0.961, 0.620, 0.043);
pub const ACCENT_CYAN: Color = Color::from_rgb(0.220, 0.741, 0.973);
pub const ACCENT_DANGER: Color = Color::from_rgb(0.882, 0.239, 0.349);
pub const ACCENT_DANGER_HOVER: Color = Color::from_rgb(0.957, 0.314, 0.420);

pub fn header_bar(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_HEADER)),
        text_color: Some(TEXT_PRIMARY),
        border: Border {
            color: BORDER_SUBTLE,
            width: 1.0,
            radius: Radius::from(0.0),
        },
        ..Default::default()
    }
}

pub fn timeline_bar(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_TIMELINE)),
        text_color: Some(TEXT_MUTED),
        border: Border {
            color: BORDER_SUBTLE,
            width: 1.0,
            radius: Radius::from(0.0),
        },
        ..Default::default()
    }
}

pub fn status_bar(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_STATUS)),
        text_color: Some(TEXT_MUTED),
        border: Border {
            color: BORDER_SUBTLE,
            width: 1.0,
            radius: Radius::from(0.0),
        },
        ..Default::default()
    }
}

pub fn drawer_card(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_CARD)),
        text_color: Some(TEXT_PRIMARY),
        border: Border {
            color: BORDER_GLOW,
            width: 1.0,
            radius: Radius::from(10.0),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.45),
            offset: Vector::new(0.0, 6.0),
            blur_radius: 18.0,
        },
        ..Default::default()
    }
}

pub fn pill_tray(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_PILL_TRAY)),
        border: Border {
            color: BORDER_SUBTLE,
            width: 1.0,
            radius: Radius::from(8.0),
        },
        ..Default::default()
    }
}

pub fn badge_pill(accent: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(Color::from_rgba(
            accent.r, accent.g, accent.b, 0.16,
        ))),
        text_color: Some(Color::from_rgb(
            (accent.r + 0.35).min(1.0),
            (accent.g + 0.35).min(1.0),
            (accent.b + 0.35).min(1.0),
        )),
        border: Border {
            color: Color::from_rgba(accent.r, accent.g, accent.b, 0.45),
            width: 1.0,
            radius: Radius::from(999.0),
        },
        ..Default::default()
    }
}

pub fn progress_track(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(BG_PILL_TRAY)),
        border: Border {
            color: BORDER_SUBTLE,
            width: 1.0,
            radius: Radius::from(999.0),
        },
        ..Default::default()
    }
}

pub fn progress_fill(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(ACCENT_CYAN)),
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: Radius::from(999.0),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.220, 0.741, 0.973, 0.45),
            offset: Vector::new(0.0, 0.0),
            blur_radius: 8.0,
        },
        ..Default::default()
    }
}

pub fn play_btn(is_playing: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let (base, hover, glow) = if is_playing {
            (
                ACCENT_AMBER,
                Color::from_rgb(0.985, 0.710, 0.180),
                Color::from_rgba(0.961, 0.620, 0.043, 0.38),
            )
        } else {
            (
                ACCENT_EMERALD,
                ACCENT_EMERALD_HOVER,
                Color::from_rgba(0.063, 0.725, 0.506, 0.40),
            )
        };

        let bg = match status {
            button::Status::Hovered => hover,
            button::Status::Pressed => Color::from_rgb(base.r * 0.85, base.g * 0.85, base.b * 0.85),
            _ => base,
        };

        button::Style {
            background: Some(Background::Color(bg)),
            text_color: Color::from_rgb(0.04, 0.06, 0.10),
            border: Border {
                color: Color::from_rgba(1.0, 1.0, 1.0, 0.18),
                width: 1.0,
                radius: Radius::from(8.0),
            },
            shadow: Shadow {
                color: glow,
                offset: Vector::new(0.0, 2.0),
                blur_radius: 10.0,
            },
            ..Default::default()
        }
    }
}

pub fn segment_btn(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let bg = if active {
            match status {
                button::Status::Hovered => ACCENT_INDIGO_HOVER,
                _ => ACCENT_INDIGO,
            }
        } else {
            match status {
                button::Status::Hovered => BG_CONTROL,
                button::Status::Pressed => BG_CONTROL_HOVER,
                _ => Color::TRANSPARENT,
            }
        };

        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if active { TEXT_PRIMARY } else { TEXT_MUTED },
            border: Border {
                color: if active {
                    Color::from_rgba(1.0, 1.0, 1.0, 0.14)
                } else {
                    Color::TRANSPARENT
                },
                width: if active { 1.0 } else { 0.0 },
                radius: Radius::from(6.0),
            },
            shadow: if active {
                Shadow {
                    color: Color::from_rgba(0.388, 0.400, 0.945, 0.35),
                    offset: Vector::new(0.0, 2.0),
                    blur_radius: 8.0,
                }
            } else {
                Shadow::default()
            },
            ..Default::default()
        }
    }
}

pub fn tool_btn(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let (bg, border_color, txt) = if active {
            (
                Color::from_rgba(0.388, 0.400, 0.945, 0.25),
                ACCENT_INDIGO,
                TEXT_PRIMARY,
            )
        } else {
            match status {
                button::Status::Hovered => (BG_CONTROL_HOVER, BORDER_GLOW, TEXT_PRIMARY),
                button::Status::Pressed => (BG_CONTROL, ACCENT_INDIGO, TEXT_PRIMARY),
                button::Status::Disabled => (
                    Color::from_rgba(0.11, 0.145, 0.227, 0.45),
                    Color::from_rgba(0.145, 0.192, 0.294, 0.45),
                    Color::from_rgba(0.58, 0.64, 0.76, 0.45),
                ),
                button::Status::Active => (BG_CONTROL, BORDER_SUBTLE, TEXT_PRIMARY),
            }
        };

        button::Style {
            background: Some(Background::Color(bg)),
            text_color: txt,
            border: Border {
                color: border_color,
                width: 1.0,
                radius: Radius::from(7.0),
            },
            ..Default::default()
        }
    }
}

pub fn primary_action_btn(_theme: &Theme, status: button::Status) -> button::Style {
    let bg = match status {
        button::Status::Hovered => ACCENT_INDIGO_HOVER,
        button::Status::Pressed => Color::from_rgb(0.31, 0.32, 0.80),
        button::Status::Disabled => Color::from_rgba(0.388, 0.400, 0.945, 0.35),
        button::Status::Active => ACCENT_INDIGO,
    };

    button::Style {
        background: Some(Background::Color(bg)),
        text_color: TEXT_PRIMARY,
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, 0.16),
            width: 1.0,
            radius: Radius::from(7.0),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.388, 0.400, 0.945, 0.30),
            offset: Vector::new(0.0, 2.0),
            blur_radius: 8.0,
        },
        ..Default::default()
    }
}

pub fn danger_btn(_theme: &Theme, status: button::Status) -> button::Style {
    let bg = match status {
        button::Status::Hovered => ACCENT_DANGER_HOVER,
        button::Status::Pressed => Color::from_rgb(0.72, 0.16, 0.26),
        _ => Color::from_rgba(ACCENT_DANGER.r, ACCENT_DANGER.g, ACCENT_DANGER.b, 0.22),
    };
    let text_color = match status {
        button::Status::Hovered | button::Status::Pressed => TEXT_PRIMARY,
        _ => Color::from_rgb(0.99, 0.64, 0.69),
    };

    button::Style {
        background: Some(Background::Color(bg)),
        text_color,
        border: Border {
            color: Color::from_rgba(ACCENT_DANGER.r, ACCENT_DANGER.g, ACCENT_DANGER.b, 0.55),
            width: 1.0,
            radius: Radius::from(7.0),
        },
        ..Default::default()
    }
}

pub fn track_role_btn(role: TrackRole) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let accent = match role {
            TrackRole::UserPractice => ACCENT_CYAN,
            TrackRole::AutoPlay => ACCENT_AMBER,
            TrackRole::Muted => ACCENT_DANGER,
        };
        let alpha = match status {
            button::Status::Hovered => 0.30,
            _ => 0.16,
        };
        button::Style {
            background: Some(Background::Color(Color::from_rgba(
                accent.r, accent.g, accent.b, alpha,
            ))),
            text_color: Color::from_rgb(
                (accent.r + 0.32).min(1.0),
                (accent.g + 0.32).min(1.0),
                (accent.b + 0.32).min(1.0),
            ),
            border: Border {
                color: Color::from_rgba(accent.r, accent.g, accent.b, 0.55),
                width: 1.0,
                radius: Radius::from(999.0),
            },
            ..Default::default()
        }
    }
}

pub fn studio_text_input(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let mut style = text_input::default(theme, status);
    style.background = Background::Color(BG_PILL_TRAY);
    style.value = TEXT_PRIMARY;
    style.placeholder = TEXT_MUTED;
    style.selection = Color::from_rgba(0.388, 0.400, 0.945, 0.45);
    style.border = Border {
        color: match status {
            text_input::Status::Focused { .. } => ACCENT_INDIGO,
            text_input::Status::Hovered => BORDER_GLOW,
            _ => BORDER_SUBTLE,
        },
        width: 1.0,
        radius: Radius::from(7.0),
    };
    style
}