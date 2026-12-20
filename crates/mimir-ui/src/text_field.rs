//! A text field of one line, for everything the user types outside a
//! terminal: a name, a host, a search, a secret.
//!
//! The editing rules live in [`Line`], which knows nothing of windows and is
//! tested on its own. [`TextField`] is the view around it: keys, pointer,
//! clipboard, input method and painting.
//!
//! A field may hold a secret, so a line wipes what it gives up: its text
//! lies in one place that never moves, and every byte behind the text is
//! zero. What the window system handed over as a key or as pasted text is
//! not the line's to wipe.
//!
//! The cursor moves over `char`s, not over grapheme clusters: a letter with
//! a combining accent, or a flag made of two regional indicators, takes two
//! steps. That is enough for now; grapheme clusters need a crate for Unicode
//! segmentation, and none is among the dependencies.

use std::ops::{Deref, Range};

use gpui::{
    actions, div, fill, point, prelude::*, px, relative, rgb, size, App, Bounds, ClipboardItem,
    ContentMask, Context, DispatchPhase, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, InspectorElementId,
    KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ShapedLine, SharedString, Style, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window,
};

use crate::theme::{
    m, GROUND, LINE, MONO_FONT, PAD, ROW_HEIGHT, SELECTION, TEXT, TEXT_FAINT, TEXT_LINE, TEXT_SIZE,
};

use zeroize::{Zeroize, Zeroizing};

actions!(
    text_field,
    [
        /// Moves the cursor one character to the left.
        MoveLeft,
        /// Moves the cursor one character to the right.
        MoveRight,
        /// Moves the cursor to the start of the word before it.
        MoveWordLeft,
        /// Moves the cursor to the end of the word behind it.
        MoveWordRight,
        /// Moves the cursor to the start of the text.
        MoveHome,
        /// Moves the cursor to the end of the text.
        MoveEnd,
        /// Extends the selection one character to the left.
        SelectLeft,
        /// Extends the selection one character to the right.
        SelectRight,
        /// Extends the selection to the start of the word before the cursor.
        SelectWordLeft,
        /// Extends the selection to the end of the word behind the cursor.
        SelectWordRight,
        /// Extends the selection to the start of the text.
        SelectHome,
        /// Extends the selection to the end of the text.
        SelectEnd,
        /// Selects the whole text.
        SelectAll,
        /// Removes the selection, or else the character before the cursor.
        DeleteBack,
        /// Removes the selection, or else the character behind the cursor.
        DeleteForward,
        /// Removes the selection, or else the word before the cursor.
        DeleteWordBack,
        /// Removes the selection, or else the word behind the cursor.
        DeleteWordForward,
        /// Copies the selection to the clipboard.
        Copy,
        /// Moves the selection to the clipboard.
        Cut,
        /// Puts the clipboard in the place of the selection.
        Paste,
        /// Hands the text to the owner of the field.
        Submit,
        /// Tells the owner of the field that the user gave up.
        Cancel,
    ]
);

/// The longest text a field holds, in bytes of UTF-8.
pub const MAX_BYTES: usize = 4096;

const KEY_CONTEXT: &str = "TextField";
/// What a masked field shows in the place of each character.
const BULLET: &str = "\u{2022}";
/// The width of the cursor bar in pixels.
const CURSOR_WIDTH: f32 = 1.;

/// Registers the key bindings of text fields.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("left", MoveLeft, Some(KEY_CONTEXT)),
        KeyBinding::new("right", MoveRight, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-left", MoveWordLeft, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-right", MoveWordRight, Some(KEY_CONTEXT)),
        KeyBinding::new("home", MoveHome, Some(KEY_CONTEXT)),
        KeyBinding::new("end", MoveEnd, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-left", SelectLeft, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-right", SelectRight, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-home", SelectHome, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-end", SelectEnd, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-a", SelectAll, Some(KEY_CONTEXT)),
        KeyBinding::new("backspace", DeleteBack, Some(KEY_CONTEXT)),
        // Shift is often still held after a capital letter.
        KeyBinding::new("shift-backspace", DeleteBack, Some(KEY_CONTEXT)),
        KeyBinding::new("delete", DeleteForward, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-backspace", DeleteWordBack, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-delete", DeleteWordForward, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-c", Copy, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-x", Cut, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-v", Paste, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-insert", Paste, Some(KEY_CONTEXT)),
        KeyBinding::new("enter", Submit, Some(KEY_CONTEXT)),
        KeyBinding::new("escape", Cancel, Some(KEY_CONTEXT)),
    ]);
}

/// `text` as a field takes it: one line of it, and no more than `room`
/// bytes.
///
/// A line break becomes one space, a tab becomes a space, every other
/// control character is dropped. What does not fit is left out; the cut
/// never splits a character.
fn clean(text: &str, room: usize) -> String {
    // Room for all of it from the start: what is kept is never longer
    // than what came, so the bytes are written once and never moved.
    let mut line = String::with_capacity(text.len().min(room));
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        let kept = match character {
            // The two characters that end a line on Windows are one break.
            '\r' => {
                if characters.peek() == Some(&'\n') {
                    characters.next();
                }
                ' '
            }
            '\n' | '\t' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}' => ' ',
            other if other.is_control() => continue,
            other => other,
        };
        if line.len() + kept.len_utf8() > room {
            break;
        }
        line.push(kept);
    }
    line
}

/// `text` as one line: a line break becomes one space, a tab becomes a
/// space, every other control character is dropped.
pub fn single_line(text: &str) -> String {
    clean(text, usize::MAX)
}

/// The last character boundary of `text` at or before `offset`.
fn floor_boundary(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// Where the character before `offset` starts.
fn previous(text: &str, offset: usize) -> usize {
    text[..offset]
        .char_indices()
        .next_back()
        .map_or(0, |(index, _)| index)
}

/// Where the character at `offset` ends.
fn following(text: &str, offset: usize) -> usize {
    text[offset..]
        .chars()
        .next()
        .map_or(text.len(), |character| offset + character.len_utf8())
}

/// What a character is for stepping over words and for selecting one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    /// Letters of any script, digits and the underscore.
    Word,
    Space,
    /// Punctuation, symbols, emoji.
    Other,
}

fn class(character: char) -> Class {
    if character.is_alphanumeric() || character == '_' {
        Class::Word
    } else if character.is_whitespace() {
        Class::Space
    } else {
        Class::Other
    }
}

/// Where a step to the left over a word ends: at the start of the word that
/// `offset` is in or behind.
fn word_start_before(text: &str, offset: usize) -> usize {
    let mut start = offset;
    let mut in_word = false;
    for (index, character) in text[..offset].char_indices().rev() {
        if class(character) == Class::Word {
            in_word = true;
        } else if in_word {
            break;
        }
        start = index;
    }
    start
}

/// Where a step to the right over a word ends: at the end of the word that
/// `offset` is in or before.
fn word_end_after(text: &str, offset: usize) -> usize {
    let mut end = offset;
    let mut in_word = false;
    for (index, character) in text[offset..].char_indices() {
        if class(character) == Class::Word {
            in_word = true;
        } else if in_word {
            break;
        }
        end = offset + index + character.len_utf8();
    }
    end
}

/// The byte offset in `text` of an offset counted in units of UTF-16. An
/// offset between the two halves of a character outside the BMP counts as
/// the one behind that character; an offset beyond the text as its end.
fn byte_offset_in(text: &str, utf16_offset: usize) -> usize {
    let mut units = 0;
    for (index, character) in text.char_indices() {
        if units >= utf16_offset {
            return index;
        }
        units += character.len_utf16();
    }
    text.len()
}

/// How far a text is moved to the left so that its cursor shows.
///
/// `scroll` is how far it was moved before, `cursor` where the cursor is in
/// the text, `room` how wide the place for the text is; all in pixels. The
/// text moves no further than needed, and never so far that room stays empty
/// behind its end while its start is cut off.
pub fn scroll_to_show(scroll: f32, cursor: f32, text_width: f32, room: f32) -> f32 {
    let mut scroll = scroll;
    if cursor - scroll > room {
        scroll = cursor - room;
    }
    if cursor < scroll {
        scroll = cursor;
    }
    scroll.clamp(0., (text_width - room).max(0.))
}

/// What [`Line::splice`] did.
struct Spliced {
    /// Where the new text is now.
    at: Range<usize>,
    /// Whether the text of the line is another one than before.
    changed: bool,
}

/// The text of a line, in a place of its own that never moves and is
/// never larger or smaller: [`MAX_BYTES`] bytes, of which the first `len`
/// are the text and all others are zero. A text that grows or shrinks
/// leaves no copy of itself anywhere, and what it gives up is wiped at
/// once; the whole place is wiped when the line goes.
#[derive(Clone, PartialEq, Eq)]
struct Kept {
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
    fn replace(&mut self, range: Range<usize>, new: &str) {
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
    fn clear(&mut self) {
        self.bytes.zeroize();
        self.len = 0;
    }

    /// Whether every byte behind the text is zero.
    fn nothing_behind(&self) -> bool {
        self.bytes[self.len..].iter().all(|byte| *byte == 0)
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        self.bytes.zeroize();
    }
}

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

    fn byte_range(&self, utf16: &Range<usize>) -> Range<usize> {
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

/// What a text field tells its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextFieldEvent {
    /// The user changed the text. Text that an input method is still working
    /// on counts: it is part of [`TextField::text`].
    Changed,
    /// The user pressed Enter.
    Submitted,
    /// The user pressed Escape.
    Cancelled,
}

/// What the last frame painted, for finding characters under the pointer
/// and for telling the input method where they are.
struct Painted {
    /// The text that was shaped: the text of the field or its bullets.
    shown: String,
    /// That text shaped; `None` while the field is empty.
    line: Option<ShapedLine>,
    /// Where text may show, in the window.
    bounds: Bounds<Pixels>,
    /// How far the text is moved to the left so that the cursor shows.
    scroll: Pixels,
}

impl Painted {
    /// How far from the start of the shown text the character at a byte
    /// offset into it begins.
    fn x_of(&self, shown_offset: usize) -> Pixels {
        self.line
            .as_ref()
            .map_or(px(0.), |line| line.x_for_index(shown_offset))
    }
}

/// The boundary between two characters that is closest to `x`, as a byte
/// offset into the shaped text.
fn closest_boundary(line: &ShapedLine, x: Pixels) -> usize {
    let mut closest = line.len();
    let mut distance = (line.width() - x).abs();
    for glyph in line.runs.iter().flat_map(|run| run.glyphs.iter()) {
        let here = (glyph.position.x - x).abs();
        if here < distance {
            closest = glyph.index;
            distance = here;
        }
    }
    closest
}

/// A text field of one line.
pub struct TextField {
    line: Line,
    /// Shown in a faint colour while the field is empty.
    placeholder: SharedString,
    masked: bool,
    focus_handle: FocusHandle,
    /// The left button is held after a press in the field.
    selecting: bool,
    painted: Option<Painted>,
    /// Text or selection changed with no window at hand; the next frame
    /// tells the input method.
    input_method_stale: bool,
}

impl EventEmitter<TextFieldEvent> for TextField {}

impl TextField {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            line: Line::new(),
            placeholder: "".into(),
            masked: false,
            focus_handle: cx.focus_handle(),
            selecting: false,
            painted: None,
            input_method_stale: false,
        }
    }

    pub fn text(&self) -> &str {
        self.line.text()
    }

    /// Replaces the text, cursor at the end. Does not emit `Changed` (only
    /// the user's edits do). The text is made one line and cut at
    /// [`MAX_BYTES`] like typed text.
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let text: String = text.into();
        self.line.set_text(&text);
        self.changed_without_window(cx);
    }

    /// The text shown in a faint colour while the field is empty.
    pub fn set_placeholder(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let text: SharedString = text.into();
        self.placeholder = single_line(&text).into();
        cx.notify();
    }

    /// A field for a secret: shows one bullet per character, never copies or
    /// cuts, never puts text into the primary selection.
    ///
    /// It also keeps the secret from the input method, and steps over words
    /// go to the ends of the text, so that the cursor does not tell where
    /// the words of the secret are.
    pub fn set_masked(&mut self, masked: bool, cx: &mut Context<Self>) {
        self.masked = masked;
        self.changed_without_window(cx);
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.line.select_all();
        self.changed_without_window(cx);
    }

    /// The byte offset of the cursor.
    pub fn cursor(&self) -> usize {
        self.line.cursor()
    }

    /// The selected bytes; empty if nothing is selected.
    pub fn selection(&self) -> Range<usize> {
        self.line.selection()
    }

    /// What the field shows for its text: the text itself, or one bullet
    /// for each character of a masked field. The placeholder is not part of
    /// it.
    pub fn displayed_text(&self) -> String {
        if self.masked {
            BULLET.repeat(self.line.text().chars().count())
        } else {
            self.line.text().to_owned()
        }
    }

    /// Where the character at a byte offset was painted in the last frame:
    /// a point in the window at its left edge, half way up the line. `None`
    /// before the first frame.
    pub fn position_of(&self, offset: usize) -> Option<Point<Pixels>> {
        let painted = self.painted.as_ref()?;
        let x = painted.x_of(self.shown_offset(offset));
        Some(point(
            painted.bounds.left() - painted.scroll + x,
            painted.bounds.center().y,
        ))
    }

    /// Where a byte offset into the text is in what the field shows.
    fn shown_offset(&self, offset: usize) -> usize {
        let text = self.line.text();
        let offset = floor_boundary(text, offset);
        if self.masked {
            text[..offset].chars().count() * BULLET.len()
        } else {
            offset
        }
    }

    /// Where a byte offset into what the field shows is in the text.
    fn text_offset(&self, shown_offset: usize) -> usize {
        let text = self.line.text();
        if self.masked {
            text.char_indices()
                .nth(shown_offset / BULLET.len())
                .map_or(text.len(), |(index, _)| index)
        } else {
            floor_boundary(text, shown_offset)
        }
    }

    /// The character boundary closest to a position in the window.
    fn offset_at(&self, position: Point<Pixels>) -> usize {
        let Some(painted) = &self.painted else {
            return self.line.cursor();
        };
        let Some(line) = &painted.line else {
            return 0;
        };
        let x = position.x - painted.bounds.left() + painted.scroll;
        self.text_offset(closest_boundary(line, x))
    }

    /// Where the character under a position in the window starts; behind
    /// the text it is the end of the text.
    fn character_at(&self, position: Point<Pixels>) -> usize {
        let Some(painted) = &self.painted else {
            return 0;
        };
        let Some(line) = &painted.line else {
            return 0;
        };
        let x = position.x - painted.bounds.left() + painted.scroll;
        self.text_offset(line.index_for_x(x).unwrap_or(line.len()))
    }

    /// A change that came without a window: the next frame shows it and
    /// tells the input method.
    fn changed_without_window(&mut self, cx: &mut Context<Self>) {
        self.input_method_stale = true;
        cx.notify();
    }

    /// The cursor moved or the selection changed.
    fn navigate(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
        movement: impl FnOnce(&mut Line),
    ) {
        movement(&mut self.line);
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    /// An edit by the user. The owner hears of it if the text is another one
    /// afterwards.
    fn edit(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Line) -> bool,
    ) {
        if edit(&mut self.line) {
            cx.emit(TextFieldEvent::Changed);
        }
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    /// A step over a word. In a masked field it goes to the end of the text
    /// instead: the cursor must not tell where the words of a secret are.
    fn word_step(&mut self, forward: bool, select: bool, window: &Window, cx: &mut Context<Self>) {
        let masked = self.masked;
        self.navigate(window, cx, |line| match (masked, forward) {
            (true, false) => line.move_home(select),
            (true, true) => line.move_end(select),
            (false, false) => line.move_word_left(select),
            (false, true) => line.move_word_right(select),
        });
    }

    fn move_left(&mut self, _: &MoveLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(window, cx, |line| line.move_left(false));
    }

    fn move_right(&mut self, _: &MoveRight, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(window, cx, |line| line.move_right(false));
    }

    fn move_word_left(&mut self, _: &MoveWordLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.word_step(false, false, window, cx);
    }

    fn move_word_right(&mut self, _: &MoveWordRight, window: &mut Window, cx: &mut Context<Self>) {
        self.word_step(true, false, window, cx);
    }

    fn move_home(&mut self, _: &MoveHome, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(window, cx, |line| line.move_home(false));
    }

    fn move_end(&mut self, _: &MoveEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(window, cx, |line| line.move_end(false));
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(window, cx, |line| line.move_left(true));
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(window, cx, |line| line.move_right(true));
    }

    fn select_word_left(
        &mut self,
        _: &SelectWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.word_step(false, true, window, cx);
    }

    fn select_word_right(
        &mut self,
        _: &SelectWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.word_step(true, true, window, cx);
    }

    fn select_home(&mut self, _: &SelectHome, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(window, cx, |line| line.move_home(true));
    }

    fn select_end(&mut self, _: &SelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(window, cx, |line| line.move_end(true));
    }

    fn select_all_action(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(window, cx, Line::select_all);
    }

    fn delete_back(&mut self, _: &DeleteBack, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, Line::delete_back);
    }

    fn delete_forward(&mut self, _: &DeleteForward, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, Line::delete_forward);
    }

    fn delete_word_back(
        &mut self,
        _: &DeleteWordBack,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Like the steps over words: a masked field does not tell where the
        // words of a secret are.
        let masked = self.masked;
        self.edit(window, cx, |line| {
            if masked {
                line.delete_to_start()
            } else {
                line.delete_word_back()
            }
        });
    }

    fn delete_word_forward(
        &mut self,
        _: &DeleteWordForward,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let masked = self.masked;
        self.edit(window, cx, |line| {
            if masked {
                line.delete_to_end()
            } else {
                line.delete_word_forward()
            }
        });
    }

    /// Puts the selection into the clipboard and says whether it did. A
    /// masked field never does.
    fn copy_selection(&self, cx: &mut Context<Self>) -> bool {
        if self.masked {
            return false;
        }
        let selected = self.line.selected_text();
        if selected.is_empty() {
            return false;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(selected.to_owned()));
        true
    }

    fn copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        self.copy_selection(cx);
    }

    /// Nothing is removed that did not reach the clipboard.
    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.copy_selection(cx) {
            self.edit(window, cx, Line::delete_selection);
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.edit(window, cx, |line| line.insert(&text));
        }
    }

    fn submit(&mut self, _: &Submit, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextFieldEvent::Submitted);
    }

    fn cancel(&mut self, _: &Cancel, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextFieldEvent::Cancelled);
    }

    /// A selection made with the pointer goes to the primary selection, as
    /// in a terminal pane. A masked field keeps its text to itself.
    fn selection_finished(&self, cx: &mut Context<Self>) {
        if self.masked {
            return;
        }
        let selected = self.line.selected_text();
        if !selected.is_empty() {
            cx.write_to_primary(ClipboardItem::new_string(selected.to_owned()));
        }
    }

    /// A press of the left button: one click places the cursor (with shift
    /// it extends the selection) and starts a drag, two select a word,
    /// three the whole text.
    fn left_pressed(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.click_count {
            0 | 1 => {
                let offset = self.offset_at(event.position);
                self.line.move_to(offset, event.modifiers.shift);
                self.selecting = true;
            }
            2 if !self.masked => {
                let offset = self.character_at(event.position);
                self.line.select_word_at(offset);
                self.selection_finished(cx);
            }
            // In a masked field the second click already takes everything:
            // it must not tell where the words of a secret are.
            _ => {
                self.line.select_all();
                self.selection_finished(cx);
            }
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    /// A press of the middle button pastes what is selected, in any
    /// program, where the pointer is.
    fn middle_pressed(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let offset = self.offset_at(event.position);
        let text = cx.read_from_primary().and_then(|item| item.text());
        self.edit(window, cx, |line| {
            line.move_to(offset, false);
            text.is_some_and(|text| line.insert(&text))
        });
    }

    /// The pointer moved with the left button held.
    fn dragged(&mut self, position: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        if !self.selecting {
            return;
        }
        let offset = self.offset_at(position);
        self.navigate(window, cx, |line| line.move_to(offset, true));
    }

    /// The left button was let go.
    fn released(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.selecting) {
            self.selection_finished(cx);
        }
    }
}

impl Focusable for TextField {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// What an input method asks of the field and does to it. Its offsets count
/// units of UTF-16.
impl EntityInputHandler for TextField {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        // A secret is not handed to the input method.
        if self.masked {
            return None;
        }
        let (text, range) = self.line.text_in_utf16(range_utf16);
        *adjusted_range = Some(range);
        Some(text.to_owned())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.line.selection_utf16(),
            reversed: self.line.cursor() < self.line.anchor(),
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.line.marked_utf16()
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.line.unmark();
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit(window, cx, |line| line.replace_utf16(range_utf16, text));
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit(window, cx, |line| {
            line.mark_utf16(range_utf16, new_text, new_selected_range_utf16)
        });
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let painted = self.painted.as_ref()?;
        // Between an edit and the next frame the positions are those of
        // another text.
        if painted.shown != self.displayed_text() {
            return None;
        }
        let range = self.line.byte_range(&range_utf16);
        let left = element_bounds.left() - painted.scroll;
        Some(Bounds::from_corners(
            point(
                left + painted.x_of(self.shown_offset(range.start)),
                element_bounds.top(),
            ),
            point(
                left + painted.x_of(self.shown_offset(range.end)),
                element_bounds.bottom(),
            ),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, element_bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let painted = self.painted.as_ref()?;
        if !painted.bounds.contains(&position) || painted.shown != self.displayed_text() {
            return None;
        }
        Some(self.line.utf16_offset(self.offset_at(position)))
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate(window, cx, |line| line.select_utf16(range_utf16));
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.line.len_utf16())
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Focus is quiet: the field with the keyboard has a brighter border,
        // nothing else changes.
        let border = if self.focus_handle.is_focused(window) {
            TEXT
        } else {
            LINE
        };
        div()
            .debug_selector(|| "text-field".into())
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::move_left))
            .on_action(cx.listener(Self::move_right))
            .on_action(cx.listener(Self::move_word_left))
            .on_action(cx.listener(Self::move_word_right))
            .on_action(cx.listener(Self::move_home))
            .on_action(cx.listener(Self::move_end))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::select_all_action))
            .on_action(cx.listener(Self::delete_back))
            .on_action(cx.listener(Self::delete_forward))
            .on_action(cx.listener(Self::delete_word_back))
            .on_action(cx.listener(Self::delete_word_forward))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::cancel))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::left_pressed))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::middle_pressed))
            .w_full()
            .h(m(ROW_HEIGHT))
            .px(m(PAD))
            .flex()
            .items_center()
            .cursor_text()
            .bg(rgb(GROUND))
            .border_1()
            .border_color(rgb(border))
            .font_family(MONO_FONT)
            .text_size(m(TEXT_SIZE))
            .line_height(m(TEXT_LINE))
            .text_color(rgb(TEXT))
            .child(FieldElement { field: cx.entity() })
    }
}

/// The runs of a shaped text: one, or up to three with the text that an
/// input method still works on underlined.
fn runs(plain: TextRun, marked: Option<Range<usize>>) -> Vec<TextRun> {
    let marked = marked.filter(|marked| !marked.is_empty() && marked.end <= plain.len);
    let Some(marked) = marked else {
        return vec![plain];
    };
    let before = TextRun {
        len: marked.start,
        ..plain.clone()
    };
    let underlined = TextRun {
        len: marked.len(),
        underline: Some(UnderlineStyle {
            thickness: px(1.),
            color: Some(plain.color),
            wavy: false,
        }),
        ..plain.clone()
    };
    let after = TextRun {
        len: plain.len - marked.end,
        ..plain
    };
    [before, underlined, after]
        .into_iter()
        .filter(|run| run.len > 0)
        .collect()
}

/// Paints the text of a field, its selection and its cursor, and takes the
/// input method and the pointer for it.
struct FieldElement {
    field: Entity<TextField>,
}

struct FieldPrepaint {
    /// The text that `text` is the shape of.
    shown: String,
    /// `None` while the field is empty.
    text: Option<ShapedLine>,
    /// Only while the field is empty.
    placeholder: Option<ShapedLine>,
    scroll: Pixels,
    selection: Option<Bounds<Pixels>>,
    /// Only with the keyboard.
    cursor: Option<Bounds<Pixels>>,
}

impl Element for FieldElement {
    type RequestLayoutState = ();
    type PrepaintState = FieldPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        // As wide as the field lets it be, one line high: the line of the
        // text size the window is drawn at.
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = m(TEXT_LINE).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let field = self.field.read(cx);
        let shown = field.displayed_text();
        let cursor = field.shown_offset(field.line.cursor());
        let selected = field.line.selection();
        let selected = field.shown_offset(selected.start)..field.shown_offset(selected.end);
        let marked = field
            .line
            .marked()
            .map(|marked| field.shown_offset(marked.start)..field.shown_offset(marked.end));
        let scroll = field
            .painted
            .as_ref()
            .map_or(px(0.), |painted| painted.scroll);
        let focused = field.focus_handle.is_focused(window);
        let placeholder = field.placeholder.clone();

        // Font, size and colour come from the style of the field.
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let plain = TextRun {
            len: shown.len(),
            font: style.font(),
            color: style.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let (text, placeholder) = if !shown.is_empty() {
            let runs = runs(plain, marked);
            let text = window.text_system().shape_line(
                SharedString::from(shown.clone()),
                font_size,
                &runs,
                None,
            );
            (Some(text), None)
        } else if !placeholder.is_empty() {
            let run = TextRun {
                len: placeholder.len(),
                color: rgb(TEXT_FAINT).into(),
                ..plain
            };
            let placeholder = window
                .text_system()
                .shape_line(placeholder, font_size, &[run], None);
            (None, Some(placeholder))
        } else {
            (None, None)
        };

        let x_of = |offset: usize| {
            text.as_ref()
                .map_or(px(0.), |line| line.x_for_index(offset))
        };
        let width = text.as_ref().map_or(px(0.), |line| line.width());
        // The cursor at the end of the text still has to show.
        let room = (bounds.size.width - px(CURSOR_WIDTH)).max(px(0.));
        let scroll = px(scroll_to_show(
            f32::from(scroll),
            f32::from(x_of(cursor)),
            f32::from(width),
            f32::from(room),
        ));
        let left = bounds.left() - scroll;
        let selection = (!selected.is_empty()).then(|| {
            Bounds::from_corners(
                point(left + x_of(selected.start), bounds.top()),
                point(left + x_of(selected.end), bounds.bottom()),
            )
        });
        let cursor = focused.then(|| {
            Bounds::new(
                point(left + x_of(cursor), bounds.top()),
                size(px(CURSOR_WIDTH), bounds.size.height),
            )
        });
        FieldPrepaint {
            shown,
            text,
            placeholder,
            scroll,
            selection,
            cursor,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.field.read(cx).focus_handle.clone();
        // Typed text and the input method reach the field through this; it
        // only counts while the field has the keyboard.
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.field.clone()),
            cx,
        );

        // The element is one line high.
        let line_height = bounds.size.height;
        let scroll = prepaint.scroll;
        // Nothing clips to the element by itself, and scrolled text is
        // wider than the field.
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            // Back to front: selection, text, cursor.
            if let Some(selection) = prepaint.selection {
                window.paint_quad(fill(selection, rgb(SELECTION)));
            }
            if let Some(text) = &prepaint.text {
                let origin = point(bounds.left() - scroll, bounds.top());
                let _ = text.paint(origin, line_height, TextAlign::Left, None, window, cx);
            } else if let Some(placeholder) = &prepaint.placeholder {
                let _ = placeholder.paint(
                    bounds.origin,
                    line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
            if let Some(cursor) = prepaint.cursor {
                window.paint_quad(fill(cursor, rgb(TEXT)));
            }
        });

        // Hands the geometry to the field without `cx.notify()`: this
        // records where the text is, it does not change what is shown.
        let painted = Painted {
            shown: std::mem::take(&mut prepaint.shown),
            line: prepaint.text.take(),
            bounds,
            scroll,
        };
        let stale = self.field.update(cx, |field, _| {
            field.painted = Some(painted);
            std::mem::take(&mut field.input_method_stale)
        });
        if stale {
            window.notify_text_input_changed(&focus_handle);
        }

        // Mouse listeners are window-wide and live for one frame. The press
        // is taken by the field itself, which is larger than its text; a
        // drag goes on outside of it, so move and release are taken here
        // without a test for the place.
        window.on_mouse_event({
            let field = self.field.clone();
            move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || !field.read(cx).selecting {
                    return;
                }
                field.update(cx, |field, cx| {
                    if event.pressed_button == Some(MouseButton::Left) {
                        field.dragged(event.position, window, cx);
                    } else {
                        // The release happened where the window did not see it.
                        field.released(cx);
                    }
                });
            }
        });
        window.on_mouse_event({
            let field = self.field.clone();
            move |event: &MouseUpEvent, phase, _window, cx| {
                if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                    field.update(cx, |field, cx| field.released(cx));
                }
            }
        });
    }
}
