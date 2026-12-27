//! What a program on a host may put into the clipboard with OSC 52
//! (docs/SPEC.md, "Kopieren"): text the user can paste anywhere without
//! surprises. The core checks it before it tells the window, and the
//! window checks it again before it writes.

use mimir_proto::hidden::turns_or_tags;

/// The most a host may put into the clipboard at once, in bytes of UTF-8
/// after decoding. More is dropped, not cut.
pub const MAX_HOST_CLIPBOARD_BYTES: usize = 1024 * 1024;

/// Whether a host may put `text` into the clipboard: not empty, at most
/// [`MAX_HOST_CLIPBOARD_BYTES`], without a control character other than
/// tab, line feed and carriage return, and without a mark of direction or
/// a character of the block of the tags. A text with an escape, DEL, a C1
/// control or one of those is dropped as a whole rather than cleaned:
/// cleaned it would not be what the host meant, escape sequences in a
/// clipboard are the way to slip keys into whatever it is pasted into,
/// and a mark of direction shows a command in another order than it runs.
///
/// Joiners and variation selectors pass: they belong to emoji and to
/// scripts, and a heart that a user copies in an editor on a host is to
/// arrive (decided on 25 December 2026; the whole list of what does not
/// show would have refused it).
pub fn host_may_write(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_HOST_CLIPBOARD_BYTES
        && text.chars().all(|character| {
            matches!(character, '\t' | '\n' | '\r')
                || !(character.is_control() || turns_or_tags(character))
        })
}
