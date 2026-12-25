//! Addresses on the web in a terminal pane (docs/SPEC.md, section "Terminal
//! und Copy/Paste", "Links"): Ctrl and a click chooses one, also where the
//! terminal broke it over rows, and the pane tells its owner. The pane opens
//! nothing itself.
//!
//! Where the addresses are, cell by cell, is tested without a window in
//! `crates/mimir-term/tests/links.rs`. Positions come from the geometry the
//! element reports, never from fixed pixel values.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    rgb, ClipboardItem, Entity, Hsla, Modifiers, MouseButton, Pixels, Point, TestAppContext,
    VisualContext, VisualTestContext,
};
use mimir_term::Terminal;
use mimir_ui::terminal::{
    self, shortened_target, Geometry, LinkTarget, TerminalView, TerminalViewEvent, LINK_UNDERLINE,
};

#[path = "terminal_links/linked_words.rs"]
mod linked_words;
#[path = "terminal_links/references.rs"]
mod references;
#[path = "terminal_links/written_addresses.rs"]
mod written_addresses;

type Events = Rc<RefCell<Vec<TerminalViewEvent>>>;

/// 44 characters. In a pane of 20 columns, behind "see ", it takes the
/// columns 4 to 19 of the first row, all of the second row and the columns
/// 0 to 7 of the third; " done" follows it there.
const ADDRESS: &str = "https://example.org/a/long/path/that/goes/on";

/// The cells of [`ADDRESS`] in such a pane, as the underline covers them:
/// the row, and the columns from and to, the end not included.
const ITS_CELLS: [(usize, usize, usize); 3] = [(0, 4, 20), (1, 0, 20), (2, 0, 8)];

fn wrapped() -> String {
    format!("see {ADDRESS} done")
}

/// A pane with the keyboard, `columns` wide, that shows `output`.
fn open<'a>(
    cx: &'a mut TestAppContext,
    columns: usize,
    output: &str,
) -> (
    Entity<TerminalView>,
    &'a mut VisualTestContext,
    Events,
    Geometry,
) {
    cx.update(terminal::init);
    let mut terminal = Terminal::new(columns, 24, 100);
    terminal.feed(output.as_bytes());
    let (view, cx) = cx.add_window_view(|_window, cx| TerminalView::new(terminal, cx));
    let events = Events::default();
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&view, move |_, event: &TerminalViewEvent, _| {
            events.borrow_mut().push(event.clone())
        })
        .detach();
    });
    cx.focus(&view);
    let geometry = view
        .read_with(cx, |view, _| view.geometry())
        .expect("the element was painted");
    (view, cx, events, geometry)
}

/// The addresses the pane told its owner to open, in order.
fn chosen(events: &Events) -> Vec<String> {
    events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            TerminalViewEvent::LinkChosen(address) => Some(address.clone()),
            _ => None,
        })
        .collect()
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

fn selected(view: &Entity<TerminalView>, cx: &mut VisualTestContext) -> Option<String> {
    view.read_with(cx, |view, _| view.selected_text())
}

/// Moves the pointer with no button held.
fn point_at(cx: &mut VisualTestContext, position: Point<Pixels>, modifiers: Modifiers) {
    cx.simulate_mouse_move(position, None, modifiers);
}

fn drag(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>, modifiers: Modifiers) {
    cx.simulate_mouse_down(from, MouseButton::Left, modifiers);
    cx.simulate_mouse_move(to, MouseButton::Left, modifiers);
    cx.simulate_mouse_up(to, MouseButton::Left, modifiers);
}

fn right_click(cx: &mut VisualTestContext, position: Point<Pixels>) {
    cx.simulate_mouse_down(position, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(position, MouseButton::Right, Modifiers::none());
}

fn click_entry(cx: &mut VisualTestContext, entry: &'static str) {
    let bounds = cx
        .debug_bounds(entry)
        .unwrap_or_else(|| panic!("the menu has no entry {entry}"));
    cx.simulate_click(bounds.center(), Modifiers::none());
}

/// The cells under which the line of an address is painted: per row the
/// columns from and to, the end not included, the rows from the top.
fn underlined(cx: &mut VisualTestContext, geometry: Geometry) -> Vec<(usize, usize, usize)> {
    let line: Hsla = rgb(LINK_UNDERLINE).into();
    let cell_width = f32::from(geometry.cell_width);
    let line_height = f32::from(geometry.line_height);
    let mut cells: Vec<(usize, usize, usize)> = cx.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .filter(|quad| quad.background.as_solid() == Some(line))
            .map(|quad| {
                let left = quad.bounds.origin.x.0 / scale - f32::from(geometry.bounds.origin.x);
                let top = quad.bounds.origin.y.0 / scale - f32::from(geometry.bounds.origin.y);
                let width = quad.bounds.size.width.0 / scale;
                let height = quad.bounds.size.height.0 / scale;
                assert!(
                    height < line_height / 2.,
                    "a line under the text, not an area: {height} pixels high"
                );
                (
                    (top / line_height).floor() as usize,
                    (left / cell_width).round() as usize,
                    ((left + width) / cell_width).round() as usize,
                )
            })
            .collect()
    });
    cells.sort_unstable();
    cells
}

// Text a program linked to a target of its own (OSC 8), as Claude Code
// shows "MR !222" for the page of a merge request (docs/SPEC.md, "Links mit
// eigenem Ziel").

/// The page the merge request link leads to.
const MR: &str = "https://gitlab.example/g/p/-/merge_requests/222";

/// `words` linked to `target`.
fn osc8(target: &str, words: &str) -> String {
    format!("\x1b]8;;{target}\x1b\\{words}\x1b]8;;\x1b\\")
}

/// "see MR !222 now": the linked words in the columns 4 to 10 of row 0.
fn merge_request() -> String {
    format!("see {} now", osc8(MR, "MR !222"))
}

fn target_shown(view: &Entity<TerminalView>, cx: &mut VisualTestContext) -> Option<LinkTarget> {
    view.read_with(cx, |view, _| view.link_target_shown())
}
