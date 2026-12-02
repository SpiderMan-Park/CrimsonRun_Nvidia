pub fn normalize(vk: u8) -> u8 {
    match vk {
        0xa0 | 0xa1 => 0x10,
        0xa2 | 0xa3 => 0x11,
        0xa4 | 0xa5 => 0x12,
        _ => vk,
    }
}

const SPECIAL: &[(u8, &str, u8)] = &[
    (1, "Mouse1", 37), (2, "Mouse2", 35), (4, "Mouse3", 68),
    (8, "Backspace", 31), (9, "Tab", 60), (13, "Enter", 30),
    (0x10, "Shift", 59), (0x11, "Ctrl", 16), (0x12, "Alt", 63),
    (0x14, "CapsLock", 65), (0x1b, "Esc", 38), (0x20, "Space", 58),
    (0x21, "PgUp", 34), (0x22, "PgDn", 36), (0x25, "Left", 6),
    (0x26, "Up", 4), (0x27, "Right", 7), (0x28, "Down", 5),
    (0x2e, "Delete", 89), (0x64, "Num4", 85), (0x65, "Num5", 86),
    (0x66, "Num6", 87), (0x68, "Num8", 88), (0xbc, "Comma", 67),
    (0xdb, "LeftBracket", 83), (0xdd, "RightBracket", 84),
];

const LETTER_GLYPHS: [u8; 26] = [
    14, 74, 25, 15, 23, 24, 27, 28, 77, 78, 79, 80, 39, 75, 81, 82, 61, 32, 13, 29, 76, 66, 12, 64,
    33, 62,
];

pub fn keycap(vk: u8) -> Option<u8> {
    let vk = normalize(vk);
    if vk.is_ascii_uppercase() {
        return Some(LETTER_GLYPHS[(vk - b'A') as usize]);
    }
    SPECIAL.iter().find_map(|&(key, _, glyph)| (vk == key).then_some(glyph))
}

pub fn key_name(vk: u8) -> String {
    let vk = normalize(vk);
    if vk.is_ascii_uppercase() {
        return char::from(vk).to_string();
    }
    SPECIAL.iter().find(|row| row.0 == vk).map_or_else(|| format!("0x{vk:02X}"), |row| row.1.to_owned())
}

pub fn key_names() -> impl Iterator<Item = String> {
    (1..=0xfe).filter(|&vk| normalize(vk) == vk && keycap(vk).is_some()).map(key_name)
}

pub fn parse_key(text: &str) -> Option<u8> {
    let text = text.trim().to_ascii_uppercase();
    let vk = match text.as_bytes() {
        [byte] if byte.is_ascii_uppercase() => *byte,
        _ if text.starts_with("0X") => normalize(u8::from_str_radix(&text[2..], 16).ok()?),
        _ => SPECIAL.iter().find(|row| row.1.eq_ignore_ascii_case(&text))?.0,
    };
    keycap(vk).map(|_| vk)
}

pub fn pressed(key: u8, down: &impl Fn(u8) -> bool) -> bool {
    down(key)
        || match key {
            0x10 => down(0xa0) || down(0xa1),
            0x11 => down(0xa2) || down(0xa3),
            0x12 => down(0xa4) || down(0xa5),
            _ => false,
        }
}
