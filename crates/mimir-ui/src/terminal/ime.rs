//! Text from an input method in a terminal pane (`docs/SPEC.md`,
//! "Eingabemethoden (IME, Compose, tote Tasten)"; finding P5 of the audit
//! of portability).
//!
//! GPUI hands text that an input method commits (`zwp_text_input_v3`, XIM,
//! a compose sequence that was broken off, a dead key without a letter that
//! fits) to the input handler of the focused element and to nothing else:
//! a pane without one lost it. The handler here is that of the pane.
//!
//! - Committed text leaves the pane as the event a key press makes
//!   ([`TerminalViewEvent::Input`]), so that the owner's rules for typed
//!   input hold for it without a second way to the program. It answers no
//!   question of the pane. Text with a control character in it, or longer
//!   than [`MAX_TYPED`], is a paste and goes the way of one.
//! - Text that is still being composed is kept here, painted at the cell
//!   of the cursor and never sent.
//! - The input method learns nothing of what the pane shows: only its own
//!   text and the rectangle of the cursor's cell.
//!
//! A key the pane took as a key press never comes a second time as text:
//! GPUI's Linux windows hand the text of a key to the input handler only
//! when the key-down was not handled
//! (`gpui_platform_linux-0.3.0/src/linux/wayland/window.rs:1619-1641`,
//! `x11/window.rs:1217-1243`; in tests `gpui-0.3.0/src/window.rs:6563-6584`),
//! and `TerminalView::key_down` stops every key it makes input of.
//!
//! The handler is Mimir's own and not GPUI's `ElementInputHandler`: that
//! one says of every view that takes text that it wants printable keys
//! through the input method first (`gpui-0.3.0/src/input.rs`,
//! `prefers_ime_for_printable_keys`), which a terminal must not: its keys
//! go to the program as keys.

use std::ops::Range;

use gpui::{
    fill, point, px, rgb, size, App, Bounds, ClipboardItem, Context, Entity, Focusable, Font,
    InputHandler, Pixels, Point, SharedString, TextAlign, TextRun, UTF16Selection,
    UnderlineStyle, Window,
};

use super::{TerminalView, TerminalViewEvent, FOREGROUND};
use crate::theme;

/// The most bytes of committed text that count as typed. More is a paste.
pub const MAX_TYPED: usize = 4096;
/// The most characters of text being composed that are kept and shown.
const MAX_PREEDIT: usize = 256;
/// Behind the text being composed, so that it stands off from the cells
/// it covers.
const PREEDIT_BACKGROUND: u32 = theme::SURFACE_RAISED;

impl TerminalView {
    /// The text an input method is composing, as the pane shows it.
    pub fn preedit(&self) -> Option<&str> {
        self.preedit.as_deref()
    }

    /// Whether text of an input method would reach the program now: not
    /// while a question of the pane waits for its answer.
    pub fn takes_text(&self) -> bool {
        !self.asks_before_login()
            && self.close_question.is_none()
            && self.held_back_paste.is_none()
    }

    /// Takes text an input method committed. It is typed input, by the
    /// rules of a key that is no answer to anything: see the head of this
    /// module.
    pub fn commit_text(&mut self, text: &str, window: &Window, cx: &mut Context<Self>) {
        // What was being composed is over, whatever becomes of the text.
        if self.preedit.take().is_some() {
            cx.notify();
        }
        if text.is_empty() {
            return;
        }
        // Text for the field of the search is not for the program.
        let in_search = self
            .search
            .as_ref()
            .is_some_and(|open| open.field.focus_handle(cx).is_focused(window));
        if in_search {
            return;
        }
        if self.menu.take().is_some() {
            cx.notify();
        }
        if self.asks_before_login() {
            // As a key that came before the question had stood: it was
            // meant for something else, and the rest begins anew. And as
            // every key that is no answer: the keyboard is back on
            // "Cancel".
            if !self.login_question_seen(cx) {
                self.login_question_disturbed(cx);
            }
            if let Some(question) = &mut self.way_question {
                question.connect = false;
            }
            cx.notify();
            return;
        }
        if !self.takes_text() {
            return;
        }
        // A line break or an escape in it, or more than anybody types at
        // once: the rules of a paste decide, not those of a key.
        if text.len() > MAX_TYPED || text.chars().any(char::is_control) {
            self.request_paste(Some(text.to_owned()), cx);
            return;
        }
        if self.terminal.display_offset() != 0 {
            self.terminal.scroll_to_bottom();
            cx.notify();
        }
        cx.emit(TerminalViewEvent::Input(text.as_bytes().to_vec()));
    }

    /// Keeps the text an input method is composing, to show it. Nothing of
    /// it is sent. Control characters in it are shown as spaces.
    pub fn set_preedit(&mut self, text: &str, cx: &mut Context<Self>) {
        let shown: String = text
            .chars()
            .take(MAX_PREEDIT)
            .map(|character| {
                if character.is_control() {
                    ' '
                } else {
                    character
                }
            })
            .collect();
        let next = (!shown.is_empty() && self.takes_text()).then_some(shown);
        if self.preedit != next {
            self.preedit = next;
            cx.notify();
        }
    }

    /// Drops the text being composed.
    pub fn clear_preedit(&mut self, cx: &mut Context<Self>) {
        if self.preedit.take().is_some() {
            cx.notify();
        }
    }

    /// The text being composed for a frame of a pane that has the keyboard
    /// or has not: a pane without the keyboard composes nothing.
    pub(super) fn preedit_for_frame(&mut self, focused: bool) -> Option<String> {
        if !focused {
            self.preedit = None;
        }
        self.preedit.clone()
    }

    /// The length of the text being composed in UTF-16 units, which is how
    /// input methods count.
    fn preedit_units(&self) -> usize {
        self.preedit
            .as_deref()
            .map_or(0, |text| text.encode_utf16().count())
    }

    /// Row and column, in the view, of the cell where text is composed:
    /// the cursor's, whether the program shows its cursor or not; the cell
    /// at the lower left while the cursor is not in view.
    pub(super) fn input_cell(&self) -> (usize, usize) {
        let cursor = self.terminal.cursor();
        let lines = self.terminal.screen_lines();
        let row = cursor.line + self.terminal.display_offset() as i32;
        if (0..lines as i32).contains(&row) {
            (row as usize, cursor.column)
        } else {
            (lines.saturating_sub(1), 0)
        }
    }

    /// The rectangle of that cell in the window, for the window of the
    /// input method's candidates. `None` before the pane was painted.
    pub fn input_method_area(&self) -> Option<Bounds<Pixels>> {
        let geometry = self.geometry?;
        let (row, column) = self.input_cell();
        Some(Bounds::new(
            point(
                geometry.bounds.origin.x + geometry.cell_width * column,
                geometry.bounds.origin.y + geometry.line_height * row,
            ),
            size(geometry.cell_width, geometry.line_height),
        ))
    }
}

/// The input handler of a pane; registered in every frame while the pane
/// has the keyboard.
pub(super) struct PaneInput {
    pub(super) view: Entity<TerminalView>,
}

impl InputHandler for PaneInput {
    /// The caret stands behind the text being composed. There is no
    /// document: the positions count in that text alone.
    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<UTF16Selection> {
        let end = self.view.read(cx).preedit_units();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(&mut self, _window: &mut Window, cx: &mut App) -> Option<Range<usize>> {
        let end = self.view.read(cx).preedit_units();
        (end > 0).then_some(0..end)
    }

    /// Nothing the pane shows is given to the input method.
    fn text_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        _adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<String> {
        None
    }

    fn replace_text_in_range(
        &mut self,
        _replacement_range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.view
            .update(cx, |view, cx| view.commit_text(text, window, cx));
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range_utf16: Option<Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut App,
    ) {
        self.view
            .update(cx, |view, cx| view.set_preedit(new_text, cx));
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut App) {
        self.view.update(cx, |view, cx| view.clear_preedit(cx));
    }

    /// A paste the platform hands to the handler is a paste: without this
    /// it would be typed.
    fn paste(&mut self, item: ClipboardItem, _window: &mut Window, cx: &mut App) {
        self.view
            .update(cx, |view, cx| view.request_paste(item.text(), cx));
    }

    /// Whatever range is asked for: the cell where text is composed.
    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<Bounds<Pixels>> {
        self.view.read(cx).input_method_area()
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<usize> {
        None
    }

    fn accepts_text_input(&mut self, _window: &mut Window, cx: &mut App) -> bool {
        self.view.read(cx).takes_text()
    }
}

/// Paints the text being composed over the cells from `cell` on,
/// underlined, moved to the left as far as it must to stay in `pane`.
pub(super) fn paint_preedit(
    text: &str,
    cell: Bounds<Pixels>,
    pane: Bounds<Pixels>,
    font: Font,
    font_size: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    let run = TextRun {
        len: text.len(),
        font,
        color: rgb(FOREGROUND).into(),
        background_color: None,
        underline: Some(UnderlineStyle {
            thickness: px(1.),
            color: None,
            wavy: false,
        }),
        strikethrough: None,
    };
    let shaped = window.text_system().shape_line(
        SharedString::from(text.to_owned()),
        font_size,
        &[run],
        None,
    );
    let width = if shaped.width > cell.size.width {
        shaped.width
    } else {
        cell.size.width
    };
    let mut left = cell.origin.x;
    if left + width > pane.right() {
        left = pane.right() - width;
    }
    if left < pane.left() {
        left = pane.left();
    }
    let origin = point(left, cell.origin.y);
    window.paint_quad(fill(
        Bounds::new(origin, size(width, cell.size.height)),
        rgb(PREEDIT_BACKGROUND),
    ));
    let _ = shaped.paint(origin, cell.size.height, TextAlign::Left, None, window, cx);
}
