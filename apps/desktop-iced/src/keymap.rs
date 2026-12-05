use iced::keyboard::key::{Code, Physical};
use piano_input::qwerty::PhysicalKey;

pub fn iced_physical_to_piano(physical: Physical) -> Option<PhysicalKey> {
    let Physical::Code(code) = physical else {
        return None;
    };

    match code {
        Code::KeyZ => Some(PhysicalKey::Z),
        Code::KeyS => Some(PhysicalKey::S),
        Code::KeyX => Some(PhysicalKey::X),
        Code::KeyD => Some(PhysicalKey::D),
        Code::KeyC => Some(PhysicalKey::C),
        Code::KeyV => Some(PhysicalKey::V),
        Code::KeyG => Some(PhysicalKey::G),
        Code::KeyB => Some(PhysicalKey::B),
        Code::KeyH => Some(PhysicalKey::H),
        Code::KeyN => Some(PhysicalKey::N),
        Code::KeyJ => Some(PhysicalKey::J),
        Code::KeyM => Some(PhysicalKey::M),
        Code::Comma => Some(PhysicalKey::Comma),

        Code::KeyQ => Some(PhysicalKey::Q),
        Code::Digit2 => Some(PhysicalKey::Digit2),
        Code::KeyW => Some(PhysicalKey::W),
        Code::Digit3 => Some(PhysicalKey::Digit3),
        Code::KeyE => Some(PhysicalKey::E),
        Code::KeyR => Some(PhysicalKey::R),
        Code::Digit5 => Some(PhysicalKey::Digit5),
        Code::KeyT => Some(PhysicalKey::T),
        Code::Digit6 => Some(PhysicalKey::Digit6),
        Code::KeyY => Some(PhysicalKey::Y),
        Code::Digit7 => Some(PhysicalKey::Digit7),
        Code::KeyU => Some(PhysicalKey::U),
        Code::KeyI => Some(PhysicalKey::I),
        Code::Digit9 => Some(PhysicalKey::Digit9),
        Code::KeyO => Some(PhysicalKey::O),
        Code::Digit0 => Some(PhysicalKey::Digit0),
        Code::KeyP => Some(PhysicalKey::P),

        Code::Space => Some(PhysicalKey::Space),
        Code::Minus => Some(PhysicalKey::Minus),
        Code::Equal => Some(PhysicalKey::Equal),
        _ => None,
    }
}