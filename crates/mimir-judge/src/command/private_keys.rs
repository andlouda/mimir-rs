//! Private keys in text are hidden.

use super::*;

/// Takes every private key out of a text a client is to read: a block from
/// a line `-----BEGIN … PRIVATE KEY-----` (or the first line of a PuTTY key
/// file) to its end line becomes [`KEY_HIDDEN`]. A block without its end
/// line is hidden up to the end of the text; an end line without its
/// beginning hides everything before it, up to the last such end line. A
/// key without either is known by how its body begins
/// ([`mark_private_keys`]). Returns the text and whether anything was hidden.
///
/// This sees only the text it is given. A piece of a pane that lies wholly
/// inside a key shows neither beginning nor end, so whoever cuts a piece
/// out of a pane marks the key lines on the whole text first
/// ([`mark_private_keys`]); this is the second layer.
pub fn hide_private_keys(text: &str) -> (String, bool) {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let marks = mark_private_keys(&lines);
    let mut out = String::with_capacity(text.len());
    let mut hidden = false;
    for (line, mark) in lines.iter().zip(marks) {
        match mark {
            KeyMark::Shown => out.push_str(line),
            KeyMark::First => {
                out.push_str(KEY_HIDDEN);
                out.push('\n');
                hidden = true;
            }
            KeyMark::Inside => {}
        }
    }
    if hidden && !text.ends_with('\n') && out.ends_with('\n') {
        out.pop();
    }
    (out, hidden)
}

/// What a line is with regard to private keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyMark {
    /// No part of a key: it may be shown.
    Shown,
    /// The first line of a hidden block: it stands for the block with
    /// [`KEY_HIDDEN`].
    First,
    /// Another line of a hidden block.
    Inside,
}

/// Marks the lines of a text that belong to a private key, by the rules
/// of [`hide_private_keys`]. Lines are given without or with their line
/// break. A text that starts inside a key (an end line without its
/// beginning) has everything up to the last such end line hidden, as one
/// block that starts at the first line.
///
/// A key without its begin line (cut off above, or taken out with `sed` or
/// `tail`) is known by its own beginning: a line with [`OPENSSH_BODY`]
/// hides itself and the lines of Base64 after it, and a line with
/// [`AGE_KEY`] hides itself.
pub fn mark_private_keys<S: AsRef<str>>(lines: &[S]) -> Vec<KeyMark> {
    let mut marks = mark_key_blocks(lines);
    let mut in_body = false;
    for (index, line) in lines.iter().enumerate() {
        let line = line.as_ref();
        let starts = line.contains(OPENSSH_BODY);
        let part = starts || line.contains(AGE_KEY) || (in_body && is_base64(line));
        in_body = starts || (in_body && part);
        if part && marks[index] == KeyMark::Shown {
            // Lines of one body that follow each other are one block.
            let goes_on = !starts && in_body && index > 0 && marks[index - 1] != KeyMark::Shown;
            marks[index] = if goes_on {
                KeyMark::Inside
            } else {
                KeyMark::First
            };
        }
    }
    marks
}

/// How the body of every private key of OpenSSH begins: `openssh-key-v1` in
/// Base64.
const OPENSSH_BODY: &str = "b3BlbnNzaC1rZXktdjE";
/// How every secret key of `age` begins.
const AGE_KEY: &str = "AGE-SECRET-KEY-1";

/// Whether a line is nothing but Base64, as a further line of the body of a
/// key is.
fn is_base64(line: &str) -> bool {
    let line = line.trim();
    !line.is_empty()
        && line
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='))
}

/// The blocks of [`mark_private_keys`] that have a begin or an end line.
fn mark_key_blocks<S: AsRef<str>>(lines: &[S]) -> Vec<KeyMark> {
    let mut marks = vec![KeyMark::Shown; lines.len()];
    // The last end line whose beginning is not in the text.
    let mut orphan = None;
    let mut open = false;
    for (index, line) in lines.iter().enumerate() {
        let line = line.as_ref();
        if begins_key(line) {
            open = true;
        } else if ends_key(line) {
            if !open {
                orphan = Some(index);
            }
            open = false;
        }
    }
    let mut index = 0;
    if let Some(end) = orphan {
        marks[..=end].fill(KeyMark::Inside);
        marks[0] = KeyMark::First;
        index = end + 1;
    }
    let mut inside = false;
    while index < lines.len() {
        let line = lines[index].as_ref();
        if inside {
            marks[index] = KeyMark::Inside;
            if ends_key(line) {
                inside = false;
            }
        } else if begins_key(line) {
            marks[index] = KeyMark::First;
            // Begin and end on one line: the key is that line.
            inside = !ends_key(line);
        }
        index += 1;
    }
    marks
}

fn begins_key(line: &str) -> bool {
    (line.contains("-----BEGIN ") && line.contains("PRIVATE KEY"))
        || line.trim_start().starts_with("PuTTY-User-Key-File-")
}

fn ends_key(line: &str) -> bool {
    (line.contains("-----END ") && line.contains("PRIVATE KEY"))
        || line.trim_start().starts_with("Private-MAC:")
}
