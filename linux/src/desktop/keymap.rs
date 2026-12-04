//! Linux keyboard mapping for uinput injection.
//!
//! Linux key codes come from `linux/input-event-codes.h`. The mapping covers a
//! US layout; other layouts keep working for letters and digits, while shifted
//! punctuation follows the US positions.

pub const EV_SYN: u16 = 0x00;
pub const EV_KEY: u16 = 0x01;
pub const EV_REL: u16 = 0x02;
pub const EV_ABS: u16 = 0x03;

pub const ABS_X: u16 = 0x00;
pub const ABS_Y: u16 = 0x01;

pub const REL_X: u16 = 0x00;
pub const REL_Y: u16 = 0x01;
pub const REL_HWHEEL: u16 = 0x06;
pub const REL_WHEEL: u16 = 0x08;

pub const BTN_LEFT: u16 = 0x110;
pub const BTN_RIGHT: u16 = 0x111;
pub const BTN_MIDDLE: u16 = 0x112;

pub const KEY_ESC: u16 = 1;
pub const KEY_LEFTSHIFT: u16 = 42;
pub const KEY_LEFTCTRL: u16 = 29;
pub const KEY_LEFTALT: u16 = 56;
pub const KEY_LEFTMETA: u16 = 125;
pub const KEY_SPACE: u16 = 57;
pub const KEY_ENTER: u16 = 28;
pub const KEY_TAB: u16 = 15;
pub const KEY_BACKSPACE: u16 = 14;
pub const KEY_DELETE: u16 = 111;
pub const KEY_HOME: u16 = 102;
pub const KEY_END: u16 = 107;
pub const KEY_PAGEUP: u16 = 104;
pub const KEY_PAGEDOWN: u16 = 109;
pub const KEY_UP: u16 = 103;
pub const KEY_DOWN: u16 = 108;
pub const KEY_LEFT: u16 = 105;
pub const KEY_RIGHT: u16 = 106;
pub const KEY_INSERT: u16 = 110;

/// Every key code a uinput keyboard device must declare.
pub fn used_key_codes() -> Vec<u16> {
    let mut codes: Vec<u16> = (2..=13).collect(); // 1..=0, minus, equal
    codes.extend(14..=15); // backspace, tab
    codes.extend(16..=27); // q..p, brackets
    codes.extend(28..=29); // enter, left ctrl
    codes.extend(30..=41); // a..l, punctuation, grave
    codes.extend(42..=44); // left shift, backslash, z
    codes.extend(45..=53); // x..slash
    codes.extend(54..=57); // right shift, keypad *, left alt, space
    codes.extend(59..=68); // F1..F10
    codes.extend([
        87, 88, 97, 100, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 125, 126,
    ]);
    codes.sort_unstable();
    codes.dedup();
    codes
}

/// Returns `(keycode, needs_shift)` for a single character.
pub fn char_key(c: char) -> Option<(u16, bool)> {
    let lower = c.to_ascii_lowercase();
    if lower.is_ascii_lowercase() {
        let code = match lower {
            'q' => 16,
            'w' => 17,
            'e' => 18,
            'r' => 19,
            't' => 20,
            'y' => 21,
            'u' => 22,
            'i' => 23,
            'o' => 24,
            'p' => 25,
            'a' => 30,
            's' => 31,
            'd' => 32,
            'f' => 33,
            'g' => 34,
            'h' => 35,
            'j' => 36,
            'k' => 37,
            'l' => 38,
            'z' => 44,
            'x' => 45,
            'c' => 46,
            'v' => 47,
            'b' => 48,
            'n' => 49,
            'm' => 50,
            _ => return None,
        };
        return Some((code, c.is_ascii_uppercase()));
    }
    if c.is_ascii_digit() {
        let code = match c {
            '1' => 2,
            '2' => 3,
            '3' => 4,
            '4' => 5,
            '5' => 6,
            '6' => 7,
            '7' => 8,
            '8' => 9,
            '9' => 10,
            '0' => 11,
            _ => return None,
        };
        return Some((code, false));
    }
    let mapped = match c {
        '!' => (2, true),
        '@' => (3, true),
        '#' => (4, true),
        '$' => (5, true),
        '%' => (6, true),
        '^' => (7, true),
        '&' => (8, true),
        '*' => (9, true),
        '(' => (10, true),
        ')' => (11, true),
        '-' => (12, false),
        '_' => (12, true),
        '=' => (13, false),
        '+' => (13, true),
        '[' => (26, false),
        '{' => (26, true),
        ']' => (27, false),
        '}' => (27, true),
        ';' => (39, false),
        ':' => (39, true),
        '\'' => (40, false),
        '"' => (40, true),
        '`' => (41, false),
        '~' => (41, true),
        '\\' => (43, false),
        '|' => (43, true),
        ',' => (51, false),
        '<' => (51, true),
        '.' => (52, false),
        '>' => (52, true),
        '/' => (53, false),
        '?' => (53, true),
        ' ' => (KEY_SPACE, false),
        '\n' => (KEY_ENTER, false),
        '\t' => (KEY_TAB, false),
        _ => return None,
    };
    Some(mapped)
}

/// Named keys accepted by the `press_key` tool. Names are case-insensitive.
pub fn named_key(name: &str) -> Option<u16> {
    let key = name.trim().to_ascii_lowercase();
    let code = match key.as_str() {
        "return" | "enter" => KEY_ENTER,
        "tab" => KEY_TAB,
        "escape" | "esc" => KEY_ESC,
        "backspace" | "back_space" => KEY_BACKSPACE,
        "delete" | "del" => KEY_DELETE,
        "space" => KEY_SPACE,
        "home" => KEY_HOME,
        "end" => KEY_END,
        "pageup" | "page_up" => KEY_PAGEUP,
        "pagedown" | "page_down" => KEY_PAGEDOWN,
        "up" | "arrowup" => KEY_UP,
        "down" | "arrowdown" => KEY_DOWN,
        "left" | "arrowleft" => KEY_LEFT,
        "right" | "arrowright" => KEY_RIGHT,
        "insert" | "ins" => KEY_INSERT,
        "super" | "meta" | "win" | "cmd" | "command" => KEY_LEFTMETA,
        "ctrl" | "control" => KEY_LEFTCTRL,
        "alt" | "option" => KEY_LEFTALT,
        "shift" => KEY_LEFTSHIFT,
        "f1" => 59,
        "f2" => 60,
        "f3" => 61,
        "f4" => 62,
        "f5" => 63,
        "f6" => 64,
        "f7" => 65,
        "f8" => 66,
        "f9" => 67,
        "f10" => 68,
        "f11" => 87,
        "f12" => 88,
        // Single character keys fall through to the character table.
        _ if key.chars().count() == 1 => char_key(key.chars().next()?)?.0,
        _ => return None,
    };
    Some(code)
}

/// Modifier key codes for the `modifiers` argument.
pub fn modifier_key(name: &str) -> Option<u16> {
    match name.trim().to_ascii_lowercase().as_str() {
        "shift" | "shift_l" => Some(KEY_LEFTSHIFT),
        "ctrl" | "control" | "control_l" => Some(KEY_LEFTCTRL),
        "alt" | "option" | "alt_l" => Some(KEY_LEFTALT),
        "super" | "meta" | "cmd" | "command" | "win" => Some(KEY_LEFTMETA),
        _ => None,
    }
}

/// Key codes used by xdotool-style chord syntax such as `ctrl+shift+t`.
pub fn chord_codes(value: &str) -> Option<Vec<u16>> {
    let mut codes = Vec::new();
    for part in value.split('+') {
        let code = modifier_key(part).or_else(|| named_key(part))?;
        codes.push(code);
    }
    if codes.is_empty() {
        None
    } else {
        Some(codes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_and_uppercase_shift() {
        assert_eq!(char_key('a'), Some((30, false)));
        assert_eq!(char_key('A'), Some((30, true)));
        assert_eq!(char_key('z'), Some((44, false)));
        assert_eq!(char_key('0'), Some((11, false)));
    }

    #[test]
    fn punctuation_maps_to_shifted_keys() {
        assert_eq!(char_key('!'), Some((2, true)));
        assert_eq!(char_key('@'), Some((3, true)));
        assert_eq!(char_key('?'), Some((53, true)));
        assert_eq!(char_key('\n'), Some((KEY_ENTER, false)));
        assert_eq!(char_key('中'), None);
    }

    #[test]
    fn named_keys_and_modifiers() {
        assert_eq!(named_key("Return"), Some(KEY_ENTER));
        assert_eq!(named_key("esc"), Some(KEY_ESC));
        assert_eq!(named_key("F5"), Some(63));
        assert_eq!(modifier_key("Ctrl"), Some(KEY_LEFTCTRL));
        assert_eq!(
            chord_codes("ctrl+shift+t"),
            Some(vec![KEY_LEFTCTRL, KEY_LEFTSHIFT, 20])
        );
        assert!(named_key("nope").is_none());
    }

    #[test]
    fn declared_codes_cover_every_mapping() {
        let declared = used_key_codes();
        for c in ('a'..='z')
            .chain('0'..='9')
            .chain("!@#$%^&*()_+-=[]{}\\|;:'\",.<>/?`~ \n\t".chars())
        {
            let (code, _) = char_key(c).unwrap_or_else(|| panic!("missing {c:?}"));
            assert!(
                declared.contains(&code),
                "code {code} for {c:?} not declared"
            );
        }
    }
}
