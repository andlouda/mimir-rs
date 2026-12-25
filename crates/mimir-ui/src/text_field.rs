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

mod element;
mod input;
mod kept;
mod line;
mod text;

use element::FieldElement;
use kept::{Kept, Spliced};
pub use line::Line;
use text::{
    byte_offset_in, class, clean, floor_boundary, following, previous, word_end_after,
    word_start_before,
};
pub use text::{scroll_to_show, single_line};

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
