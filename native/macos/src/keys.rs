//! Which key a character or a named key presses on a Mac, as plain data: virtual key codes from Carbon's
//! `Events.h` (`kVK_*`) and media keys from `IOKit`'s `ev_keymap.h` (`NX_KEYTYPE_*`).

/// A modifier held while a key is pressed. `Primary` is ⌘ on macOS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modifier {
    /// The platform's main shortcut modifier.
    Primary,
    /// ⌘.
    Cmd,
    /// ⌃.
    Ctrl,
    /// ⌥.
    Alt,
    /// ⇧.
    Shift,
    /// fn.
    Fn,
}

/// The key a chord presses: a character, or a key by its tape name such as `return`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key<'a> {
    /// A printable character.
    Char(char),
    /// A named key.
    Named(&'a str),
}

/// What a named key sends: a key with its virtual key code, or a media key by its system key type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    /// A keyboard key by virtual key code.
    Code(u16),
    /// A media or brightness key by `NX_KEYTYPE_*`, sent as a system-defined event.
    System(i32),
}

/// The virtual key code of each modifier.
#[must_use]
pub fn modifier_code(modifier: Modifier) -> u16 {
    // Map each modifier to its left-hand key
    match modifier {
        Modifier::Primary | Modifier::Cmd => 0x37,
        Modifier::Ctrl => 0x3B,
        Modifier::Alt => 0x3A,
        Modifier::Shift => 0x38,
        Modifier::Fn => 0x3F,
    }
}

/// What the named key `name` sends, if a Mac keyboard has it.
#[must_use]
pub fn named(name: &str) -> Option<Press> {
    let code = |c| Some(Press::Code(c));
    let system = |s| Some(Press::System(s));
    // Look the name up among the keys taperec names
    match name {
        "return" => code(0x24),
        "enter" | "num-enter" => code(0x4C),
        "esc" => code(0x35),
        "tab" => code(0x30),
        "space" => code(0x31),
        "delete" => code(0x33),
        "fwd-delete" => code(0x75),
        "f1" => code(0x7A),
        "f2" => code(0x78),
        "f3" => code(0x63),
        "f4" => code(0x76),
        "f5" => code(0x60),
        "f6" => code(0x61),
        "f7" => code(0x62),
        "f8" => code(0x64),
        "f9" => code(0x65),
        "f10" => code(0x6D),
        "f11" => code(0x67),
        "f12" => code(0x6F),
        "f13" => code(0x69),
        "f14" => code(0x6B),
        "f15" => code(0x71),
        "f16" => code(0x6A),
        "arrow-up" => code(0x7E),
        "arrow-down" => code(0x7D),
        "arrow-left" => code(0x7B),
        "arrow-right" => code(0x7C),
        "home" => code(0x73),
        "end" => code(0x77),
        "page-up" => code(0x74),
        "page-down" => code(0x79),
        "num-0" => code(0x52),
        "num-1" => code(0x53),
        "num-2" => code(0x54),
        "num-3" => code(0x55),
        "num-4" => code(0x56),
        "num-5" => code(0x57),
        "num-6" => code(0x58),
        "num-7" => code(0x59),
        "num-8" => code(0x5B),
        "num-9" => code(0x5C),
        "num-clear" => code(0x47),
        "num-equals" => code(0x51),
        "num-divide" => code(0x4B),
        "num-multiply" => code(0x43),
        "num-minus" => code(0x4E),
        "num-plus" => code(0x45),
        "mute" => system(7),
        "volume-up" => system(0),
        "volume-down" => system(1),
        "brightness-up" => system(2),
        "brightness-down" => system(3),
        "play-pause" => system(16),
        "play-next" => system(17),
        "play-previous" => system(18),
        "keys-light-up" => system(21),
        "keys-light-down" => system(22),
        "keys-light-toggle" => system(23),
        _ => None,
    }
}

/// The US ANSI key that types `c`, and whether it takes ⇧.
#[must_use]
pub fn character(c: char) -> Option<(u16, bool)> {
    let plain = |c: char| -> Option<u16> {
        // Find the unshifted key for the character
        Some(match c {
            'a' => 0x00,
            's' => 0x01,
            'd' => 0x02,
            'f' => 0x03,
            'h' => 0x04,
            'g' => 0x05,
            'z' => 0x06,
            'x' => 0x07,
            'c' => 0x08,
            'v' => 0x09,
            'b' => 0x0B,
            'q' => 0x0C,
            'w' => 0x0D,
            'e' => 0x0E,
            'r' => 0x0F,
            'y' => 0x10,
            't' => 0x11,
            '1' => 0x12,
            '2' => 0x13,
            '3' => 0x14,
            '4' => 0x15,
            '6' => 0x16,
            '5' => 0x17,
            '=' => 0x18,
            '9' => 0x19,
            '7' => 0x1A,
            '-' => 0x1B,
            '8' => 0x1C,
            '0' => 0x1D,
            ']' => 0x1E,
            'o' => 0x1F,
            'u' => 0x20,
            '[' => 0x21,
            'i' => 0x22,
            'p' => 0x23,
            'l' => 0x25,
            'j' => 0x26,
            '\'' => 0x27,
            'k' => 0x28,
            ';' => 0x29,
            '\\' => 0x2A,
            ',' => 0x2B,
            '/' => 0x2C,
            'n' => 0x2D,
            'm' => 0x2E,
            '.' => 0x2F,
            '`' => 0x32,
            ' ' => 0x31,
            _ => return None,
        })
    };
    let shifted = match c {
        '!' => Some('1'),
        '@' => Some('2'),
        '#' => Some('3'),
        '$' => Some('4'),
        '%' => Some('5'),
        '^' => Some('6'),
        '&' => Some('7'),
        '*' => Some('8'),
        '(' => Some('9'),
        ')' => Some('0'),
        '_' => Some('-'),
        '+' => Some('='),
        '{' => Some('['),
        '}' => Some(']'),
        '|' => Some('\\'),
        ':' => Some(';'),
        '"' => Some('\''),
        '<' => Some(','),
        '>' => Some('.'),
        '?' => Some('/'),
        '~' => Some('`'),
        c if c.is_ascii_uppercase() => Some(c.to_ascii_lowercase()),
        _ => None,
    };
    // Take the shifted character's base key with ⇧, or the character's own key
    match shifted {
        Some(base) => plain(base).map(|code| (code, true)),
        None => plain(c).map(|code| (code, false)),
    }
}

/// Whether `c` can be typed: Return and Tab as their keys, and every character but a control character as
/// text.
#[must_use]
pub fn typable(c: char) -> bool {
    c == '\n' || c == '\t' || !c.is_control()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Every printable ASCII character has its US key, with ⇧ for the shifted ones.
    #[test]
    fn every_printable_ascii_character_has_its_key() {
        // Look up each printable character
        for c in (32_u8..=126).map(char::from) {
            assert!(character(c).is_some(), "{c:?}");
        }
        assert_eq!(character('a'), Some((0x00, false)));
        assert_eq!(character('A'), Some((0x00, true)));
        assert_eq!(character('!'), Some((0x12, true)));
        assert_eq!(character('é'), None);
    }

    // Named keys send their key or their media key, and other names send nothing.
    #[test]
    fn named_keys_send_their_key() {
        assert_eq!(named("return"), Some(Press::Code(0x24)));
        assert_eq!(named("arrow-left"), Some(Press::Code(0x7B)));
        assert_eq!(named("mute"), Some(Press::System(7)));
        assert_eq!(named("hyper"), None);
    }

    // Control characters are untypable, Return and Tab are keys, and every other character is text.
    #[test]
    fn control_characters_are_untypable() {
        assert!(!typable('\u{7}'));
        assert!(typable('\n'));
        assert!(typable('\t'));
        assert!(typable('€'));
    }
}
