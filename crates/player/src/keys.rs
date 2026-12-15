//! SDL key/modifier → Android keycode/meta-state mapping.

use sdl2::keyboard::{Keycode, Mod};

pub fn android_keycode(key: Keycode) -> Option<i32> {
    use Keycode as K;

    Some(match key {
        K::A => 29,
        K::B => 30,
        K::C => 31,
        K::D => 32,
        K::E => 33,
        K::F => 34,
        K::G => 35,
        K::H => 36,
        K::I => 37,
        K::J => 38,
        K::K => 39,
        K::L => 40,
        K::M => 41,
        K::N => 42,
        K::O => 43,
        K::P => 44,
        K::Q => 45,
        K::R => 46,
        K::S => 47,
        K::T => 48,
        K::U => 49,
        K::V => 50,
        K::W => 51,
        K::X => 52,
        K::Y => 53,
        K::Z => 54,

        K::NUM_0 => 7,
        K::NUM_1 => 8,
        K::NUM_2 => 9,
        K::NUM_3 => 10,
        K::NUM_4 => 11,
        K::NUM_5 => 12,
        K::NUM_6 => 13,
        K::NUM_7 => 14,
        K::NUM_8 => 15,
        K::NUM_9 => 16,

        K::RETURN => 66,
        K::ESCAPE => 111,
        K::BACKSPACE => 67,
        K::TAB => 61,
        K::SPACE => 62,
        K::DELETE => 112,
        K::HOME => 122,
        K::END => 123,
        K::PAGEUP => 92,
        K::PAGEDOWN => 93,
        K::LEFT => 21,
        K::RIGHT => 22,
        K::UP => 19,
        K::DOWN => 20,

        K::F1 => 131,
        K::F2 => 132,
        K::F3 => 133,
        K::F4 => 134,
        K::F5 => 135,
        K::F6 => 136,
        K::F7 => 137,
        K::F8 => 138,
        K::F9 => 139,
        K::F10 => 140,
        K::F11 => 141,
        K::F12 => 142,

        K::LCTRL => 113,
        K::RCTRL => 114,
        K::LSHIFT => 59,
        K::RSHIFT => 60,
        K::LALT => 57,
        K::RALT => 58,
        K::LGUI => 117,
        K::RGUI => 118,
        K::CAPSLOCK => 115,

        K::MINUS => 69,
        K::EQUALS => 70,
        K::LEFTBRACKET => 71,
        K::RIGHTBRACKET => 72,
        K::BACKSLASH => 73,
        K::SEMICOLON => 74,
        K::QUOTE => 75,
        K::COMMA => 55,
        K::PERIOD => 56,
        K::SLASH => 76,
        K::BACKQUOTE => 68,

        _ => return None,
    })
}

/// Android `KeyEvent.META_*` flags.
pub fn android_meta(modifiers: Mod) -> i32 {
    const META_SHIFT_ON: i32 = 0x01;
    const META_ALT_ON: i32 = 0x02;
    const META_CTRL_ON: i32 = 0x1000;
    const META_META_ON: i32 = 0x10000;

    let mut meta = 0;
    if modifiers.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD) {
        meta |= META_SHIFT_ON;
    }
    if modifiers.intersects(Mod::LALTMOD | Mod::RALTMOD) {
        meta |= META_ALT_ON;
    }
    if modifiers.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD) {
        meta |= META_CTRL_ON;
    }
    if modifiers.intersects(Mod::LGUIMOD | Mod::RGUIMOD) {
        meta |= META_META_ON;
    }
    meta
}
