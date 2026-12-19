//! Rules for pasting text into a terminal.

/// What to do with pasted text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Paste {
    /// Send these bytes to the program.
    Send(Vec<u8>),
    /// The text has line breaks and the program cannot tell pasted text from
    /// typed text, so it would run line by line. Ask the user; these are the
    /// bytes to send if the answer is yes.
    AskFirst(Vec<u8>),
}

const BRACKET_START: &[u8] = b"\x1b[200~";
const BRACKET_END: &[u8] = b"\x1b[201~";

/// Pasted text as it may reach a program: without control characters other
/// than the tab, and with a carriage return for every line break. This is
/// the first two rules of `encode_paste`, for whoever leaves the brackets
/// to someone else: in a tmux session tmux adds them, because only tmux
/// knows for sure whether the program asked for them.
pub fn clean_paste(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\r' => {
                if characters.peek() == Some(&'\n') {
                    characters.next();
                }
                clean.push('\r');
            }
            '\n' => clean.push('\r'),
            '\t' => clean.push('\t'),
            // U+0000 to U+001F, U+007F and U+0080 to U+009F.
            character if character.is_control() => {}
            character => clean.push(character),
        }
    }
    clean
}

/// Turns pasted text into what the program gets. `bracketed` says whether
/// the program asked for pasted text to be marked (`Terminal::bracketed_paste`).
///
/// - Control characters are removed, all but the tab. An escape could end
///   the brackets from inside the text, and others act like key presses
///   (Ctrl+C, Ctrl+D).
/// - Every line break becomes a carriage return, which is what Enter sends.
/// - With `bracketed` the text goes between the paste markers, so the
///   program takes it as text and runs nothing.
/// - Without it, one line goes as it is; text with a line break is held
///   back, see `Paste::AskFirst`.
pub fn encode_paste(text: &str, bracketed: bool) -> Paste {
    let clean = clean_paste(text);
    if clean.is_empty() {
        Paste::Send(Vec::new())
    } else if bracketed {
        let mut bytes = Vec::with_capacity(clean.len() + BRACKET_START.len() + BRACKET_END.len());
        bytes.extend_from_slice(BRACKET_START);
        bytes.extend_from_slice(clean.as_bytes());
        bytes.extend_from_slice(BRACKET_END);
        Paste::Send(bytes)
    } else if clean.contains('\r') {
        Paste::AskFirst(clean.into_bytes())
    } else {
        Paste::Send(clean.into_bytes())
    }
}
