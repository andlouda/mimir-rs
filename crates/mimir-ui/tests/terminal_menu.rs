//! The menu that a right click opens in a terminal pane.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    ClipboardItem, Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualContext,
    VisualTestContext,
};
use mimir_term::Terminal;
use mimir_ui::terminal::{self, Geometry, TerminalView, TerminalViewEvent};

type Events = Rc<RefCell<Vec<TerminalViewEvent>>>;

fn open(
    cx: &mut TestAppContext,
) -> (
    Entity<TerminalView>,
    &mut VisualTestContext,
    Events,
    Geometry,
) {
    cx.update(terminal::init);
    let mut terminal = Terminal::new(80, 24, 100);
    terminal.feed(b"first line\r\nsecond line");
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
    let geometry = view.read_with(cx, |view, _| view.geometry()).unwrap();
    (view, cx, events, geometry)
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

fn select_first_word(cx: &mut VisualTestContext, geometry: Geometry) {
    cx.simulate_mouse_down(
        geometry.cell_center(0, 0),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_move(
        geometry.cell_center(0, 4),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_up(
        geometry.cell_center(0, 4),
        MouseButton::Left,
        Modifiers::none(),
    );
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

#[gpui::test]
fn a_right_click_opens_the_menu_at_the_pointer(cx: &mut TestAppContext) {
    let (_view, cx, _events, geometry) = open(cx);
    assert!(cx.debug_bounds("context-menu").is_none());
    let position = geometry.cell_center(5, 10);

    right_click(cx, position);

    let menu = cx.debug_bounds("context-menu").expect("the menu is open");
    assert!(
        (menu.origin.x - position.x).abs() < gpui::px(2.)
            && (menu.origin.y - position.y).abs() < gpui::px(2.),
        "menu at {:?}, pointer at {position:?}",
        menu.origin
    );
    assert!(cx.debug_bounds("menu-copy").is_some());
    assert!(cx.debug_bounds("menu-paste").is_some());
}

#[gpui::test]
fn the_menu_stays_inside_the_pane(cx: &mut TestAppContext) {
    let (_view, cx, _events, geometry) = open(cx);
    let corner = gpui::point(
        geometry.bounds.right() - gpui::px(3.),
        geometry.bounds.bottom() - gpui::px(3.),
    );

    right_click(cx, corner);

    let menu = cx.debug_bounds("context-menu").expect("the menu is open");
    assert!(
        menu.right() <= geometry.bounds.right() + gpui::px(1.),
        "{menu:?}"
    );
    assert!(
        menu.bottom() <= geometry.bounds.bottom() + gpui::px(1.),
        "{menu:?}"
    );
}

#[gpui::test]
fn paste_from_the_menu_asks_to_paste_the_clipboard(cx: &mut TestAppContext) {
    let (_view, cx, events, geometry) = open(cx);
    cx.write_to_clipboard(ClipboardItem::new_string("from the clipboard".into()));
    right_click(cx, geometry.cell_center(5, 10));

    click_entry(cx, "menu-paste");

    assert_eq!(
        *events.borrow(),
        [TerminalViewEvent::Paste {
            text: "from the clipboard".into(),
            confirmed: false
        }]
    );
    assert!(cx.debug_bounds("context-menu").is_none(), "the menu closed");
}

#[gpui::test]
fn copy_from_the_menu_copies_the_selection(cx: &mut TestAppContext) {
    let (view, cx, _events, geometry) = open(cx);
    select_first_word(cx, geometry);
    // Something else lands in the clipboard in between.
    cx.write_to_clipboard(ClipboardItem::new_string("other".into()));
    right_click(cx, geometry.cell_center(5, 10));
    assert!(
        view.read_with(cx, |view, _| view.selection().is_some()),
        "the right click keeps the selection"
    );

    click_entry(cx, "menu-copy");

    assert_eq!(clipboard(cx).as_deref(), Some("first"));
    assert!(cx.debug_bounds("context-menu").is_none());
}

#[gpui::test]
fn copy_without_a_selection_does_nothing(cx: &mut TestAppContext) {
    let (_view, cx, events, geometry) = open(cx);
    cx.write_to_clipboard(ClipboardItem::new_string("kept".into()));
    right_click(cx, geometry.cell_center(5, 10));

    click_entry(cx, "menu-copy");

    assert_eq!(clipboard(cx).as_deref(), Some("kept"));
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn a_click_elsewhere_closes_the_menu_and_does_nothing_else(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx);
    select_first_word(cx, geometry);
    right_click(cx, geometry.cell_center(5, 10));

    cx.simulate_click(geometry.cell_center(20, 60), Modifiers::none());

    assert!(cx.debug_bounds("context-menu").is_none());
    assert!(
        view.read_with(cx, |view, _| view.selection().is_some()),
        "the click only closed the menu"
    );
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn escape_closes_the_menu_without_reaching_the_program(cx: &mut TestAppContext) {
    let (_view, cx, events, geometry) = open(cx);
    right_click(cx, geometry.cell_center(5, 10));

    cx.simulate_keystrokes("escape");

    assert!(cx.debug_bounds("context-menu").is_none());
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn typing_closes_the_menu_and_goes_to_the_program(cx: &mut TestAppContext) {
    let (_view, cx, events, geometry) = open(cx);
    right_click(cx, geometry.cell_center(5, 10));

    cx.simulate_keystrokes("x");

    assert!(cx.debug_bounds("context-menu").is_none());
    assert_eq!(*events.borrow(), [TerminalViewEvent::Input(b"x".to_vec())]);
}

/// Types `ls` at a prompt, presses Enter and lets the program answer.
fn run_ls(view: &Entity<TerminalView>, cx: &mut VisualTestContext, output: &str) {
    view.update(cx, |view, cx| view.feed(b"\r\n$ ls", cx));
    cx.simulate_keystrokes("enter");
    let output = format!("\r\n{output}$ ");
    view.update(cx, |view, cx| view.feed(output.as_bytes(), cx));
}

#[gpui::test]
fn the_output_of_the_last_command_is_copied_from_the_menu(cx: &mut TestAppContext) {
    let (view, cx, _events, geometry) = open(cx);
    run_ls(&view, cx, "one\r\ntwo\r\n");
    right_click(cx, geometry.cell_center(10, 10));

    click_entry(cx, "menu-copy-output");

    assert_eq!(clipboard(cx).as_deref(), Some("one\ntwo"));
    assert!(cx.debug_bounds("context-menu").is_none());
}

#[gpui::test]
fn without_a_command_the_entry_does_nothing(cx: &mut TestAppContext) {
    let (_view, cx, events, geometry) = open(cx);
    cx.write_to_clipboard(ClipboardItem::new_string("kept".into()));
    right_click(cx, geometry.cell_center(10, 10));

    click_entry(cx, "menu-copy-output");

    assert_eq!(clipboard(cx).as_deref(), Some("kept"));
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn output_that_is_no_longer_whole_is_copied_with_a_warning(cx: &mut TestAppContext) {
    cx.update(terminal::init);
    // Room for 50 rows of history only.
    let terminal = Terminal::new(80, 24, 50);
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
    let geometry = view.read_with(cx, |view, _| view.geometry()).unwrap();
    let lines: String = (0..500).map(|line| format!("line {line}\r\n")).collect();
    run_ls(&view, cx, &lines);
    events.borrow_mut().clear();
    right_click(cx, geometry.cell_center(10, 10));

    click_entry(cx, "menu-copy-output");

    let copied = clipboard(cx).expect("something was copied");
    assert!(copied.ends_with("line 499"), "{copied:?}");
    assert!(!copied.contains("line 0\n"));
    assert_eq!(*events.borrow(), [TerminalViewEvent::OutputIncomplete]);
}

#[gpui::test]
fn a_whole_output_gives_no_warning(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx);
    run_ls(&view, cx, "one\r\n");
    events.borrow_mut().clear();
    right_click(cx, geometry.cell_center(10, 10));

    click_entry(cx, "menu-copy-output");

    assert_eq!(*events.borrow(), []);
}
