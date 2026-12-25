//! What every byte of a source text is: code, a comment, or a string or
//! character literal. The walk of `../sources.rs` looks at brackets and
//! attributes in code only.

/// What a byte of a source text belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Class {
    Code,
    Comment,
    /// A string or character literal, with its quotes.
    Literal,
}

pub(super) fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80
}

/// The class of every byte of a text.
pub(super) fn classes(text: &str) -> Vec<Class> {
    let bytes = text.as_bytes();
    let mut class = vec![Class::Code; bytes.len()];
    let mut at = 0;
    while at < bytes.len() {
        let rest = &bytes[at..];
        let (end, kind) = if rest.starts_with(b"//") {
            let end = rest
                .iter()
                .position(|byte| *byte == b'\n')
                .map_or(bytes.len(), |length| at + length);
            (end, Class::Comment)
        } else if rest.starts_with(b"/*") {
            (block_comment_end(bytes, at), Class::Comment)
        } else if let Some(end) = raw_string_end(bytes, at) {
            (end, Class::Literal)
        } else if bytes[at] == b'"' {
            (quoted_end(bytes, at, b'"'), Class::Literal)
        } else if let Some(end) = character_end(text, at) {
            (end, Class::Literal)
        } else {
            at += 1;
            continue;
        };
        class[at..end].fill(kind);
        at = end;
    }
    class
}

/// The end of the block comment that begins at `at`; they nest.
fn block_comment_end(bytes: &[u8], at: usize) -> usize {
    let mut depth = 0_usize;
    let mut at = at;
    while at < bytes.len() {
        if bytes[at..].starts_with(b"/*") {
            depth += 1;
            at += 2;
        } else if bytes[at..].starts_with(b"*/") {
            depth -= 1;
            at += 2;
            if depth == 0 {
                return at;
            }
        } else {
            at += 1;
        }
    }
    bytes.len()
}

/// The end of the literal that begins with `quote` at `at`: behind the
/// next `quote` that no backslash stands before.
fn quoted_end(bytes: &[u8], at: usize, quote: u8) -> usize {
    let mut at = at + 1;
    while at < bytes.len() {
        if bytes[at] == b'\\' {
            at += 2;
        } else if bytes[at] == quote {
            return at + 1;
        } else {
            at += 1;
        }
    }
    bytes.len()
}

/// The end of a raw string (`r"…"`, `r#"…"#`, also behind `b` or `c`) if
/// one begins with the `r` at `at`.
fn raw_string_end(bytes: &[u8], at: usize) -> Option<usize> {
    if bytes[at] != b'r' {
        return None;
    }
    // The `r` begins a word, or stands behind a `b` or `c` that does.
    let begins = |at: usize| at == 0 || !is_name_byte(bytes[at - 1]);
    let prefixed = at > 0 && matches!(bytes[at - 1], b'b' | b'c') && begins(at - 1);
    if !begins(at) && !prefixed {
        return None;
    }
    let hashes = bytes[at + 1..]
        .iter()
        .take_while(|byte| **byte == b'#')
        .count();
    let open = at + 1 + hashes;
    if bytes.get(open) != Some(&b'"') {
        // `r#name` is a name, not a string.
        return None;
    }
    let mut at = open + 1;
    while at < bytes.len() {
        if bytes[at] == b'"'
            && bytes[at + 1..]
                .iter()
                .take_while(|byte| **byte == b'#')
                .count()
                >= hashes
        {
            return Some(at + 1 + hashes);
        }
        at += 1;
    }
    Some(bytes.len())
}

/// The end of a character literal if one begins with the `'` at `at`;
/// `None` for the `'` of a lifetime or a label.
fn character_end(text: &str, at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    if bytes[at] != b'\'' {
        return None;
    }
    if bytes.get(at + 1) == Some(&b'\\') {
        return Some(quoted_end(bytes, at, b'\''));
    }
    let letter = text[at + 1..].chars().next()?;
    let behind = at + 1 + letter.len_utf8();
    (letter != '\'' && bytes.get(behind) == Some(&b'\'')).then_some(behind + 1)
}
