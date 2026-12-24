// SPDX-License-Identifier: GPL-3.0-only
//! Win32 input-mode (CSI ? 9001 h) key mapping and record encoding.

use winit::keyboard::{Key as WinitKey, KeyCode, NamedKey, PhysicalKey};

use crate::input::{
    KeyEventType, Modifiers, WIN32_ENHANCED_KEY, WIN32_LEFT_ALT, WIN32_LEFT_CTRL, WIN32_RIGHT_ALT,
    WIN32_RIGHT_CTRL, WIN32_SHIFT, Win32KeyEvent, ctrl_char,
};

/// Map winit's hardware identity onto the Win32 fields ConPTY transports.
///
/// Winit intentionally exposes USB-position-like [`KeyCode`] values rather
/// than native `VK_*` values. This table reconstructs the standard Win32 VK and
/// set-1 scan identities for the keys OdyTTY accepts. The logical keys supply
/// the layout-resolved virtual key and UTF-16 code unit; the physical key
/// supplies the scan code, so non-US layouts retain both pieces of information.
pub(in crate::native) fn map_win32_key_event(
    physical: PhysicalKey,
    logical: &WinitKey,
    base_logical: &WinitKey,
    mods: Modifiers,
    event_type: KeyEventType,
) -> Option<Win32KeyEvent> {
    let PhysicalKey::Code(code) = physical else {
        return None;
    };
    let (physical_virtual_key, scan_code, enhanced) = win32_vk_scan(code)?;
    // Windows VK identities follow the active keyboard layout while scan codes
    // follow the hardware position. Winit exposes those halves separately:
    // key_without_modifiers is the layout-resolved base identity and KeyCode is
    // the physical key. Fall back to the physical VK for named/non-ASCII keys.
    // Keypad keys retain their distinct VK_NUMPAD*/VK_DIVIDE identity even
    // when winit exposes their logical value as the corresponding digit or
    // punctuation character. Other keys remain layout-resolved.
    let virtual_key = if is_win32_keypad_key(code) {
        physical_virtual_key
    } else {
        win32_virtual_key_from_logical(base_logical).unwrap_or(physical_virtual_key)
    };
    let mut control_key_state = win32_control_state(mods);
    if enhanced {
        control_key_state |= WIN32_ENHANCED_KEY;
    }

    // ModifiersChanged can trail KeyboardInput. Make the modifier's own record
    // self-consistent from its physical identity instead of depending on that
    // event ordering. Aggregate winit state cannot identify the side for other
    // held modifiers, so those deliberately use the left-hand Win32 bit.
    let key_down = event_type != KeyEventType::Release;
    match code {
        KeyCode::ControlLeft => set_control_bit(&mut control_key_state, WIN32_LEFT_CTRL, key_down),
        KeyCode::ControlRight => {
            control_key_state &= !WIN32_LEFT_CTRL;
            set_control_bit(&mut control_key_state, WIN32_RIGHT_CTRL, key_down);
        }
        KeyCode::AltLeft => set_control_bit(&mut control_key_state, WIN32_LEFT_ALT, key_down),
        KeyCode::AltRight => {
            control_key_state &= !WIN32_LEFT_ALT;
            set_control_bit(&mut control_key_state, WIN32_RIGHT_ALT, key_down);
        }
        KeyCode::ShiftLeft | KeyCode::ShiftRight => {
            set_control_bit(&mut control_key_state, WIN32_SHIFT, key_down);
        }
        _ => {}
    }

    Some(Win32KeyEvent {
        virtual_key,
        scan_code,
        unicode_char: win32_unicode_char(logical, mods),
        control_key_state,
    })
}

/// Encode one key event as Win32 input-mode records. A key-down or repeat
/// carries produced text (`generated_text`, which after an uncombinable dead
/// key holds both characters while the logical key holds one), falling back to
/// the logical text. Unicode packet characters (`VK_PACKET`, no hardware
/// scancode) pair each character's key-down(s) with matching key-up(s), keeping
/// surrogate-pair halves adjacent. Ordinary multi-unit keys separate identical
/// adjacent UTF-16 units with one key-up so conhost does not coalesce them into
/// `wRepeatCount=2`, without adding an extra trailing key-up (the real release
/// event still sends one). A release carries one record and a Ctrl chord keeps
/// its single control-code record.
pub(in crate::native) fn encode_win32_key_records(
    physical: PhysicalKey,
    logical: &WinitKey,
    base_logical: &WinitKey,
    mods: Modifiers,
    event_type: KeyEventType,
    generated_text: Option<&str>,
) -> Vec<u8> {
    let (event, is_packet) =
        match map_win32_key_event(physical, logical, base_logical, mods, event_type) {
            Some(event) => (event, false),
            None => match (event_type, logical) {
                (KeyEventType::Release, _) => return Vec::new(),
                (_, WinitKey::Character(text)) if !text.is_empty() => (
                    Win32KeyEvent {
                        virtual_key: 0,
                        scan_code: 0,
                        unicode_char: 0,
                        control_key_state: win32_control_state(mods),
                    },
                    true,
                ),
                _ => return Vec::new(),
            },
        };
    if !is_packet && (event_type == KeyEventType::Release || mods.ctrl) {
        return crate::input::encode_win32_key_event(event, event_type);
    }
    // Produced text is used only for text keys and only when it is printable;
    // named keys and control translations keep the mapped Unicode unit.
    let produced = generated_text
        .filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
        .filter(|_| {
            matches!(
                logical,
                WinitKey::Character(_) | WinitKey::Named(NamedKey::Space)
            )
        });
    let text = match (produced, logical) {
        (Some(text), _) => text,
        (None, WinitKey::Character(text)) => text.as_str(),
        (None, _) => "",
    };
    let mut bytes = Vec::new();
    let emit = |out: &mut Vec<u8>, unit: u16, kind: KeyEventType| {
        let record = Win32KeyEvent {
            unicode_char: unit,
            ..event
        };
        out.extend(crate::input::encode_win32_key_event(record, kind));
    };
    if is_packet {
        for ch in text.chars() {
            let mut buf = [0u16; 2];
            let units = ch.encode_utf16(&mut buf);
            for &unit in units.iter() {
                emit(&mut bytes, unit, event_type);
            }
            for &unit in units.iter() {
                emit(&mut bytes, unit, KeyEventType::Release);
            }
        }
        return bytes;
    }
    let mut prev_unit: Option<u16> = None;
    for unit in text.encode_utf16() {
        if prev_unit == Some(unit) {
            emit(&mut bytes, unit, KeyEventType::Release);
        }
        emit(&mut bytes, unit, event_type);
        prev_unit = Some(unit);
    }
    if bytes.is_empty() {
        bytes.extend(crate::input::encode_win32_key_event(event, event_type));
    }
    bytes
}

fn win32_virtual_key_from_logical(logical: &WinitKey) -> Option<u16> {
    let WinitKey::Character(text) = logical else {
        return None;
    };
    let ch = text.chars().next()?;
    match ch.to_ascii_lowercase() {
        'a'..='z' => u16::try_from(u32::from(ch.to_ascii_uppercase())).ok(),
        '0'..='9' => u16::try_from(u32::from(ch)).ok(),
        ';' => Some(0xba),
        '=' => Some(0xbb),
        ',' => Some(0xbc),
        '-' => Some(0xbd),
        '.' => Some(0xbe),
        '/' => Some(0xbf),
        '`' => Some(0xc0),
        '[' => Some(0xdb),
        '\\' => Some(0xdc),
        ']' => Some(0xdd),
        '\'' => Some(0xde),
        _ => None,
    }
}

fn win32_control_state(mods: Modifiers) -> u16 {
    (if mods.ctrl { WIN32_LEFT_CTRL } else { 0 })
        | (if mods.alt { WIN32_LEFT_ALT } else { 0 })
        | (if mods.shift { WIN32_SHIFT } else { 0 })
}

fn set_control_bit(state: &mut u16, bit: u16, set: bool) {
    if set {
        *state |= bit;
    } else {
        *state &= !bit;
    }
}

fn is_win32_keypad_key(code: KeyCode) -> bool {
    matches!(
        code,
        KeyCode::Numpad0
            | KeyCode::Numpad1
            | KeyCode::Numpad2
            | KeyCode::Numpad3
            | KeyCode::Numpad4
            | KeyCode::Numpad5
            | KeyCode::Numpad6
            | KeyCode::Numpad7
            | KeyCode::Numpad8
            | KeyCode::Numpad9
            | KeyCode::NumpadDecimal
            | KeyCode::NumpadAdd
            | KeyCode::NumpadSubtract
            | KeyCode::NumpadMultiply
            | KeyCode::NumpadDivide
            | KeyCode::NumpadEnter
    )
}

fn win32_unicode_char(logical: &WinitKey, mods: Modifiers) -> u16 {
    match logical {
        WinitKey::Character(text) => {
            let Some(ch) = text.chars().next() else {
                return 0;
            };
            if mods.ctrl {
                ctrl_char(ch).map_or(0, u16::from)
            } else {
                text.encode_utf16().next().unwrap_or(0)
            }
        }
        WinitKey::Named(NamedKey::Backspace) => 0x08,
        WinitKey::Named(NamedKey::Tab) => 0x09,
        WinitKey::Named(NamedKey::Enter) => 0x0d,
        WinitKey::Named(NamedKey::Escape) => 0x1b,
        WinitKey::Named(NamedKey::Space) if mods.ctrl => 0,
        WinitKey::Named(NamedKey::Space) => 0x20,
        _ => 0,
    }
}

#[allow(clippy::too_many_lines)]
fn win32_vk_scan(code: KeyCode) -> Option<(u16, u16, bool)> {
    Some(match code {
        KeyCode::Escape => (0x1b, 0x01, false),
        KeyCode::Digit1 => (0x31, 0x02, false),
        KeyCode::Digit2 => (0x32, 0x03, false),
        KeyCode::Digit3 => (0x33, 0x04, false),
        KeyCode::Digit4 => (0x34, 0x05, false),
        KeyCode::Digit5 => (0x35, 0x06, false),
        KeyCode::Digit6 => (0x36, 0x07, false),
        KeyCode::Digit7 => (0x37, 0x08, false),
        KeyCode::Digit8 => (0x38, 0x09, false),
        KeyCode::Digit9 => (0x39, 0x0a, false),
        KeyCode::Digit0 => (0x30, 0x0b, false),
        KeyCode::Minus => (0xbd, 0x0c, false),
        KeyCode::Equal => (0xbb, 0x0d, false),
        KeyCode::Backspace => (0x08, 0x0e, false),
        KeyCode::Tab => (0x09, 0x0f, false),
        KeyCode::KeyQ => (0x51, 0x10, false),
        KeyCode::KeyW => (0x57, 0x11, false),
        KeyCode::KeyE => (0x45, 0x12, false),
        KeyCode::KeyR => (0x52, 0x13, false),
        KeyCode::KeyT => (0x54, 0x14, false),
        KeyCode::KeyY => (0x59, 0x15, false),
        KeyCode::KeyU => (0x55, 0x16, false),
        KeyCode::KeyI => (0x49, 0x17, false),
        KeyCode::KeyO => (0x4f, 0x18, false),
        KeyCode::KeyP => (0x50, 0x19, false),
        KeyCode::BracketLeft => (0xdb, 0x1a, false),
        KeyCode::BracketRight => (0xdd, 0x1b, false),
        KeyCode::Enter => (0x0d, 0x1c, false),
        KeyCode::ControlLeft => (0x11, 0x1d, false),
        KeyCode::KeyA => (0x41, 0x1e, false),
        KeyCode::KeyS => (0x53, 0x1f, false),
        KeyCode::KeyD => (0x44, 0x20, false),
        KeyCode::KeyF => (0x46, 0x21, false),
        KeyCode::KeyG => (0x47, 0x22, false),
        KeyCode::KeyH => (0x48, 0x23, false),
        KeyCode::KeyJ => (0x4a, 0x24, false),
        KeyCode::KeyK => (0x4b, 0x25, false),
        KeyCode::KeyL => (0x4c, 0x26, false),
        KeyCode::Semicolon => (0xba, 0x27, false),
        KeyCode::Quote => (0xde, 0x28, false),
        KeyCode::Backquote => (0xc0, 0x29, false),
        KeyCode::ShiftLeft => (0x10, 0x2a, false),
        KeyCode::Backslash | KeyCode::IntlBackslash => (0xdc, 0x2b, false),
        KeyCode::KeyZ => (0x5a, 0x2c, false),
        KeyCode::KeyX => (0x58, 0x2d, false),
        KeyCode::KeyC => (0x43, 0x2e, false),
        KeyCode::KeyV => (0x56, 0x2f, false),
        KeyCode::KeyB => (0x42, 0x30, false),
        KeyCode::KeyN => (0x4e, 0x31, false),
        KeyCode::KeyM => (0x4d, 0x32, false),
        KeyCode::Comma => (0xbc, 0x33, false),
        KeyCode::Period => (0xbe, 0x34, false),
        KeyCode::Slash => (0xbf, 0x35, false),
        KeyCode::ShiftRight => (0x10, 0x36, false),
        KeyCode::NumpadMultiply => (0x6a, 0x37, false),
        KeyCode::AltLeft => (0x12, 0x38, false),
        KeyCode::Space => (0x20, 0x39, false),
        KeyCode::CapsLock => (0x14, 0x3a, false),
        KeyCode::F1 => (0x70, 0x3b, false),
        KeyCode::F2 => (0x71, 0x3c, false),
        KeyCode::F3 => (0x72, 0x3d, false),
        KeyCode::F4 => (0x73, 0x3e, false),
        KeyCode::F5 => (0x74, 0x3f, false),
        KeyCode::F6 => (0x75, 0x40, false),
        KeyCode::F7 => (0x76, 0x41, false),
        KeyCode::F8 => (0x77, 0x42, false),
        KeyCode::F9 => (0x78, 0x43, false),
        KeyCode::F10 => (0x79, 0x44, false),
        KeyCode::NumLock => (0x90, 0x45, true),
        KeyCode::ScrollLock => (0x91, 0x46, false),
        KeyCode::Numpad7 => (0x67, 0x47, false),
        KeyCode::Numpad8 => (0x68, 0x48, false),
        KeyCode::Numpad9 => (0x69, 0x49, false),
        KeyCode::NumpadSubtract => (0x6d, 0x4a, false),
        KeyCode::Numpad4 => (0x64, 0x4b, false),
        KeyCode::Numpad5 => (0x65, 0x4c, false),
        KeyCode::Numpad6 => (0x66, 0x4d, false),
        KeyCode::NumpadAdd => (0x6b, 0x4e, false),
        KeyCode::Numpad1 => (0x61, 0x4f, false),
        KeyCode::Numpad2 => (0x62, 0x50, false),
        KeyCode::Numpad3 => (0x63, 0x51, false),
        KeyCode::Numpad0 => (0x60, 0x52, false),
        KeyCode::NumpadDecimal => (0x6e, 0x53, false),
        KeyCode::F11 => (0x7a, 0x57, false),
        KeyCode::F12 => (0x7b, 0x58, false),
        KeyCode::NumpadEnter => (0x0d, 0x1c, true),
        KeyCode::ControlRight => (0x11, 0x1d, true),
        KeyCode::NumpadDivide => (0x6f, 0x35, true),
        KeyCode::AltRight => (0x12, 0x38, true),
        KeyCode::Home => (0x24, 0x47, true),
        KeyCode::ArrowUp => (0x26, 0x48, true),
        KeyCode::PageUp => (0x21, 0x49, true),
        KeyCode::ArrowLeft => (0x25, 0x4b, true),
        KeyCode::ArrowRight => (0x27, 0x4d, true),
        KeyCode::End => (0x23, 0x4f, true),
        KeyCode::ArrowDown => (0x28, 0x50, true),
        KeyCode::PageDown => (0x22, 0x51, true),
        KeyCode::Insert => (0x2d, 0x52, true),
        KeyCode::Delete => (0x2e, 0x53, true),
        KeyCode::SuperLeft => (0x5b, 0x5b, true),
        KeyCode::SuperRight => (0x5c, 0x5c, true),
        KeyCode::ContextMenu => (0x5d, 0x5d, true),
        _ => return None,
    })
}
