//! What a program on a host may put into the clipboard with OSC 52
//! (docs/SPEC.md, "Kopieren"): text the user can paste anywhere without
//! surprises. The core checks it before it tells the window, and the
//! window checks it again before it writes.

/// The most a host may put into the clipboard at once, in bytes of UTF-8
/// after decoding. More is dropped, not cut.
pub const MAX_HOST_CLIPBOARD_BYTES: usize = 1024 * 1024;

/// Whether a host may put `text` into the clipboard: not empty, at most
/// [`MAX_HOST_CLIPBOARD_BYTES`], and without a control character other
/// than tab, line feed and carriage return. A text with an escape, DEL or
/// a C1 control is dropped as a whole rather than cleaned: cleaned it
/// would not be what the host meant, and escape sequences in a clipboard
/// are the way to slip keys into whatever it is pasted into.
pub fn host_may_write(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_HOST_CLIPBOARD_BYTES
        && text
            .chars()
            .all(|c| matches!(c, '\t' | '\n' | '\r') || !c.is_control())
}
