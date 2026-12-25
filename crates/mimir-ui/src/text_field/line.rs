//! The line behind a field: its text, cursor and selection.

use super::*;

/// One line of text with a cursor and a selection, and the rules for
/// editing it. All offsets are bytes of UTF-8 on character boundaries.
///
/// The methods that edit return whether the text is another one afterwards.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Line {
    text: Kept,
    /// The end of the selection that moves.
    cursor: usize,
    /// The end of the selection that stays; equal to `cursor` if nothing is
    /// selected.
    anchor: usize,
    /// The text an input method is still working on.
    marked: Option<Range<usize>>,
}

/// A line may hold a secret: its text is never printed.
impl std::fmt::Debug for Line {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Line")
            .field("bytes", &self.text.len())
            .field("cursor", &self.cursor)
            .field("anchor", &self.anchor)
            .field("marked", &self.marked)
            .finish()
    }
}

impl Line {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether nothing of a text that was here is left behind the text
    /// that is here now: every byte the line keeps beyond it is zero.
    /// This holds after every edit; it is here so that tests can say so.
    #[doc(hidden)]
    pub fn nothing_behind_its_text(&self) -> bool {
        self.text.nothing_behind()
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn anchor(&self) -> usize {
        self.anchor
    }

    /// The selected bytes; empty if nothing is selected.
    pub fn selection(&self) -> Range<usize> {
        self.cursor.min(self.anchor)..self.cursor.max(self.anchor)
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection()]
    }

    /// The text an input method is still working on.
    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    /// Replaces the whole text; the cursor is at its end. The text is made
    /// one line and cut at the limit like any other.
    pub fn set_text(&mut self, text: &str) {
        // The copy that was made one line is wiped when it has been
        // written down.
        let new = Zeroizing::new(clean(text, MAX_BYTES));
        self.text.clear();
        self.text.replace(0..0, &new);
        self.cursor = self.text.len();
        self.anchor = self.cursor;
        self.marked = None;
    }

    /// Puts `text` in the place of `range`; the cursor is behind it
    /// afterwards, and nothing is selected or marked.
    ///
    /// `None` if there is text to put in but nothing of it can go in,
    /// because it has no room or consists of control characters only. Then
    /// nothing happens at all, and a selection stays as it is.
    fn splice(&mut self, range: Range<usize>, text: &str) -> Option<Spliced> {
        let room = MAX_BYTES.saturating_sub(self.text.len() - range.len());
        let new = Zeroizing::new(clean(text, room));
        if new.is_empty() && !text.is_empty() {
            return None;
        }
        let changed = self.text[range.clone()] != **new;
        self.text.replace(range.clone(), &new);
        self.cursor = range.start + new.len();
        self.anchor = self.cursor;
        self.marked = None;
        Some(Spliced {
            at: range.start..self.cursor,
            changed,
        })
    }

    /// Types or pastes `text`: it replaces the selection.
    pub fn insert(&mut self, text: &str) -> bool {
        let selection = self.selection();
        self.splice(selection, text)
            .is_some_and(|spliced| spliced.changed)
    }

    /// Removes the selection, or else what lies between the cursor and `to`.
    fn delete_to(&mut self, to: usize) -> bool {
        let range = if self.cursor == self.anchor {
            self.cursor.min(to)..self.cursor.max(to)
        } else {
            self.selection()
        };
        self.splice(range, "")
            .is_some_and(|spliced| spliced.changed)
    }

    pub fn delete_selection(&mut self) -> bool {
        self.delete_to(self.cursor)
    }

    /// Backspace: the selection, or else the character before the cursor.
    pub fn delete_back(&mut self) -> bool {
        self.delete_to(previous(&self.text, self.cursor))
    }

    /// Delete: the selection, or else the character behind the cursor.
    pub fn delete_forward(&mut self) -> bool {
        self.delete_to(following(&self.text, self.cursor))
    }

    /// The selection, or else back to the start of the word.
    pub fn delete_word_back(&mut self) -> bool {
        self.delete_to(word_start_before(&self.text, self.cursor))
    }

    /// The selection, or else on to the end of the word.
    pub fn delete_word_forward(&mut self) -> bool {
        self.delete_to(word_end_after(&self.text, self.cursor))
    }

    /// The selection, or else everything before the cursor.
    pub fn delete_to_start(&mut self) -> bool {
        self.delete_to(0)
    }

    /// The selection, or else everything behind the cursor.
    pub fn delete_to_end(&mut self) -> bool {
        self.delete_to(self.text.len())
    }

    /// Puts the cursor at `offset`; with `select` the selection reaches from
    /// where it began to there.
    fn place(&mut self, offset: usize, select: bool) {
        self.cursor = offset;
        if !select {
            self.anchor = offset;
        }
    }

    /// One character to the left. Without `select`, a selection is given up
    /// and the cursor stays at its left edge.
    pub fn move_left(&mut self, select: bool) {
        let target = if select || self.cursor == self.anchor {
            previous(&self.text, self.cursor)
        } else {
            self.selection().start
        };
        self.place(target, select);
    }

    /// One character to the right. Without `select`, a selection is given up
    /// and the cursor stays at its right edge.
    pub fn move_right(&mut self, select: bool) {
        let target = if select || self.cursor == self.anchor {
            following(&self.text, self.cursor)
        } else {
            self.selection().end
        };
        self.place(target, select);
    }

    /// To the start of the word the cursor is in or behind.
    pub fn move_word_left(&mut self, select: bool) {
        self.place(word_start_before(&self.text, self.cursor), select);
    }

    /// To the end of the word the cursor is in or before.
    pub fn move_word_right(&mut self, select: bool) {
        self.place(word_end_after(&self.text, self.cursor), select);
    }

    pub fn move_home(&mut self, select: bool) {
        self.place(0, select);
    }

    pub fn move_end(&mut self, select: bool) {
        self.place(self.text.len(), select);
    }

    /// To the character boundary at or before `offset`.
    pub fn move_to(&mut self, offset: usize, select: bool) {
        self.place(floor_boundary(&self.text, offset), select);
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.cursor = self.text.len();
    }

    /// Selects `range`; the cursor is at its end.
    pub fn select(&mut self, range: Range<usize>) {
        self.anchor = floor_boundary(&self.text, range.start);
        self.cursor = floor_boundary(&self.text, range.end);
    }

    /// Selects the word that the character at `offset` belongs to, or the
    /// run of blanks or of other characters if it is no part of a word. At
    /// the end of the text it is the last character that counts.
    pub fn select_word_at(&mut self, offset: usize) {
        let offset = floor_boundary(&self.text, offset);
        let at = if offset == self.text.len() {
            previous(&self.text, offset)
        } else {
            offset
        };
        let Some(kind) = self.text[at..].chars().next().map(class) else {
            return;
        };
        let start = self.text[..at]
            .char_indices()
            .rev()
            .take_while(|(_, character)| class(*character) == kind)
            .last()
            .map_or(at, |(index, _)| index);
        let end = self.text[at..]
            .char_indices()
            .find(|(_, character)| class(*character) != kind)
            .map_or(self.text.len(), |(index, _)| at + index);
        self.anchor = start;
        self.cursor = end;
    }

    /// A byte offset counted in units of UTF-16, as input methods count.
    pub fn utf16_offset(&self, offset: usize) -> usize {
        self.text[..floor_boundary(&self.text, offset)]
            .encode_utf16()
            .count()
    }

    /// The byte offset of an offset counted in units of UTF-16. An offset
    /// between the two halves of a character outside the BMP counts as the
    /// one behind that character; an offset beyond the text as its end.
    pub fn byte_offset(&self, utf16_offset: usize) -> usize {
        byte_offset_in(&self.text, utf16_offset)
    }

    /// The length of the text in units of UTF-16.
    pub fn len_utf16(&self) -> usize {
        self.text.encode_utf16().count()
    }

    pub(super) fn byte_range(&self, utf16: &Range<usize>) -> Range<usize> {
        let start = self.byte_offset(utf16.start);
        start..self.byte_offset(utf16.end).max(start)
    }

    fn utf16_range(&self, range: &Range<usize>) -> Range<usize> {
        self.utf16_offset(range.start)..self.utf16_offset(range.end)
    }

    /// The selection in units of UTF-16.
    pub fn selection_utf16(&self) -> Range<usize> {
        self.utf16_range(&self.selection())
    }

    /// The marked text in units of UTF-16.
    pub fn marked_utf16(&self) -> Option<Range<usize>> {
        self.marked.as_ref().map(|marked| self.utf16_range(marked))
    }

    /// Selects a range given in units of UTF-16.
    pub fn select_utf16(&mut self, utf16: Range<usize>) {
        let range = self.byte_range(&utf16);
        self.select(range);
    }

    /// The text in a range given in units of UTF-16, and the range it
    /// really covers: whole characters, inside the text.
    pub fn text_in_utf16(&self, utf16: Range<usize>) -> (&str, Range<usize>) {
        let range = self.byte_range(&utf16);
        (&self.text[range.clone()], self.utf16_range(&range))
    }

    /// What an input method replaces: the range it names, or else the text
    /// it has marked, or else the selection.
    fn input_range(&self, utf16: Option<Range<usize>>) -> Range<usize> {
        utf16
            .map(|utf16| self.byte_range(&utf16))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection())
    }

    /// An input method puts in text for good.
    pub fn replace_utf16(&mut self, utf16: Option<Range<usize>>, text: &str) -> bool {
        let range = self.input_range(utf16);
        self.splice(range, text)
            .is_some_and(|spliced| spliced.changed)
    }

    /// An input method puts in text it is still working on. That text is
    /// marked; `selected_utf16` is the selection inside it, counted from its
    /// start. Empty text ends the marking.
    pub fn mark_utf16(
        &mut self,
        utf16: Option<Range<usize>>,
        text: &str,
        selected_utf16: Option<Range<usize>>,
    ) -> bool {
        let range = self.input_range(utf16);
        let Some(spliced) = self.splice(range, text) else {
            return false;
        };
        let piece = &self.text[spliced.at.clone()];
        let selected = selected_utf16.map_or(piece.len()..piece.len(), |selected| {
            let start = byte_offset_in(piece, selected.start);
            start..byte_offset_in(piece, selected.end).max(start)
        });
        self.anchor = spliced.at.start + selected.start;
        self.cursor = spliced.at.start + selected.end;
        let changed = spliced.changed;
        self.marked = (!spliced.at.is_empty()).then_some(spliced.at);
        changed
    }

    /// The input method is done; the marked text stays as ordinary text.
    pub fn unmark(&mut self) {
        self.marked = None;
    }
}
