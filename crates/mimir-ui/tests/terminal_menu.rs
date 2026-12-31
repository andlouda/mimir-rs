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

fn primary(cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, cx| cx.read_from_primary())
        .and_then(|item| item.text())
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

/// Selects from the first cell of `from_row` to `to_column` of `to_row`.
fn select_rows(
    cx: &mut VisualTestContext,
    geometry: Geometry,
    from_row: usize,
    to_row: usize,
    to_column: usize,
) {
    let end = geometry.cell_center(to_row, to_column);
    cx.simulate_mouse_down(
        geometry.cell_center(from_row, 0),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
}

#[gpui::test]
fn a_selection_is_copied_as_one_line_from_the_menu(cx: &mut TestAppContext) {
    let (view, cx, _events, geometry) = open(cx);
    // A program wrapped a long address itself and indented the rest.
    view.update(cx, |view, cx| {
        view.feed(
            b"\r\n\r\nhttps://example.com/a/very/long/\r\n    path/that/goes/on",
            cx,
        )
    });
    select_rows(cx, geometry, 3, 4, 20);
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("https://example.com/a/very/long/\n    path/that/goes/on"),
        "selecting copies the text as it stands"
    );
    right_click(cx, geometry.cell_center(10, 10));

    click_entry(cx, "menu-copy-one-line");

    assert_eq!(
        clipboard(cx).as_deref(),
        Some("https://example.com/a/very/long/path/that/goes/on")
    );
}

#[gpui::test]
fn one_line_without_a_selection_does_nothing(cx: &mut TestAppContext) {
    let (_view, cx, events, geometry) = open(cx);
    cx.write_to_clipboard(ClipboardItem::new_string("kept".into()));
    right_click(cx, geometry.cell_center(10, 10));

    click_entry(cx, "menu-copy-one-line");

    assert_eq!(clipboard(cx).as_deref(), Some("kept"));
    assert_eq!(*events.borrow(), []);
}

#[gpui::test]
fn text_selected_in_the_box_of_an_agent_is_copied_without_the_frame(cx: &mut TestAppContext) {
    let (view, cx, _events, geometry) = open(cx);
    let boxed = "\r\n\r\n\
        \u{256d}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{256e}\r\n\
        \u{2502} fn main() \u{2502}\r\n\
        \u{2502}     run() \u{2502}\r\n\
        \u{2570}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{256f}";
    view.update(cx, |view, cx| view.feed(boxed.as_bytes(), cx));

    select_rows(cx, geometry, 3, 6, 12);

    assert_eq!(clipboard(cx).as_deref(), Some("fn main()\n    run()"));
    assert_eq!(primary(cx).as_deref(), Some("fn main()\n    run()"));
}

#[gpui::test]
fn lines_that_only_look_like_a_frame_on_one_side_stay_as_they_are(cx: &mut TestAppContext) {
    let (view, cx, _events, geometry) = open(cx);
    // What `tree` prints.
    let tree =
        "\r\n\r\n\u{251c}\u{2500}\u{2500} src\r\n\u{2502}   \u{2514}\u{2500}\u{2500} main.rs";
    view.update(cx, |view, cx| view.feed(tree.as_bytes(), cx));

    select_rows(cx, geometry, 3, 4, 20);

    assert_eq!(
        clipboard(cx).as_deref(),
        Some("\u{251c}\u{2500}\u{2500} src\n\u{2502}   \u{2514}\u{2500}\u{2500} main.rs")
    );
}

#[gpui::test]
fn the_menu_asks_the_owner_to_name_the_pane(cx: &mut TestAppContext) {
    let (_view, cx, events, geometry) = open(cx);
    right_click(cx, geometry.cell_center(5, 10));

    click_entry(cx, "menu-rename-pane");

    assert!(cx.debug_bounds("context-menu").is_none());
    // The pane opens no field itself: its owner has the header.
    assert_eq!(*events.borrow(), [TerminalViewEvent::RenameRequested]);
}

#[gpui::test]
fn the_menu_offers_to_detach_only_a_pane_held_in_a_session(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx);
    right_click(cx, geometry.cell_center(5, 10));
    assert!(cx.debug_bounds("context-menu").is_some());
    // The owner has not said that the pane is in a session: no entry.
    assert!(cx.debug_bounds("menu-detach-pane").is_none());
    cx.simulate_keystrokes("escape");

    view.update(cx, |view, cx| view.set_detachable(true, cx));
    right_click(cx, geometry.cell_center(5, 10));
    click_entry(cx, "menu-detach-pane");

    assert!(cx.debug_bounds("context-menu").is_none());
    // The pane closes nothing itself: its owner asks the core.
    assert_eq!(*events.borrow(), [TerminalViewEvent::DetachRequested]);
}

#[gpui::test]
fn the_menu_asks_the_owner_to_close_the_pane_to_ai_or_open_it_and_says_which_way(
    cx: &mut TestAppContext,
) {
    let (view, cx, events, geometry) = open(cx);
    // Every pane is open until its owner says otherwise.
    assert!(!view.read_with(cx, |view, _| view.closed_to_ai()));
    right_click(cx, geometry.cell_center(5, 10));
    assert!(cx.debug_bounds("menu-isolation").is_some());
    // The entry of the switch for simple commands went on 31 December 2026.
    assert!(cx.debug_bounds("menu-simple-commands").is_none());
    let words = view.read_with(cx, |view, _| view.access_words());
    assert_eq!(words, "Close to AI");

    click_entry(cx, "menu-isolation");
    assert!(cx.debug_bounds("context-menu").is_none());
    // The pane closes nothing itself: its owner does.
    assert_eq!(*events.borrow(), [TerminalViewEvent::IsolationRequested]);

    // Told by its owner that it is closed, the entry offers the way back,
    // and that a question comes first.
    view.update(cx, |view, cx| view.set_closed_to_ai(true, cx));
    let words = view.read_with(cx, |view, _| view.access_words());
    assert_eq!(words, "Open to AI…");
    right_click(cx, geometry.cell_center(5, 10));
    click_entry(cx, "menu-isolation");
    assert_eq!(
        *events.borrow(),
        [
            TerminalViewEvent::IsolationRequested,
            TerminalViewEvent::IsolationRequested
        ]
    );
}

// How wide the menu is and where it stands, at the widths and text sizes
// the window is used at.

/// The windows the menu is looked at in: a usual one and a small laptop's
/// screen, each at the default text size and the largest.
const WINDOWS: [(f32, u32); 4] = [(1200., 14), (1200., 20), (640., 14), (640., 20)];
const HEIGHT: f32 = 700.;

/// Makes the window this wide at this text size and gives back where the
/// grid of the pane is now.
fn resize(
    view: &Entity<TerminalView>,
    cx: &mut VisualTestContext,
    width: f32,
    text_size: u32,
) -> Geometry {
    let text_size = mimir_ui::theme::TextSize::from_pixels(text_size).expect("a step");
    cx.update(|window, _| mimir_ui::theme::apply_text_size(text_size, window));
    cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(HEIGHT)));
    cx.run_until_parked();
    view.read_with(cx, |view, _| view.geometry()).unwrap()
}

/// How wide a text is in the type of the menu at this scale. The text
/// system of the tests gives every character six tenths of the size of
/// the type, as the real terminal type does within a hundredth.
fn menu_text_width(text: &str, scale: f32) -> f32 {
    text.chars().count() as f32 * 0.6 * 13. * scale
}

/// The entries of the menu with their words and the keys they show, in
/// the language of the tests.
fn entries_with_words(
    view: &Entity<TerminalView>,
    cx: &mut VisualTestContext,
) -> Vec<(&'static str, String, Option<&'static str>)> {
    let words = |key: &str| mimir_ui::text(key, "en");
    let access = view.read_with(cx, |view, _| view.access_words());
    vec![
        ("menu-copy", words("menu.copy"), Some("ctrl-shift-c")),
        ("menu-copy-one-line", words("menu.copy_one_line"), None),
        ("menu-paste", words("menu.paste"), Some("ctrl-shift-v")),
        ("menu-copy-output", words("menu.copy_output"), None),
        (
            "menu-rename-pane",
            words("menu.rename_pane"),
            Some("ctrl-shift-r"),
        ),
        ("menu-public-key", words("menu.public_key"), None),
        ("menu-isolation", access, Some("ctrl-shift-i")),
        (
            "menu-auto-mode",
            words("menu.auto_mode"),
            Some("ctrl-shift-t"),
        ),
        (
            "menu-auto-all-off",
            words("menu.auto_all_off"),
            Some("ctrl-shift-alt-t"),
        ),
        ("menu-record", words("menu.record"), Some("ctrl-shift-h")),
    ]
}

#[gpui::test]
fn every_entry_of_the_menu_stands_whole_inside_it_at_every_width_and_text_size(
    cx: &mut TestAppContext,
) {
    let (view, cx, _events, _geometry) = open(cx);
    for (width, text_size) in WINDOWS {
        let geometry = resize(&view, cx, width, text_size);
        let scale = text_size as f32 / 14.;
        let at = format!("{width} px, text size {text_size}");
        right_click(cx, geometry.cell_center(2, 2));
        let menu = cx.debug_bounds("context-menu").expect("the menu is open");
        for (selector, words, keys) in entries_with_words(&view, cx) {
            let entry = cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("no {selector} at {at}"));
            // The words, the keys beside them and the insets of the entry.
            let keys = keys.map_or(0., |keys| {
                2. * 8. * scale + menu_text_width(&mimir_ui::shortcuts::display(keys), scale)
            });
            let needed = menu_text_width(&words, scale) + keys + 2. * 12. * scale;
            assert!(
                f32::from(entry.size.width) >= needed - 1.,
                "{at}: \"{words}\" needs {needed} and has {entry:?}"
            );
            assert!(
                entry.left() >= menu.left() - gpui::px(0.5)
                    && entry.right() <= menu.right() + gpui::px(0.5),
                "{at}: {selector} {entry:?} runs out of the menu {menu:?}"
            );
        }
        cx.simulate_keystrokes("escape");
    }
}

#[gpui::test]
fn the_menu_opened_near_an_edge_stays_inside_the_window(cx: &mut TestAppContext) {
    let (view, cx, _events, _geometry) = open(cx);
    for (width, text_size) in WINDOWS {
        let geometry = resize(&view, cx, width, text_size);
        let at = format!("{width} px, text size {text_size}");
        let corners = [
            gpui::point(
                geometry.bounds.right() - gpui::px(3.),
                geometry.bounds.top() + gpui::px(3.),
            ),
            gpui::point(
                geometry.bounds.right() - gpui::px(3.),
                geometry.bounds.bottom() - gpui::px(3.),
            ),
            gpui::point(
                geometry.bounds.left() + gpui::px(3.),
                geometry.bounds.bottom() - gpui::px(3.),
            ),
        ];
        for corner in corners {
            right_click(cx, corner);
            let menu = cx.debug_bounds("context-menu").expect("the menu is open");
            let slack = gpui::px(0.5);
            assert!(
                menu.left() >= -slack
                    && menu.right() <= gpui::px(width) + slack
                    && menu.top() >= -slack
                    && menu.bottom() <= gpui::px(HEIGHT) + slack,
                "{at}, opened at {corner:?}: {menu:?}"
            );
            cx.simulate_keystrokes("escape");
        }
    }
}

#[gpui::test]
fn the_menu_shows_the_keys_of_the_entries_that_have_some(cx: &mut TestAppContext) {
    let (view, cx, _events, geometry) = open(cx);
    right_click(cx, geometry.cell_center(5, 10));
    let scale = 1.;
    for (selector, _words, keys) in entries_with_words(&view, cx) {
        let name: &'static str = Box::leak(format!("{selector}-keys").into_boxed_str());
        let shown = cx.debug_bounds(name);
        let Some(keys) = keys else {
            assert!(shown.is_none(), "{selector} has no keys");
            continue;
        };
        let shown = shown.unwrap_or_else(|| panic!("{selector} shows no keys"));
        let entry = cx.debug_bounds(selector).expect("the entry");
        let label: &'static str = Box::leak(format!("{selector}-label").into_boxed_str());
        let label = cx.debug_bounds(label).expect("the words of the entry");
        // Beside the words, at the right end of the entry, whole.
        assert!(
            shown.left() >= label.right(),
            "{selector}: {label:?} {shown:?}"
        );
        assert!(
            shown.right() <= entry.right() + gpui::px(0.5),
            "{selector}: {shown:?} {entry:?}"
        );
        assert!(
            f32::from(shown.size.width)
                >= menu_text_width(&mimir_ui::shortcuts::display(keys), scale) - 0.5,
            "{selector}: {shown:?}"
        );
    }
}

#[gpui::test]
fn the_menu_asks_the_owner_to_show_the_record_of_the_pane(cx: &mut TestAppContext) {
    let (_view, cx, events, geometry) = open(cx);
    right_click(cx, geometry.cell_center(5, 10));
    // In every pane, as the action in the agent panel: the page says when
    // nothing is recorded.
    assert!(cx.debug_bounds("menu-record").is_some());

    click_entry(cx, "menu-record");

    assert!(cx.debug_bounds("context-menu").is_none());
    // The pane shows no page itself: its owner does.
    assert_eq!(*events.borrow(), [TerminalViewEvent::RecordRequested]);
}

/// Fails if an entry of the menu can be reached with the pointer alone, if a
/// key of the open menu reaches the program, or if the menu takes a key that
/// opened no menu.
#[gpui::test]
fn the_menu_is_opened_walked_and_used_with_keys(cx: &mut TestAppContext) {
    let (view, cx, events, _geometry) = open(cx);
    run_ls(&view, cx, "one\r\ntwo\r\n");
    events.borrow_mut().clear();

    cx.simulate_keystrokes("ctrl-shift-f10");
    assert!(cx.debug_bounds("context-menu").is_some());
    // "Copy" is off without a selection, so the first is "Paste"; the next one
    // is the output of the last command.
    let chosen = |cx: &mut VisualTestContext| cx.debug_bounds("menu-chosen").expect("chosen");
    let entry = |cx: &mut VisualTestContext, name| cx.debug_bounds(name).expect("an entry");
    let paste = entry(cx, "menu-paste");
    assert!(paste.contains(&chosen(cx).center()));
    cx.simulate_keystrokes("down");
    let output = entry(cx, "menu-copy-output");
    assert!(output.contains(&chosen(cx).center()));
    cx.simulate_keystrokes("enter");
    assert_eq!(clipboard(cx).as_deref(), Some("one\ntwo"));
    assert!(cx.debug_bounds("context-menu").is_none());

    // Up from the first is the last, and Escape or a letter only closes.
    for key in ["escape", "x"] {
        cx.simulate_keystrokes("ctrl-shift-f10 up");
        let last = entry(cx, "menu-record");
        assert!(last.contains(&chosen(cx).center()));
        cx.simulate_keystrokes(key);
        assert!(cx.debug_bounds("context-menu").is_none(), "{key}");
    }
    assert_eq!(*events.borrow(), []);
    cx.simulate_keystrokes("x");
    assert_eq!(*events.borrow(), [TerminalViewEvent::Input(b"x".to_vec())]);
}

/// Finding L3 of the review of `cee393bc`: the menu kept the place of the
/// chosen entry, and an entry in front of it that went had Enter run its
/// neighbour. Fails if Enter does anything but what the marked entry says: the
/// paste stood where "Copy as one line" had been.
#[gpui::test]
fn an_entry_that_goes_does_not_move_the_choice_to_its_neighbour(cx: &mut TestAppContext) {
    let (view, cx, events, geometry) = open(cx);
    // Text nobody sees: a copy leaves it out, and the menu offers it raw.
    view.update(cx, |view, cx| view.feed(b"\x1b[H\x1b[8mno\x1b[0m", cx));
    select_first_word(cx, geometry);
    cx.simulate_keystrokes("ctrl-shift-f10");
    assert!(cx.debug_bounds("menu-copy-raw").is_some());
    cx.simulate_keystrokes("down down");
    let chosen = cx.debug_bounds("menu-chosen").expect("chosen");
    let one_line = cx.debug_bounds("menu-copy-one-line").expect("an entry");
    assert!(one_line.contains(&chosen.center()));

    // The program clears the screen, and the selection goes with it.
    view.update(cx, |view, cx| view.feed(b"\x1b[2J\x1b[Hnew", cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("menu-copy-raw").is_none());
    events.borrow_mut().clear();
    cx.simulate_keystrokes("enter");
    assert!(cx.debug_bounds("context-menu").is_none());
    assert_eq!(*events.borrow(), [], "nothing is pasted");
}
