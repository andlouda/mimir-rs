//! Mimir's own handler between the parser and the grid of the library.
//!
//! Everything the parser makes of the output arrives here first and is
//! passed on to the grid. This is the one place where what a program can
//! make the grid keep has a limit (findings T-1 and T-2 of the audit of the
//! terminal of 24 December 2026, R1 of the audit of robustness of the same
//! day): characters without width in a cell. The numbers stand in
//! [`crate::limits`].
//!
//! What cannot have its limit here: the count of a repeat, which the
//! parser carries out itself by calling `input` that many times, and the
//! length of a control string, which the parser keeps before it tells
//! anybody. Both are limited before the parser, in [`crate::sieve`].
//!
//! The trait of the library (`vte::ansi::Handler`, 0.15.0) gives every one
//! of its methods an empty body. A method that is missing here is therefore
//! not an error but an order of the program that silently does nothing: an
//! update of the library that adds a method needs a line here.

use alacritty_terminal::event::EventListener;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::Term;
use alacritty_terminal::vte::ansi::cursor_icon::CursorIcon;
use alacritty_terminal::vte::ansi::{
    Attr, CharsetIndex, ClearMode, CursorShape, CursorStyle, Handler, Hyperlink, KeyboardModes,
    KeyboardModesApplyBehavior, LineClearMode, Mode, ModifyOtherKeys, PrivateMode, Rgb,
    ScpCharPath, ScpUpdateMode, StandardCharset, TabulationClearMode,
};

use crate::limits::MAX_MARKS;

/// The grid of the library with Mimir's limits before it.
pub(crate) struct Guard<'a, L: EventListener> {
    term: &'a mut Term<L>,
}

impl<'a, L: EventListener> Guard<'a, L> {
    pub(crate) fn new(term: &'a mut Term<L>) -> Self {
        Self { term }
    }

    /// Where the library puts a character without width that comes now
    /// (`Term::input`, 0.26.0): onto the cell before the cursor, onto the
    /// cursor's own while the row is full, and onto the first cell of a
    /// wide character.
    fn cell_for_marks(&self) -> (Line, Column) {
        let cursor = &self.term.grid().cursor;
        let line = cursor.point.line;
        let mut column = cursor.point.column;
        if !cursor.input_needs_wrap {
            column.0 = column.0.saturating_sub(1);
        }
        if self.term.grid()[line][column]
            .flags
            .contains(Flags::WIDE_CHAR_SPACER)
        {
            column.0 = column.0.saturating_sub(1);
        }
        (line, column)
    }
}

/// Passes the calls on that need no limit.
macro_rules! pass_on {
    ($($name:ident($($argument:ident: $kind:ty),*);)*) => {
        $(
            fn $name(&mut self, $($argument: $kind),*) {
                Handler::$name(&mut *self.term, $($argument),*)
            }
        )*
    };
}

impl<L: EventListener> Handler for Guard<'_, L> {
    /// A character. Whether it has a width the library decides, and a
    /// character without one is added to a cell that is there already. So
    /// the cell is looked at before and after: one that was full is cut
    /// back to [`MAX_MARKS`] at once. Between two calls no cell holds
    /// more, however the characters arrive: written out, or repeated
    /// (`CSI n b` calls this once for every repeat).
    fn input(&mut self, character: char) {
        let (line, column) = self.cell_for_marks();
        let marks = |term: &Term<L>| {
            term.grid()[line][column]
                .zerowidth()
                .map_or(0, <[char]>::len)
        };
        let full = marks(self.term) >= MAX_MARKS;
        Handler::input(&mut *self.term, character);
        if full && marks(self.term) > MAX_MARKS {
            let cell = &mut self.term.grid_mut()[line][column];
            let kept: Vec<char> = cell
                .zerowidth()
                .unwrap_or_default()
                .iter()
                .copied()
                .take(MAX_MARKS)
                .collect();
            // The library has one way to take marks off a cell; it takes
            // all of them and the sign of a wide character with them.
            let wide = cell.flags.contains(Flags::WIDE_CHAR);
            cell.clear_wide();
            if wide {
                cell.flags.insert(Flags::WIDE_CHAR);
            }
            for mark in kept {
                cell.push_zerowidth(mark);
            }
        }
    }

    pass_on! {
        set_title(title: Option<String>);
        set_cursor_style(style: Option<CursorStyle>);
        set_cursor_shape(shape: CursorShape);
        goto(line: i32, column: usize);
        goto_line(line: i32);
        goto_col(column: usize);
        insert_blank(count: usize);
        move_up(rows: usize);
        move_down(rows: usize);
        identify_terminal(intermediate: Option<char>);
        device_status(kind: usize);
        move_forward(columns: usize);
        move_backward(columns: usize);
        move_down_and_cr(rows: usize);
        move_up_and_cr(rows: usize);
        put_tab(count: u16);
        backspace();
        carriage_return();
        linefeed();
        bell();
        substitute();
        newline();
        set_horizontal_tabstop();
        scroll_up(rows: usize);
        scroll_down(rows: usize);
        insert_blank_lines(rows: usize);
        delete_lines(rows: usize);
        erase_chars(count: usize);
        delete_chars(count: usize);
        move_backward_tabs(count: u16);
        move_forward_tabs(count: u16);
        save_cursor_position();
        restore_cursor_position();
        clear_line(mode: LineClearMode);
        clear_screen(mode: ClearMode);
        clear_tabs(mode: TabulationClearMode);
        set_tabs(interval: u16);
        reset_state();
        reverse_index();
        terminal_attribute(attribute: Attr);
        set_mode(mode: Mode);
        unset_mode(mode: Mode);
        report_mode(mode: Mode);
        set_private_mode(mode: PrivateMode);
        unset_private_mode(mode: PrivateMode);
        report_private_mode(mode: PrivateMode);
        set_scrolling_region(top: usize, bottom: Option<usize>);
        set_keypad_application_mode();
        unset_keypad_application_mode();
        set_active_charset(index: CharsetIndex);
        configure_charset(index: CharsetIndex, charset: StandardCharset);
        set_color(index: usize, color: Rgb);
        dynamic_color_sequence(prefix: String, index: usize, terminator: &str);
        reset_color(index: usize);
        clipboard_store(clipboard: u8, base64: &[u8]);
        clipboard_load(clipboard: u8, terminator: &str);
        decaln();
        push_title();
        pop_title();
        text_area_size_pixels();
        text_area_size_chars();
        set_hyperlink(link: Option<Hyperlink>);
        set_mouse_cursor_icon(icon: CursorIcon);
        report_keyboard_mode();
        push_keyboard_mode(mode: KeyboardModes);
        pop_keyboard_modes(count: u16);
        set_keyboard_mode(mode: KeyboardModes, behavior: KeyboardModesApplyBehavior);
        set_modify_other_keys(mode: ModifyOtherKeys);
        report_modify_other_keys();
        set_scp(char_path: ScpCharPath, update_mode: ScpUpdateMode);
    }
}
