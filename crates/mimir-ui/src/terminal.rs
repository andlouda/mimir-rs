//! The terminal pane: paints a `mimir_term::Terminal` and owns selection,
//! scrolling and copying. The program in the pane never draws a selection
//! and never sees the mouse (docs/SPEC.md, section "Terminal und Copy/Paste").

use crate::text_field::{self, TextField, TextFieldEvent};
use crate::theme;
use std::time::Duration;

use std::path::PathBuf;

use gpui::{
    actions, div, fill, outline, point, prelude::*, px, relative, rgb, rgba, size, App,
    BorderStyle, Bounds, ClipboardEntry, ClipboardItem, ContentMask, Context, DispatchPhase,
    ElementId, Entity, EventEmitter, ExternalPaths, FocusHandle, Focusable, FontStyle, FontWeight,
    Global, GlobalElementId, Hitbox, HitboxBehavior, ImageFormat, InspectorElementId, KeyBinding,
    KeyDownEvent, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, ScrollEvent, SharedString, StrikethroughStyle, Style, Subscription, Task, TextAlign,
    TextRun, UnderlineStyle, Window,
};
use rust_i18n::t;

use mimir_term::{
    as_one_line, encode_key, search, search_rows, without_box_frame, GridPoint, KeyModifiers, Run,
    SearchMatch, Selection, Terminal, MAX_COLUMNS, MAX_SCREEN_LINES,
};

actions!(
    terminal,
    [
        /// Copies the selection to the clipboard.
        Copy,
        /// Pastes the clipboard into the program.
        Paste,
        /// Scrolls one screen back into the scrollback.
        ScrollPageUp,
        /// Scrolls one screen towards the live screen.
        ScrollPageDown,
        /// Opens the search in the scrollback, or goes back into it.
        Search,
        /// Goes to the place found before the one the search stands on.
        SearchOlder,
        /// Goes to the place found after the one the search stands on.
        SearchNewer,
        /// Copies what the last command wrote.
        CopyLastOutput,
        /// Copies the selection without its line breaks.
        CopyAsOneLine,
    ]
);

/// What a terminal pane asks of its owner. The pane itself never talks to
/// the program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalViewEvent {
    /// Typed input for the program.
    Input(Vec<u8>),
    /// Text the user wants to paste; the owner applies the paste rules.
    /// `confirmed` is the user's yes to a question from `ask_to_paste`.
    Paste { text: String, confirmed: bool },
    /// The clipboard holds a picture and no text, and the user pasted. The
    /// owner knows whether the pane is on a host, where a picture is put
    /// as a file.
    PasteImage { bytes: Vec<u8>, format: ImageFormat },
    /// Files of another program were dropped onto the pane.
    FilesDropped(Vec<PathBuf>),
    /// The output that was just copied is not whole: its start has left
    /// the scrollback. The owner tells the user.
    OutputIncomplete,
    /// The pane has room for this many cells; the last two are the size of
    /// one cell in pixels.
    Resize {
        columns: u16,
        rows: u16,
        cell_width: u16,
        cell_height: u16,
    },
}

/// How panes are drawn in this program. Set once at the start; without it
/// everything is painted.
pub struct Drawing {
    /// Whether a pane paints its background. With software rendering every
    /// painted area costs time on each key press, and a window that was
    /// cleared is black already, which is the colour of the terminal's
    /// background. There the background is left out.
    pub fill_background: bool,
}

impl Global for Drawing {}

const KEY_CONTEXT: &str = "Terminal";
const SEARCH_CONTEXT: &str = "TerminalSearch";
/// How wide the search lies over the top right corner of a pane.
const SEARCH_WIDTH: f32 = 320.;
/// How long output has to be quiet before an open search counts again.
const SEARCH_QUIET: Duration = Duration::from_millis(250);

/// An open search in the scrollback.
struct OpenSearch {
    field: Entity<TextField>,
    /// What is searched for, as the field has it.
    query: String,
    /// Every place in screen and scrollback, the oldest first.
    places: Vec<SearchMatch>,
    /// The place the search stands on.
    current: Option<usize>,
    /// Counts the places again once new output has been quiet for a moment.
    recount: Option<Task<()>>,
    _events: Subscription,
}
// Typeface and size become settings later; the colours are the theme's.
const FONT_FAMILY: &str = theme::MONO_FONT;
const FONT_SIZE: f32 = theme::TEXT_SIZE;
const LINE_HEIGHT: f32 = theme::TEXT_LINE;
const BACKGROUND: u32 = theme::GROUND;
const FOREGROUND: u32 = theme::TEXT;
/// Colour of the cursor, with transparency so that the character under it
/// stays readable.
pub const CURSOR_COLOR: u32 = theme::CURSOR_VEIL;
/// Background of selected cells.
pub const SELECTION_BACKGROUND: u32 = theme::SELECTION;
const MENU_BACKGROUND: u32 = theme::SURFACE;
const MENU_BORDER: u32 = theme::LINE;
const MENU_HOVER: u32 = theme::SURFACE_RAISED;
const MENU_TEXT_DISABLED: u32 = theme::TEXT_FAINT;
const MENU_WIDTH: f32 = 280.;
const MENU_ENTRY_HEIGHT: f32 = theme::ROW_HEIGHT;
const MENU_PADDING: f32 = theme::PAD_SMALL;
// The question before a paste waits for the user: the amber lamp.
const QUESTION_BACKGROUND: u32 = theme::WAITING_SURFACE;
const QUESTION_BORDER: u32 = theme::WAITING;
/// How often the view scrolls while a drag is held outside the pane.
const AUTOSCROLL_INTERVAL: Duration = Duration::from_millis(50);

/// Registers the key bindings of the terminal pane.
pub fn init(cx: &mut App) {
    text_field::init(cx);
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-f", Search, Some(KEY_CONTEXT)),
        // In the field of the search. Enter and Escape are the field's own.
        KeyBinding::new("up", SearchOlder, Some(SEARCH_CONTEXT)),
        KeyBinding::new("down", SearchNewer, Some(SEARCH_CONTEXT)),
        KeyBinding::new("shift-enter", SearchNewer, Some(SEARCH_CONTEXT)),
        KeyBinding::new("ctrl-shift-c", Copy, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-v", Paste, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-pageup", ScrollPageUp, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-pagedown", ScrollPageDown, Some(KEY_CONTEXT)),
    ]);
}

/// Where the grid was painted in the last frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub bounds: Bounds<Pixels>,
    pub cell_width: Pixels,
    pub line_height: Pixels,
}

impl Geometry {
    /// The middle of a cell of the view, in window coordinates.
    pub fn cell_center(&self, row: usize, column: usize) -> Point<Pixels> {
        point(
            self.bounds.origin.x + self.cell_width * column + self.cell_width / 2.,
            self.bounds.origin.y + self.line_height * row + self.line_height / 2.,
        )
    }
}

/// An entry of the context menu.
struct MenuEntry {
    /// Name under which tests find the entry.
    selector: &'static str,
    label: String,
    /// A disabled entry is greyed out and does nothing.
    enabled: bool,
    action: fn(&mut TerminalView, &mut Context<TerminalView>),
}

/// A left button held down after a press inside the pane.
struct Drag {
    /// The pressed cell.
    anchor: GridPoint,
    /// Where the pointer is now; it may be outside the pane and the window.
    position: Point<Pixels>,
}

/// One terminal pane.
pub struct TerminalView {
    terminal: Terminal,
    selection: Option<Selection>,
    focus_handle: FocusHandle,
    geometry: Option<Geometry>,
    drag: Option<Drag>,
    autoscroll: Option<Task<()>>,
    /// Wheel movement that did not add up to a whole row yet, in pixels.
    scroll_remainder: f32,
    /// Columns and rows the pane has room for, as last told to the owner.
    fitting: Option<(u16, u16)>,
    /// Pasted text that waits for the user's yes or no.
    held_back_paste: Option<String>,
    /// Where the context menu was opened, in window coordinates.
    menu: Option<Point<Pixels>>,
    search: Option<OpenSearch>,
}

impl EventEmitter<TerminalViewEvent> for TerminalView {}

impl TerminalView {
    pub fn new(terminal: Terminal, cx: &mut Context<Self>) -> Self {
        Self {
            terminal,
            selection: None,
            focus_handle: cx.focus_handle(),
            geometry: None,
            drag: None,
            autoscroll: None,
            scroll_remainder: 0.,
            fitting: None,
            held_back_paste: None,
            menu: None,
            search: None,
        }
    }

    pub fn terminal(&self) -> &Terminal {
        &self.terminal
    }

    /// Where the grid was painted last; `None` before the first frame.
    pub fn geometry(&self) -> Option<Geometry> {
        self.geometry
    }

    pub fn selection(&self) -> Option<Selection> {
        self.selection
    }

    /// The selected text as it is copied: see `Terminal::text_between`, and
    /// without the frame of an agent's box around it.
    pub fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selection?.range();
        Some(without_box_frame(&self.terminal.text_between(start, end)))
    }

    /// Columns and rows the pane has room for; `None` before the first frame.
    pub fn fitting_size(&self) -> Option<(u16, u16)> {
        self.fitting
    }

    /// Holds pasted text back and asks the user whether to paste it. Until
    /// the answer, no key and no other paste reaches the program.
    pub fn ask_to_paste(&mut self, text: String, cx: &mut Context<Self>) {
        self.held_back_paste = Some(text);
        cx.notify();
    }

    /// The pasted text that waits for an answer.
    pub fn held_back_paste(&self) -> Option<&str> {
        self.held_back_paste.as_deref()
    }

    /// Feeds program output into the grid. This grid is a copy for painting
    /// and selecting; what the program asks of the terminal is answered by
    /// the owner of the program.
    pub fn feed(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        self.terminal.feed(bytes);
        if let Some(search) = &mut self.search {
            // Searching all of the scrollback for every piece of output
            // would be work without end during a flood.
            search.recount = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SEARCH_QUIET).await;
                let _ = this.update(cx, |this, cx| this.count_places(false, cx));
            }));
        }
        cx.notify();
    }

    /// What an open search looks for; `None` if no search is open.
    pub fn search_query(&self, cx: &App) -> Option<String> {
        let search = self.search.as_ref()?;
        Some(search.field.read(cx).text().to_owned())
    }

    /// Which place an open search stands on, counted from the oldest, and
    /// how many places there are: `(0, 0)` if the text is nowhere. `None`
    /// if no search is open or nothing is searched for yet.
    pub fn search_status(&self) -> Option<(usize, usize)> {
        let search = self.search.as_ref()?;
        if search.query.is_empty() {
            return None;
        }
        let place = search.current.map_or(0, |current| current + 1);
        Some((place, search.places.len()))
    }

    /// Opens the search, or gives the keyboard back to one that is open.
    fn open_search(&mut self, _: &Search, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_none() {
            let field = cx.new(|cx| {
                let mut field = TextField::new(cx);
                field.set_placeholder(t!("search.placeholder").into_owned(), cx);
                field
            });
            let events = cx.subscribe_in(
                &field,
                window,
                |this, _, event: &TextFieldEvent, window, cx| match event {
                    TextFieldEvent::Changed => this.count_places(true, cx),
                    TextFieldEvent::Submitted => this.step_search(false, cx),
                    TextFieldEvent::Cancelled => this.close_search(window, cx),
                },
            );
            self.search = Some(OpenSearch {
                field,
                query: String::new(),
                places: Vec::new(),
                current: None,
                recount: None,
                _events: events,
            });
        }
        self.menu = None;
        if let Some(search) = &self.search {
            search.field.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    /// Finds the places again. After a change of the text the search stands
    /// on the newest place; after new output it stays where it was, as far
    /// as there still is such a place.
    fn count_places(&mut self, text_changed: bool, cx: &mut Context<Self>) {
        let Some(open) = &mut self.search else {
            return;
        };
        open.query = open.field.read(cx).text().to_owned();
        // Small letters find both cases; a capital asks for its own.
        let case_sensitive = open.query.chars().any(char::is_uppercase);
        open.places = search(&self.terminal, &open.query, case_sensitive);
        let newest = open.places.len().checked_sub(1);
        open.current = match open.current {
            Some(current) if !text_changed => Some(current).min(newest),
            _ => newest,
        };
        open.recount = None;
        if text_changed {
            self.reveal_place();
        }
        cx.notify();
    }

    /// Goes to the next place, older or newer; at either end it goes round.
    fn step_search(&mut self, newer: bool, cx: &mut Context<Self>) {
        // What the program wrote since counts too.
        self.count_places(false, cx);
        let Some(open) = &mut self.search else {
            return;
        };
        let count = open.places.len();
        if count == 0 {
            return;
        }
        let current = open.current.unwrap_or(count - 1);
        open.current = Some(if newer {
            (current + 1) % count
        } else {
            (current + count - 1) % count
        });
        self.reveal_place();
        cx.notify();
    }

    fn search_older(&mut self, _: &SearchOlder, _window: &mut Window, cx: &mut Context<Self>) {
        self.step_search(false, cx);
    }

    fn search_newer(&mut self, _: &SearchNewer, _window: &mut Window, cx: &mut Context<Self>) {
        self.step_search(true, cx);
    }

    /// Scrolls so that the place the search stands on is shown, in the
    /// middle of the pane if it was not on it.
    fn reveal_place(&mut self) {
        let Some(place) = self
            .search
            .as_ref()
            .and_then(|open| open.places.get(open.current?))
        else {
            return;
        };
        let rows = self.terminal.screen_lines() as i32;
        let offset = self.terminal.display_offset() as i32;
        let line = place.start.line;
        if (-offset..rows - offset).contains(&line) {
            return;
        }
        let history = self.terminal.history_size() as i32;
        let wanted = (rows / 2 - line).clamp(0, history);
        self.terminal.scroll_display(wanted - offset);
    }

    /// Closes the search; the keyboard goes back to the program.
    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.take().is_some() {
            self.focus_handle.focus(window, cx);
            cx.notify();
        }
    }

    /// The places of an open search in the rows that are shown: per row the
    /// columns from and to, end exclusive, and whether the search stands on
    /// that place. These are found anew for every picture, so that they are
    /// right while output moves the rows.
    fn places_in_view(&self) -> Vec<Vec<(usize, usize, bool)>> {
        let rows = self.terminal.screen_lines();
        let mut found = vec![Vec::new(); rows];
        let Some(open) = self.search.as_ref().filter(|open| !open.query.is_empty()) else {
            return found;
        };
        let columns = self.terminal.columns();
        let first = self.terminal.viewport_to_grid(0, 0).line;
        let last = first + rows as i32 - 1;
        let current = open.current.and_then(|current| open.places.get(current));
        let case_sensitive = open.query.chars().any(char::is_uppercase);
        for place in search_rows(&self.terminal, &open.query, case_sensitive, first, last) {
            let on_it = current == Some(&place);
            for line in place.start.line.max(first)..=place.end.line.min(last) {
                let from = if line == place.start.line {
                    place.start.column
                } else {
                    0
                };
                let to = if line == place.end.line {
                    place.end.column + 1
                } else {
                    columns
                };
                found[(line - first) as usize].push((from, to, on_it));
            }
        }
        found
    }

    /// The field of an open search and what it found, over the top right
    /// corner of the pane.
    fn search_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let open = self.search.as_ref()?;
        let found = match self.search_status() {
            None => String::new(),
            Some((_, 0)) => t!("search.none").into_owned(),
            Some((place, count)) => t!("search.count", place = place, count = count).into_owned(),
        };
        Some(
            div()
                .debug_selector(|| "terminal-search".into())
                .absolute()
                .top_0()
                .right_0()
                .w(px(SEARCH_WIDTH))
                .max_w_full()
                .occlude()
                .key_context(SEARCH_CONTEXT)
                .on_action(cx.listener(Self::search_older))
                .on_action(cx.listener(Self::search_newer))
                .flex()
                .items_center()
                .bg(rgb(theme::SURFACE))
                .border_1()
                .border_color(rgb(theme::LINE))
                .child(div().flex_1().min_w_0().child(open.field.clone()))
                .child(
                    div()
                        .flex_none()
                        .px(px(theme::PAD))
                        .whitespace_nowrap()
                        .text_size(px(theme::TEXT_SMALL))
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(found),
                ),
        )
    }

    /// Gives the grid a new size. The owner calls this at the point in the
    /// output from which the program writes for that size.
    pub fn resize_grid(&mut self, columns: u16, rows: u16, cx: &mut Context<Self>) {
        self.terminal.resize(columns.into(), rows.into());
        self.selection = None;
        cx.notify();
    }

    /// Remembers where the grid was painted and tells the owner if the pane
    /// has room for another number of cells than before.
    fn painted(&mut self, geometry: Geometry, cx: &mut Context<Self>) {
        self.geometry = Some(geometry);
        let cells = |room: Pixels, cell: Pixels, most: usize| {
            ((room / cell).floor() as usize).clamp(1, most) as u16
        };
        let fitting = (
            cells(geometry.bounds.size.width, geometry.cell_width, MAX_COLUMNS).max(2),
            cells(
                geometry.bounds.size.height,
                geometry.line_height,
                MAX_SCREEN_LINES,
            ),
        );
        if self.fitting != Some(fitting) {
            self.fitting = Some(fitting);
            cx.emit(TerminalViewEvent::Resize {
                columns: fitting.0,
                rows: fitting.1,
                cell_width: f32::from(geometry.cell_width).round() as u16,
                cell_height: f32::from(geometry.line_height).round() as u16,
            });
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Keys typed into the field of the search are not for the program.
        let in_search = self
            .search
            .as_ref()
            .is_some_and(|open| open.field.focus_handle(cx).is_focused(window));
        if in_search {
            return;
        }
        let keystroke = &event.keystroke;
        // Combinations with the super key belong to the desktop.
        if keystroke.modifiers.platform {
            return;
        }
        if self.menu.take().is_some() {
            cx.notify();
            // Escape only closes the menu; any other key also does its work.
            if keystroke.key == "escape" {
                cx.stop_propagation();
                return;
            }
        }
        if self.held_back_paste.is_some() {
            match keystroke.key.as_str() {
                "enter" => {
                    if let Some(text) = self.held_back_paste.take() {
                        cx.emit(TerminalViewEvent::Paste {
                            text,
                            confirmed: true,
                        });
                    }
                }
                "escape" => self.held_back_paste = None,
                _ => {}
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let modifiers = KeyModifiers {
            shift: keystroke.modifiers.shift,
            control: keystroke.modifiers.control,
            alt: keystroke.modifiers.alt,
        };
        let bytes = encode_key(
            &keystroke.key,
            keystroke.key_char.as_deref(),
            modifiers,
            self.terminal.application_cursor(),
        );
        if let Some(bytes) = bytes {
            // A key press changes nothing that is shown, unless the pane was
            // scrolled back. A picture drawn for the key alone would only
            // delay the one that shows the program's answer.
            if self.terminal.display_offset() != 0 {
                self.terminal.scroll_to_bottom();
                cx.notify();
            }
            // Enter sends a line off: what follows is that command's output.
            if bytes.contains(&b'\r') {
                self.terminal.mark_command_submitted();
            }
            cx.emit(TerminalViewEvent::Input(bytes));
            cx.stop_propagation();
        }
    }

    fn paste(&mut self, _: &Paste, _window: &mut Window, cx: &mut Context<Self>) {
        self.paste_clipboard(cx);
    }

    fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let item = cx.read_from_clipboard();
        let text = item
            .as_ref()
            .and_then(|item| item.text())
            .filter(|text| !text.is_empty());
        // A picture and no text: a screenshot. Text comes first, because a
        // program that copies text may offer a picture of it as well.
        if text.is_none() {
            let image = item.as_ref().and_then(|item| {
                item.entries().iter().find_map(|entry| match entry {
                    ClipboardEntry::Image(image) => Some(image),
                    _ => None,
                })
            });
            if let Some(image) = image {
                cx.emit(TerminalViewEvent::PasteImage {
                    bytes: image.bytes.clone(),
                    format: image.format,
                });
                return;
            }
        }
        self.request_paste(text, cx);
    }

    /// A middle click pastes what is selected, in any program.
    fn paste_primary(&mut self, cx: &mut Context<Self>) {
        let text = cx.read_from_primary().and_then(|item| item.text());
        self.request_paste(text, cx);
    }

    fn request_paste(&mut self, text: Option<String>, cx: &mut Context<Self>) {
        if self.held_back_paste.is_some() {
            return;
        }
        if let Some(text) = text.filter(|text| !text.is_empty()) {
            self.terminal.scroll_to_bottom();
            cx.emit(TerminalViewEvent::Paste {
                text,
                confirmed: false,
            });
            cx.notify();
        }
    }

    /// The question about a held back paste, laid over the pane.
    fn paste_question(&self) -> Option<impl IntoElement> {
        let text = self.held_back_paste.as_ref()?;
        let lines = text.lines().count();
        let question = if lines == 1 {
            t!("paste.question_one")
        } else {
            t!("paste.question_many", lines = lines)
        };
        Some(
            div()
                .debug_selector(|| "paste-question".into())
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .p_2()
                .flex()
                .flex_col()
                .gap_1()
                .bg(rgb(QUESTION_BACKGROUND))
                .border_t_1()
                .border_color(rgb(QUESTION_BORDER))
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .child(question.into_owned()),
                )
                .child(t!("paste.reason").into_owned())
                .child(
                    div()
                        .flex()
                        .gap_4()
                        .child(t!("paste.confirm").into_owned())
                        .child(t!("paste.cancel").into_owned()),
                ),
        )
    }

    fn scroll_page_up(&mut self, _: &ScrollPageUp, _window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.terminal.screen_lines() as i32;
        self.scroll_display(rows, cx);
    }

    fn scroll_page_down(
        &mut self,
        _: &ScrollPageDown,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.terminal.screen_lines() as i32;
        self.scroll_display(-rows, cx);
    }

    /// Scrolls the view; positive `rows` go back into the scrollback.
    pub fn scroll_display(&mut self, rows: i32, cx: &mut Context<Self>) {
        self.terminal.scroll_display(rows);
        self.extend_selection();
        cx.notify();
    }

    /// The cell under a position; positions outside snap to the nearest cell.
    fn cell_at(&self, position: Point<Pixels>) -> Option<GridPoint> {
        let geometry = self.geometry?;
        let x = (position.x - geometry.bounds.origin.x).max(px(0.));
        let y = (position.y - geometry.bounds.origin.y).max(px(0.));
        let column = ((x / geometry.cell_width).floor() as usize).min(self.terminal.columns() - 1);
        let row =
            ((y / geometry.line_height).floor() as usize).min(self.terminal.screen_lines() - 1);
        Some(self.terminal.viewport_to_grid(row, column))
    }

    /// The end of the selection for a pointer position. Above the pane it is
    /// the first cell of the view, below it the last one, so that a drag over
    /// the edge takes whole rows.
    fn head_at(&self, position: Point<Pixels>) -> Option<GridPoint> {
        let geometry = self.geometry?;
        if position.y < geometry.bounds.top() {
            Some(self.terminal.viewport_to_grid(0, 0))
        } else if position.y >= geometry.bounds.bottom() {
            let row = self.terminal.screen_lines() - 1;
            let column = self.terminal.columns() - 1;
            Some(self.terminal.viewport_to_grid(row, column))
        } else {
            self.cell_at(position)
        }
    }

    /// Rows to scroll per tick for a pointer outside the pane: positive above
    /// it, negative below, faster the further away, at most one screen.
    fn autoscroll_rows(&self, position: Point<Pixels>) -> i32 {
        let Some(geometry) = self.geometry else {
            return 0;
        };
        let distance = if position.y < geometry.bounds.top() {
            geometry.bounds.top() - position.y
        } else if position.y >= geometry.bounds.bottom() {
            position.y - geometry.bounds.bottom()
        } else {
            return 0;
        };
        let rows = 1 + (distance / geometry.line_height).floor() as usize;
        let rows = rows.min(self.terminal.screen_lines()) as i32;
        if position.y < geometry.bounds.top() {
            rows
        } else {
            -rows
        }
    }

    fn mouse_down(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(anchor) = self.cell_at(position) else {
            return;
        };
        self.selection = None;
        self.drag = Some(Drag { anchor, position });
        cx.notify();
    }

    fn mouse_drag(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.as_mut() else {
            return;
        };
        drag.position = position;
        self.extend_selection();

        if self.autoscroll_rows(position) == 0 {
            self.autoscroll = None;
        } else if self.autoscroll.is_none() {
            self.autoscroll = Some(cx.spawn(async move |this, cx| loop {
                cx.background_executor().timer(AUTOSCROLL_INTERVAL).await;
                let keep_going = this
                    .update(cx, |this, cx| this.autoscroll_tick(cx))
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }));
        }
        cx.notify();
    }

    /// Moves the end of the selection to the pointer. A selection only comes
    /// into being once the pointer has left the pressed cell.
    fn extend_selection(&mut self) {
        let Some(drag) = &self.drag else {
            return;
        };
        let Some(head) = self.head_at(drag.position) else {
            return;
        };
        match self.selection.as_mut() {
            Some(selection) => selection.set_head(head),
            None if head != drag.anchor => {
                let mut selection = Selection::new(drag.anchor);
                selection.set_head(head);
                self.selection = Some(selection);
            }
            None => {}
        }
    }

    /// One step of scrolling while the pointer is held outside the pane.
    /// Returns whether the timer should go on.
    fn autoscroll_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(drag) = &self.drag else {
            return false;
        };
        let rows = self.autoscroll_rows(drag.position);
        if rows == 0 {
            return false;
        }
        self.terminal.scroll_display(rows);
        self.extend_selection();
        cx.notify();
        true
    }

    /// Ends the drag. Selecting copies at once: to the clipboard and to the
    /// primary selection.
    fn mouse_up(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_none() {
            return;
        }
        self.autoscroll = None;
        if let Some(text) = self.selected_text().filter(|text| !text.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            cx.write_to_primary(ClipboardItem::new_string(text));
        }
        cx.notify();
    }

    fn scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let Some(geometry) = self.geometry else {
            return;
        };
        let line_height = f32::from(geometry.line_height);
        let delta = event.delta.pixel_delta(geometry.line_height);
        self.scroll_remainder += f32::from(delta.y);
        let rows = (self.scroll_remainder / line_height).trunc();
        self.scroll_remainder -= rows * line_height;
        if rows != 0. {
            self.scroll_display(rows as i32, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        self.copy_selection(cx);
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selected_text().filter(|text| !text.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn copy_as_one_line_action(
        &mut self,
        _: &CopyAsOneLine,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.copy_as_one_line(cx);
    }

    /// Copies the selection as one line: for an address or a command that
    /// the program itself broke into lines.
    fn copy_as_one_line(&mut self, cx: &mut Context<Self>) {
        let line = self.selected_text().map(|text| as_one_line(&text));
        if let Some(line) = line.filter(|line| !line.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(line));
        }
    }

    fn copy_last_output_action(
        &mut self,
        _: &CopyLastOutput,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.copy_last_output(cx);
    }

    /// Copies what the last command wrote, as far as it is still there.
    fn copy_last_output(&mut self, cx: &mut Context<Self>) {
        let Some(output) = self.terminal.last_command_output() else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(output.text));
        if !output.complete {
            cx.emit(TerminalViewEvent::OutputIncomplete);
        }
    }

    /// A press of a mouse button inside the pane.
    fn pressed(&mut self, button: MouseButton, position: Point<Pixels>, cx: &mut Context<Self>) {
        // With the menu open, a press beside it only closes it.
        if self.menu.take().is_some() && button != MouseButton::Right {
            cx.notify();
            return;
        }
        match button {
            MouseButton::Left => self.mouse_down(position, cx),
            MouseButton::Middle => self.paste_primary(cx),
            MouseButton::Right => {
                self.menu = Some(position);
                cx.notify();
            }
            MouseButton::Navigate(_) => {}
        }
    }

    /// The menu of a right click, laid over the pane where it was opened.
    fn context_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let position = self.menu?;
        let pane = self.geometry?.bounds;
        let has_selection = self.selected_text().is_some_and(|text| !text.is_empty());
        let entries = [
            MenuEntry {
                selector: "menu-copy",
                label: t!("menu.copy").into_owned(),
                enabled: has_selection,
                action: Self::copy_selection,
            },
            MenuEntry {
                selector: "menu-copy-one-line",
                label: t!("menu.copy_one_line").into_owned(),
                enabled: has_selection,
                action: Self::copy_as_one_line,
            },
            MenuEntry {
                selector: "menu-paste",
                label: t!("menu.paste").into_owned(),
                enabled: true,
                action: Self::paste_clipboard,
            },
            MenuEntry {
                selector: "menu-copy-output",
                label: t!("menu.copy_output").into_owned(),
                enabled: self.terminal.last_command_output().is_some(),
                action: Self::copy_last_output,
            },
        ];
        // Opens at the pointer, moved as far as needed to stay in the pane.
        let width = px(MENU_WIDTH);
        // The border of one pixel on each side counts.
        let height = px(MENU_ENTRY_HEIGHT * entries.len() as f32 + 2. * MENU_PADDING + 2.);
        let left = (position.x - pane.origin.x)
            .min(pane.size.width - width)
            .max(px(0.));
        let top = (position.y - pane.origin.y)
            .min(pane.size.height - height)
            .max(px(0.));
        let mut menu = div()
            .debug_selector(|| "context-menu".into())
            .absolute()
            .left(left)
            .top(top)
            .w(width)
            .py(px(MENU_PADDING))
            .occlude()
            .bg(rgb(MENU_BACKGROUND))
            .border_1()
            .border_color(rgb(MENU_BORDER))
            .text_size(px(13.));
        for entry in entries {
            let MenuEntry {
                selector,
                label,
                enabled,
                action,
            } = entry;
            menu = menu.child(
                div()
                    .debug_selector(move || selector.into())
                    .h(px(MENU_ENTRY_HEIGHT))
                    .px_3()
                    .flex()
                    .items_center()
                    .text_color(rgb(if enabled {
                        FOREGROUND
                    } else {
                        MENU_TEXT_DISABLED
                    }))
                    .when(enabled, |entry| {
                        entry.hover(|style| style.bg(rgb(MENU_HOVER)))
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.menu = None;
                            if enabled {
                                action(this, cx);
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .child(label),
            );
        }
        Some(menu)
    }

    /// What the element paints: the runs of every row of the view, the
    /// selected columns of every row, and the cursor cell if it is in view.
    fn frame(&self) -> Frame {
        let columns = self.terminal.columns();
        let range = self.selection.map(|selection| selection.range());
        let mut rows = Vec::with_capacity(self.terminal.screen_lines());
        let mut selected = Vec::with_capacity(self.terminal.screen_lines());
        for row in 0..self.terminal.screen_lines() {
            let line = self.terminal.viewport_to_grid(row, 0).line;
            rows.push(self.terminal.row_runs(line));
            selected.push(range.and_then(|(start, end)| {
                if line < start.line || line > end.line {
                    return None;
                }
                let from = if line == start.line { start.column } else { 0 };
                let to = if line == end.line {
                    end.column + 1
                } else {
                    columns
                };
                Some((from, to))
            }));
        }
        let cursor = self.terminal.cursor();
        let cursor_row = cursor.line + self.terminal.display_offset() as i32;
        let cursor = (self.terminal.cursor_visible()
            && (0..self.terminal.screen_lines() as i32).contains(&cursor_row))
        .then_some((cursor_row as usize, cursor.column));
        Frame {
            rows,
            selected,
            found: self.places_in_view(),
            cursor,
        }
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TerminalView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .track_focus(&self.focus_handle)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy_last_output_action))
            .on_action(cx.listener(Self::copy_as_one_line_action))
            .on_action(cx.listener(Self::scroll_page_up))
            .on_action(cx.listener(Self::scroll_page_down))
            .on_action(cx.listener(Self::open_search))
            .on_drop(cx.listener(|_, files: &ExternalPaths, _, cx| {
                cx.emit(TerminalViewEvent::FilesDropped(files.paths().to_vec()));
            }))
            .on_key_down(cx.listener(Self::key_down))
            .font_family(FONT_FAMILY)
            .text_size(px(FONT_SIZE))
            .line_height(px(LINE_HEIGHT))
            .text_color(rgb(FOREGROUND))
            .relative()
            .child(TerminalElement { view: cx.entity() })
            .children(self.paste_question())
            .children(self.context_menu(cx))
            .children(self.search_bar(cx))
    }
}

struct Frame {
    rows: Vec<Vec<Run>>,
    /// Per row: the selected columns, end exclusive.
    selected: Vec<Option<(usize, usize)>>,
    /// Per row: what an open search found, see `places_in_view`.
    found: Vec<Vec<(usize, usize, bool)>>,
    /// Row and column of the cursor in the view.
    cursor: Option<(usize, usize)>,
}

struct TerminalElement {
    view: Entity<TerminalView>,
}

struct TerminalPrepaint {
    hitbox: Hitbox,
    geometry: Geometry,
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = TerminalPrepaint;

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
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        // Font, size and line height come from the style of the ancestors.
        let text_style = window.text_style();
        let font_size = text_style.font_size.to_pixels(window.rem_size());
        let font_id = window.text_system().resolve_font(&text_style.font());
        // The advance, not `em_width`: that one is the narrower glyph box.
        let cell_width = window
            .text_system()
            .advance(font_id, font_size, 'm')
            .map(|advance| advance.width)
            .unwrap_or(font_size * 0.6);
        TerminalPrepaint {
            hitbox: window.insert_hitbox(bounds, HitboxBehavior::Normal),
            geometry: Geometry {
                bounds,
                cell_width,
                line_height: window.line_height(),
            },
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
        let geometry = prepaint.geometry;
        let hitbox = prepaint.hitbox.clone();
        let text_style = window.text_style();
        let font_size = text_style.font_size.to_pixels(window.rem_size());

        // Hands the geometry to the view without `cx.notify()`: this records
        // where the grid is, it does not change what is shown.
        let (frame, focused) = self.view.update(cx, |view, cx| {
            view.painted(geometry, cx);
            (view.frame(), view.focus_handle.is_focused(window))
        });
        let cell = |row: usize, from: usize, to: usize| {
            Bounds::new(
                point(
                    bounds.origin.x + geometry.cell_width * from,
                    bounds.origin.y + geometry.line_height * row,
                ),
                size(
                    geometry.cell_width * to.saturating_sub(from),
                    geometry.line_height,
                ),
            )
        };

        // Nothing clips to the element by itself.
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            // Back to front: pane, cell backgrounds, selection, cursor, text.
            // Where the cleared window has the colour of the background
            // already, painting it again only costs time.
            if cx
                .try_global::<Drawing>()
                .is_none_or(|drawing| drawing.fill_background)
            {
                window.paint_quad(fill(bounds, rgb(BACKGROUND)));
            }
            for (row, runs) in frame.rows.iter().enumerate() {
                for run in runs {
                    if let Some(background) = run.background {
                        let cells = cell(row, run.column, run.column + run.width);
                        window.paint_quad(fill(cells, rgb(background.to_hex())));
                    }
                }
            }
            for (row, found) in frame.found.iter().enumerate() {
                for (from, to, on_it) in found {
                    let cells = cell(row, *from, *to);
                    window.paint_quad(fill(cells, rgb(theme::MATCH)));
                    // The place the search stands on has a frame as well.
                    if *on_it {
                        window.paint_quad(outline(cells, rgb(theme::TEXT), BorderStyle::Solid));
                    }
                }
            }
            for (row, selected) in frame.selected.iter().enumerate() {
                if let Some((from, to)) = *selected {
                    window.paint_quad(fill(cell(row, from, to), rgb(SELECTION_BACKGROUND)));
                }
            }
            if let Some((row, column)) = frame.cursor {
                let cursor = cell(row, column, column + 1);
                if focused {
                    window.paint_quad(fill(cursor, rgba(CURSOR_COLOR)));
                } else {
                    // A pane that does not get the keys shows a hollow cursor.
                    window.paint_quad(outline(cursor, rgba(CURSOR_COLOR), BorderStyle::Solid));
                }
            }
            for (row, runs) in frame.rows.into_iter().enumerate() {
                for run in runs {
                    if run.text.trim_matches(' ').is_empty() && !run.underline && !run.strikethrough
                    {
                        continue;
                    }
                    let mut font = text_style.font();
                    if run.bold {
                        font.weight = FontWeight::BOLD;
                    }
                    if run.italic {
                        font.style = FontStyle::Italic;
                    }
                    let line = px(1.);
                    let text_run = TextRun {
                        len: run.text.len(),
                        font,
                        color: rgb(run.foreground.to_hex()).into(),
                        background_color: None,
                        underline: run.underline.then_some(UnderlineStyle {
                            thickness: line,
                            color: None,
                            wavy: false,
                        }),
                        strikethrough: run.strikethrough.then_some(StrikethroughStyle {
                            thickness: line,
                            color: None,
                        }),
                    };
                    // One glyph per cell holds for runs of ASCII; any other
                    // character is a run of its own and sits at its column.
                    let one_cell_each = run.text.len() == run.width;
                    let shaped = window.text_system().shape_line(
                        SharedString::from(run.text),
                        font_size,
                        &[text_run],
                        one_cell_each.then_some(geometry.cell_width),
                    );
                    let origin = point(
                        bounds.origin.x + geometry.cell_width * run.column,
                        bounds.origin.y + geometry.line_height * row,
                    );
                    let _ = shaped.paint(
                        origin,
                        geometry.line_height,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }
            }
        });

        // Mouse listeners are window-wide and live for one frame.
        window.on_mouse_event({
            let view = self.view.clone();
            let hitbox = hitbox.clone();
            move |event: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                    return;
                }
                view.update(cx, |view, cx| {
                    view.pressed(event.button, event.position, cx)
                });
            }
        });
        window.on_mouse_event({
            let view = self.view.clone();
            move |event: &MouseMoveEvent, phase, _window, cx| {
                // No hitbox test: a drag goes on outside the pane. Pointer
                // capture does not help, the hitbox is new in every frame.
                if phase != DispatchPhase::Bubble {
                    return;
                }
                view.update(cx, |view, cx| {
                    if event.pressed_button == Some(MouseButton::Left) {
                        view.mouse_drag(event.position, cx);
                    } else {
                        // The release happened where the window did not see it.
                        view.mouse_up(cx);
                    }
                });
            }
        });
        window.on_mouse_event({
            let view = self.view.clone();
            move |event: &MouseUpEvent, phase, _window, cx| {
                if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                    view.update(cx, |view, cx| view.mouse_up(cx));
                }
            }
        });
        window.on_mouse_event({
            let view = self.view.clone();
            move |event: &ScrollEvent, phase, window, cx| {
                // Not `is_hovered`: that is false after any key press.
                if phase == DispatchPhase::Bubble && hitbox.should_handle_scroll(window) {
                    view.update(cx, |view, cx| view.scroll(event, cx));
                }
            }
        });
    }
}
