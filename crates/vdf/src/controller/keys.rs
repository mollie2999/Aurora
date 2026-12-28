//! The keys of a layout: Steam's name in the file, the Windows virtual key and
//! the Linux key code.

/// Steam's own name comes first where a key has more than one.
const KEYS: &[(&str, u16, u16)] = &[
    ("A", 0x41, 30), ("B", 0x42, 48), ("C", 0x43, 46), ("D", 0x44, 32), ("E", 0x45, 18), ("F", 0x46, 33), ("G", 0x47, 34),
    ("H", 0x48, 35), ("I", 0x49, 23), ("J", 0x4a, 36), ("K", 0x4b, 37), ("L", 0x4c, 38), ("M", 0x4d, 50), ("N", 0x4e, 49),
    ("O", 0x4f, 24), ("P", 0x50, 25), ("Q", 0x51, 16), ("R", 0x52, 19), ("S", 0x53, 31), ("T", 0x54, 20), ("U", 0x55, 22),
    ("V", 0x56, 47), ("W", 0x57, 17), ("X", 0x58, 45), ("Y", 0x59, 21), ("Z", 0x5a, 44),
    ("1", 0x31, 2), ("2", 0x32, 3), ("3", 0x33, 4), ("4", 0x34, 5), ("5", 0x35, 6), ("6", 0x36, 7), ("7", 0x37, 8),
    ("8", 0x38, 9), ("9", 0x39, 10), ("0", 0x30, 11),
    ("RETURN", 0x0d, 28), ("ENTER", 0x0d, 28), ("ESCAPE", 0x1b, 1), ("ESC", 0x1b, 1), ("BACKSPACE", 0x08, 14), ("TAB", 0x09, 15), ("SPACE", 0x20, 57),
    ("DASH", 0xbd, 12), ("MINUS", 0xbd, 12), ("EQUALS", 0xbb, 13), ("EQUAL", 0xbb, 13),
    ("LEFT_BRACKET", 0xdb, 26), ("LEFTBRACKET", 0xdb, 26), ("RIGHT_BRACKET", 0xdd, 27), ("RIGHTBRACKET", 0xdd, 27),
    ("BACKSLASH", 0xdc, 43), ("BACK_SLASH", 0xdc, 43), ("SEMICOLON", 0xba, 39), ("SINGLE_QUOTE", 0xde, 40), ("APOSTROPHE", 0xde, 40),
    ("BACK_TICK", 0xc0, 41), ("BACKQUOTE", 0xc0, 41), ("COMMA", 0xbc, 51), ("PERIOD", 0xbe, 52), ("FORWARD_SLASH", 0xbf, 53), ("SLASH", 0xbf, 53),
    ("CAPSLOCK", 0x14, 58), ("PRINT_SCREEN", 0x2c, 99), ("SCROLL_LOCK", 0x91, 70), ("BREAK", 0x13, 119), ("NUM_LOCK", 0x90, 69),
    ("INSERT", 0x2d, 110), ("DELETE", 0x2e, 111), ("HOME", 0x24, 102), ("END", 0x23, 107),
    ("PAGE_UP", 0x21, 104), ("PAGEUP", 0x21, 104), ("PGUP", 0x21, 104), ("PAGE_DOWN", 0x22, 109), ("PAGEDOWN", 0x22, 109), ("PGDN", 0x22, 109),
    ("LEFT_ARROW", 0x25, 105), ("LEFT", 0x25, 105), ("UP_ARROW", 0x26, 103), ("UP", 0x26, 103),
    ("RIGHT_ARROW", 0x27, 106), ("RIGHT", 0x27, 106), ("DOWN_ARROW", 0x28, 108), ("DOWN", 0x28, 108),
    ("F1", 0x70, 59), ("F2", 0x71, 60), ("F3", 0x72, 61), ("F4", 0x73, 62), ("F5", 0x74, 63), ("F6", 0x75, 64), ("F7", 0x76, 65),
    ("F8", 0x77, 66), ("F9", 0x78, 67), ("F10", 0x79, 68), ("F11", 0x7a, 87), ("F12", 0x7b, 88), ("F13", 0x7c, 183), ("F14", 0x7d, 184),
    ("F15", 0x7e, 185), ("F16", 0x7f, 186), ("F17", 0x80, 187), ("F18", 0x81, 188), ("F19", 0x82, 189), ("F20", 0x83, 190), ("F21", 0x84, 191),
    ("F22", 0x85, 192), ("F23", 0x86, 193), ("F24", 0x87, 194),
    ("KEYPAD_0", 0x60, 82), ("KEYPAD_1", 0x61, 79), ("KEYPAD_2", 0x62, 80), ("KEYPAD_3", 0x63, 81), ("KEYPAD_4", 0x64, 75), ("KEYPAD_5", 0x65, 76),
    ("KEYPAD_6", 0x66, 77), ("KEYPAD_7", 0x67, 71), ("KEYPAD_8", 0x68, 72), ("KEYPAD_9", 0x69, 73), ("KEYPAD_ASTERISK", 0x6a, 55),
    ("KEYPAD_PLUS", 0x6b, 78), ("KEYPAD_DASH", 0x6d, 74), ("KEYPAD_PERIOD", 0x6e, 83), ("KEYPAD_FORWARD_SLASH", 0x6f, 98), ("KEYPAD_ENTER", 0x0d, 96),
    ("LEFT_SHIFT", 0xa0, 42), ("RIGHT_SHIFT", 0xa1, 54), ("LEFT_CONTROL", 0xa2, 29), ("RIGHT_CONTROL", 0xa3, 97), ("LEFT_ALT", 0xa4, 56),
    ("RIGHT_ALT", 0xa5, 100), ("LEFT_WINDOWS", 0x5b, 125), ("RIGHT_WINDOWS", 0x5c, 126),
    // What Aurora wrote before it knew the keys by side.
    ("SHIFT", 0x10, 42), ("LSHIFT", 0x10, 42), ("CTRL", 0x11, 29), ("LCTRL", 0x11, 29), ("CONTROL", 0x11, 29), ("ALT", 0x12, 56), ("LALT", 0x12, 56),
    ("MUTE", 0xad, 113), ("VOLUME_DOWN", 0xae, 114), ("VOLUME_UP", 0xaf, 115), ("NEXT_TRACK", 0xb0, 163), ("PREV_TRACK", 0xb1, 165),
    ("STOP", 0xb2, 166), ("PLAY", 0xb3, 164),
];

/// The virtual key of a name in a layout. `VK_41` is Aurora's older form.
pub fn key_code(name: &str) -> Option<u16> {
    let name = name.to_ascii_uppercase();
    let name = name.trim_start_matches("KEY_");
    let by_number = || u16::from_str_radix(name.strip_prefix("VK_")?, 16).ok().filter(|vk| KEYS.iter().any(|k| k.1 == *vk));
    KEYS.iter().find(|k| k.0 == name).map(|k| k.1).or_else(by_number)
}

/// The name Steam writes for a virtual key.
pub fn key_steam(vk: u16) -> Option<&'static str> {
    KEYS.iter().find(|k| k.1 == vk).map(|k| k.0)
}

/// The key code of the Linux input layer.
pub fn key_linux(vk: u16) -> Option<u16> {
    KEYS.iter().find(|k| k.1 == vk).map(|k| k.2)
}

/// Every key of a layout once.
pub fn all_keys() -> impl Iterator<Item = u16> {
    KEYS.iter().enumerate().filter(|(i, k)| KEYS[..*i].iter().all(|before| before.1 != k.1)).map(|(_, k)| k.1)
}

pub fn key_name(vk: u16) -> String {
    match vk {
        0x08 => "Backspace",
        0x09 => "Tab",
        0x0d => "Enter",
        0x10 => "Shift",
        0x11 => "Ctrl",
        0x12 => "Alt",
        0x13 => "Pause",
        0x14 => "Caps Lock",
        0x1b => "Esc",
        0x20 => "Space",
        0x21 => "Page Up",
        0x22 => "Page Down",
        0x23 => "End",
        0x24 => "Home",
        0x25 => "Left",
        0x26 => "Up",
        0x27 => "Right",
        0x28 => "Down",
        0x2c => "Print Screen",
        0x2d => "Insert",
        0x2e => "Delete",
        0x5b => "Left Win",
        0x5c => "Right Win",
        0x90 => "Num Lock",
        0x91 => "Scroll Lock",
        0xa0 => "Left Shift",
        0xa1 => "Right Shift",
        0xa2 => "Left Ctrl",
        0xa3 => "Right Ctrl",
        0xa4 => "Left Alt",
        0xa5 => "Right Alt",
        0xad => "Mute",
        0xae => "Volume Down",
        0xaf => "Volume Up",
        0xb0 => "Next Track",
        0xb1 => "Previous Track",
        0xb2 => "Stop",
        0xb3 => "Play",
        0x6a => "Num *",
        0x6b => "Num +",
        0x6d => "Num -",
        0x6e => "Num .",
        0x6f => "Num /",
        0xba => ";",
        0xbb => "=",
        0xbc => ",",
        0xbd => "-",
        0xbe => ".",
        0xbf => "/",
        0xc0 => "`",
        0xdb => "[",
        0xdc => "\\",
        0xdd => "]",
        0xde => "'",
        0x30..=0x39 | 0x41..=0x5a => return (vk as u8 as char).to_string(),
        0x60..=0x69 => return format!("Num {}", vk - 0x60),
        0x70..=0x87 => return format!("F{}", vk - 0x6f),
        _ => return format!("VK_{vk:02X}"),
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steams_names_and_the_older_ones_give_the_same_key() {
        for (name, vk, linux) in [("LEFT_SHIFT", 0xa0, 42), ("UP_ARROW", 0x26, 103), ("RETURN", 0x0d, 28), ("p", 0x50, 25), ("KEYPAD_DASH", 0x6d, 74), ("VK_57", 0x57, 17)] {
            assert_eq!(key_code(name), Some(vk), "{name}");
            assert_eq!(key_linux(vk), Some(linux), "{name}");
        }
        assert_eq!(key_code("VK_FF"), None);
        assert_eq!(key_code("HYPER"), None);
        assert_eq!(key_steam(0x20), Some("SPACE"));
        assert!(all_keys().all(|vk| key_code(key_steam(vk).unwrap()) == Some(vk)));
    }
}
