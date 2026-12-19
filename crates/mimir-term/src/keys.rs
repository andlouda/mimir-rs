//! Key presses as bytes for the program in the terminal.

/// The modifier keys that change what a key sends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyModifiers {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
}

/// The bytes a key press sends, in the encoding of xterm; `None` if the key
/// sends nothing.
///
/// `key` is the name of the key in lower case ("a", "enter", "pageup",
/// "f5"), `text` what the key types with the current layout and modifiers,
/// if anything. `application_cursor` is the mode in which programs such as
/// editors ask for another form of the cursor keys.
pub fn encode_key(
    key: &str,
    text: Option<&str>,
    modifiers: KeyModifiers,
    application_cursor: bool,
) -> Option<Vec<u8>> {
    if let Some(bytes) = special_key(key, modifiers, application_cursor) {
        return Some(bytes);
    }
    if modifiers.control {
        let control = control_character(key)?;
        return Some(with_escape(modifiers.alt, &[control]));
    }
    if let Some(text) = text.filter(|text| !text.is_empty()) {
        return Some(with_escape(modifiers.alt, text.as_bytes()));
    }
    // Alt can keep a key from typing anything; then the key itself counts.
    let mut characters = key.chars();
    match (characters.next(), characters.next()) {
        (Some(character), None) if modifiers.alt && !character.is_control() => {
            Some(with_escape(true, character.to_string().as_bytes()))
        }
        _ => None,
    }
}

fn with_escape(escape: bool, bytes: &[u8]) -> Vec<u8> {
    let mut result = Vec::with_capacity(bytes.len() + 1);
    if escape {
        result.push(0x1b);
    }
    result.extend_from_slice(bytes);
    result
}

/// The control character that Ctrl makes of a key.
fn control_character(key: &str) -> Option<u8> {
    let mut characters = key.chars();
    let (Some(character), None) = (characters.next(), characters.next()) else {
        return (key == "space").then_some(0x00);
    };
    match character {
        'a'..='z' => Some(character as u8 - b'a' + 1),
        '@' => Some(0x00),
        '[' => Some(0x1b),
        '\\' => Some(0x1c),
        ']' => Some(0x1d),
        '^' => Some(0x1e),
        '_' | '/' => Some(0x1f),
        '?' => Some(0x7f),
        _ => None,
    }
}

/// Keys that send a fixed sequence instead of text.
fn special_key(key: &str, modifiers: KeyModifiers, application_cursor: bool) -> Option<Vec<u8>> {
    // The parameter xterm uses for modifiers: 1 plus shift 1, alt 2, control 4.
    let parameter = 1
        + u8::from(modifiers.shift)
        + 2 * u8::from(modifiers.alt)
        + 4 * u8::from(modifiers.control);
    let modified = parameter > 1;

    // Sequences that end in a letter: cursor keys, home, end, F1 to F4.
    let letter = |letter: char, application: bool| {
        Some(if modified {
            format!("\x1b[1;{parameter}{letter}").into_bytes()
        } else if application {
            format!("\x1bO{letter}").into_bytes()
        } else {
            format!("\x1b[{letter}").into_bytes()
        })
    };
    // Sequences that end in a tilde: the number names the key.
    let tilde = |number: u8| {
        Some(if modified {
            format!("\x1b[{number};{parameter}~").into_bytes()
        } else {
            format!("\x1b[{number}~").into_bytes()
        })
    };

    match key {
        "enter" => Some(with_escape(modifiers.alt, b"\r")),
        "tab" if modifiers.shift => Some(b"\x1b[Z".to_vec()),
        "tab" => Some(with_escape(modifiers.alt, b"\t")),
        "backspace" if modifiers.control => Some(with_escape(modifiers.alt, &[0x08])),
        "backspace" => Some(with_escape(modifiers.alt, &[0x7f])),
        "escape" => Some(with_escape(modifiers.alt, &[0x1b])),
        "up" => letter('A', application_cursor),
        "down" => letter('B', application_cursor),
        "right" => letter('C', application_cursor),
        "left" => letter('D', application_cursor),
        "home" => letter('H', application_cursor),
        "end" => letter('F', application_cursor),
        "insert" => tilde(2),
        "delete" => tilde(3),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "f1" => letter('P', true),
        "f2" => letter('Q', true),
        "f3" => letter('R', true),
        "f4" => letter('S', true),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        _ => None,
    }
}
