//! Mimir's own handler between the parser and the grid of the library.
//!
//! Everything the parser makes of the output arrives here first and is
//! passed on to the grid. This is the one place where what a program can
//! make the grid keep has a limit (findings T-1 and T-2 of the audit of the
//! terminal of 24 December 2026, R1 of the audit of robustness of the same
//! day): characters without width in a cell, the title and the titles put
//! aside, the target of a link. The numbers stand in [`crate::limits`].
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

use crate::limits::{
    cut, cut_behind, MAX_KEYBOARD_MODES, MAX_LINK_ID, MAX_LINK_TARGET, MAX_MARKS, MAX_TITLE,
    MAX_TITLE_STACK,
};

/// What Mimir knows of the titles the library keeps; the library does not
/// show them.
#[derive(Debug, Default)]
pub(crate) struct Titles {
    /// How many titles are put aside.
    depth: usize,
    /// The length of the title that is set, in bytes.
    length: usize,
    /// How many modes of the keyboard are put aside.
    keyboard_modes: usize,
}

impl Titles {
    /// No more than this many bytes of titles are kept: the one that is
    /// set, and those put aside, each at most [`MAX_TITLE`] long.
    pub(crate) fn kept_bytes(&self) -> usize {
        self.length + self.depth * MAX_TITLE
    }
}

/// The grid of the library with Mimir's limits before it.
pub(crate) struct Guard<'a, L: EventListener> {
    term: &'a mut Term<L>,
    titles: &'a mut Titles,
}

impl<'a, L: EventListener> Guard<'a, L> {
    pub(crate) fn new(term: &'a mut Term<L>, titles: &'a mut Titles) -> Self {
        Self { term, titles }
    }

    /// How many modes of the keyboard count as put aside.
    #[cfg(test)]
    pub(crate) fn keyboard_modes(&self) -> usize {
        self.titles.keyboard_modes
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
        let full = marks(&*self.term) >= MAX_MARKS;
        Handler::input(&mut *self.term, character);
        if full && marks(&*self.term) > MAX_MARKS {
            let cell = &mut self.term.grid_mut()[line][column];
            let kept: Vec<char> = cell
                .zerowidth()
                .unwrap_or_default()
                .iter()
                .copied()
                .take(MAX_MARKS)
                .collect();
            // The library has one way to take marks off a cell; it takes
            // all of them, and with them the sign of a wide character and
            // the character itself (`Cell::clear_wide` sets a blank).
            let wide = cell.flags.contains(Flags::WIDE_CHAR);
            let character = cell.c;
            cell.clear_wide();
            cell.c = character;
            if wide {
                cell.flags.insert(Flags::WIDE_CHAR);
            }
            for mark in kept {
                cell.push_zerowidth(mark);
            }
        }
    }

    /// The title is cut before the library keeps it.
    fn set_title(&mut self, title: Option<String>) {
        let title = title.map(|mut title| {
            cut(&mut title, MAX_TITLE);
            title
        });
        self.titles.length = title.as_ref().map_or(0, String::len);
        Handler::set_title(&mut *self.term, title);
    }

    /// The library puts a copy of the title aside, up to 4096 of them. A
    /// program gets [`MAX_TITLE_STACK`]; what it puts aside beyond is not
    /// kept, and taking one back then gives an older one.
    fn push_title(&mut self) {
        if self.titles.depth >= MAX_TITLE_STACK {
            return;
        }
        self.titles.depth += 1;
        Handler::push_title(&mut *self.term);
    }

    fn pop_title(&mut self) {
        // The library sets the title it takes back; nothing is set if
        // none was put aside.
        if self.titles.depth == 0 {
            return;
        }
        self.titles.depth -= 1;
        // At most as long as any title that was ever set.
        self.titles.length = MAX_TITLE;
        Handler::pop_title(&mut *self.term);
    }

    /// A full reset drops the titles and the modes of the keyboard put
    /// aside (`Term::reset_state`).
    fn reset_state(&mut self) {
        self.titles.depth = 0;
        self.titles.keyboard_modes = 0;
        Handler::reset_state(&mut *self.term);
    }

    /// At most [`MAX_KEYBOARD_MODES`] are put aside (finding TB-10 of the
    /// review of this branch). Counted here whether the library keeps
    /// them or not. The library keeps a stack for each of its two
    /// screens and this is one count for both: at most twice the limit
    /// is kept, and a full reset starts the count anew, as it empties
    /// both (finding TB2-11: without that, sixteen programs that ended
    /// without taking their mode back left the pane without any).
    fn push_keyboard_mode(&mut self, mode: KeyboardModes) {
        if self.titles.keyboard_modes >= MAX_KEYBOARD_MODES {
            return;
        }
        self.titles.keyboard_modes += 1;
        Handler::push_keyboard_mode(&mut *self.term, mode);
    }

    fn pop_keyboard_modes(&mut self, count: u16) {
        self.titles.keyboard_modes = self.titles.keyboard_modes.saturating_sub(count.into());
        Handler::pop_keyboard_modes(&mut *self.term, count);
    }

    /// Every cell written from now on keeps the link. A target that is too
    /// long to be an address is cut to just beyond that length: it stays
    /// no address, and its cells stay apart from the text around them.
    fn set_hyperlink(&mut self, link: Option<Hyperlink>) {
        let link = link.map(|mut link| {
            cut_behind(&mut link.uri, MAX_LINK_TARGET);
            if let Some(id) = &mut link.id {
                cut(id, MAX_LINK_ID);
            }
            link
        });
        Handler::set_hyperlink(&mut *self.term, link);
    }

    pass_on! {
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
        text_area_size_pixels();
        text_area_size_chars();
        set_mouse_cursor_icon(icon: CursorIcon);
        report_keyboard_mode();
        set_keyboard_mode(mode: KeyboardModes, behavior: KeyboardModesApplyBehavior);
        set_modify_other_keys(mode: ModifyOtherKeys);
        report_modify_other_keys();
        set_scp(char_path: ScpCharPath, update_mode: ScpUpdateMode);
    }
}

#[cfg(test)]
mod tests;
