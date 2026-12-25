//! The buffer of a line, wiped behind what leaves it.

use super::*;

/// What [`Line::splice`] did.
pub(super) struct Spliced {
    /// Where the new text is now.
    pub(super) at: Range<usize>,
    /// Whether the text of the line is another one than before.
    pub(super) changed: bool,
}

/// The text of a line, in a place of its own that never moves and is
/// never larger or smaller: [`MAX_BYTES`] bytes, of which the first `len`
/// are the text and all others are zero. A text that grows or shrinks
/// leaves no copy of itself anywhere, and what it gives up is wiped at
/// once; the whole place is wiped when the line goes.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Kept {
    bytes: Box<[u8; MAX_BYTES]>,
    len: usize,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            bytes: Box::new([0; MAX_BYTES]),
            len: 0,
        }
    }
}

impl Deref for Kept {
    type Target = str;

    fn deref(&self) -> &str {
        // Only whole characters are ever written, so this is text. If it
        // were not, the line would show nothing rather than something
        // that is not what was typed.
        std::str::from_utf8(&self.bytes[..self.len]).unwrap_or_default()
    }
}

impl Kept {
    /// Puts `new` in the place of `range`, which lies on character
    /// boundaries, and wipes what the text no longer reaches. `new` has
    /// to fit; what does not is left out by whoever calls.
    pub(super) fn replace(&mut self, range: Range<usize>, new: &str) {
        if range.start > range.end || range.end > self.len {
            return;
        }
        let (old_len, tail) = (self.len, self.len - range.end);
        let new_len = range.start + new.len() + tail;
        if new_len > MAX_BYTES {
            return;
        }
        self.bytes
            .copy_within(range.end..old_len, range.start + new.len());
        self.bytes[range.start..range.start + new.len()].copy_from_slice(new.as_bytes());
        self.len = new_len;
        if new_len < old_len {
            self.bytes[new_len..old_len].zeroize();
        }
    }

    /// Wipes the whole text.
    pub(super) fn clear(&mut self) {
        self.bytes.zeroize();
        self.len = 0;
    }

    /// Whether every byte behind the text is zero.
    pub(super) fn nothing_behind(&self) -> bool {
        self.bytes[self.len..].iter().all(|byte| *byte == 0)
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        self.bytes.zeroize();
    }
}
