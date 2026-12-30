//! Searching the scrollback of a pane: Ctrl+Shift+F opens a field, the
//! places found are marked, and keys go from one to the next.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{rgb, Entity, Hsla, TestAppContext, VisualContext, VisualTestContext};
use mimir_term::Terminal;
use mimir_ui::terminal::{self, TerminalView, TerminalViewEvent};
use mimir_ui::theme;

type Events = Rc<RefCell<Vec<TerminalViewEvent>>>;

fn open<'a>(
    cx: &'a mut TestAppContext,
    output: &str,
) -> (Entity<TerminalView>, &'a mut VisualTestContext, Events) {
    cx.update(terminal::init);
    let mut terminal = Terminal::new(80, 24, 1000);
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
    (view, cx, events)
}

/// What the program got as input.
fn input(events: &Events) -> Vec<u8> {
    events
        .borrow()
        .iter()
        .flat_map(|event| match event {
            TerminalViewEvent::Input(bytes) => bytes.clone(),
            _ => Vec::new(),
        })
        .collect()
}

fn query(view: &Entity<TerminalView>, cx: &mut VisualTestContext) -> Option<String> {
    view.read_with(cx, |view, cx| view.search_query(cx))
}

/// Which place the search stands on, counted from the oldest, and how many
/// there are.
fn status(view: &Entity<TerminalView>, cx: &mut VisualTestContext) -> Option<(usize, usize)> {
    view.read_with(cx, |view, _| view.search_status())
}

/// How many painted rectangles have this colour, as background or border.
fn painted(cx: &mut VisualTestContext, colour: u32) -> usize {
    let colour: Hsla = rgb(colour).into();
    cx.update(|window, _| {
        window
            .painted_quads()
            .iter()
            .filter(|quad| {
                quad.background.as_solid() == Some(colour) || quad.border_color == colour
            })
            .count()
    })
}

/// Sixty numbered lines; the word stands in three of them.
fn sixty_lines() -> String {
    (1..=60)
        .map(|line| match line {
            5 | 40 | 58 => format!("{line} needle\r\n"),
            _ => format!("{line}\r\n"),
        })
        .collect()
}

#[gpui::test]
fn the_search_key_opens_a_field_that_takes_the_keys(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx, "some output\r\n");
    assert_eq!(query(&view, cx), None);

    cx.simulate_keystrokes("ctrl-shift-f");
    assert_eq!(query(&view, cx).as_deref(), Some(""));
    assert_eq!(status(&view, cx), None, "nothing is searched for yet");

    cx.simulate_input("out");
    assert_eq!(query(&view, cx).as_deref(), Some("out"));
    assert_eq!(status(&view, cx), Some((1, 1)));
    // What is typed into the field is not input for the program.
    assert_eq!(input(&events), b"");
    assert!(cx.debug_bounds("terminal-search").is_some());
}

#[gpui::test]
fn the_search_stands_on_the_newest_place_and_keys_go_through_the_others(cx: &mut TestAppContext) {
    let (view, cx, _events) = open(cx, &sixty_lines());
    cx.simulate_keystrokes("ctrl-shift-f");

    cx.simulate_input("needle");
    assert_eq!(status(&view, cx), Some((3, 3)));

    // Enter and the up arrow go to older places, the down arrow and
    // Shift+Enter to newer ones; at either end it goes round.
    cx.simulate_keystrokes("enter");
    assert_eq!(status(&view, cx), Some((2, 3)));
    cx.simulate_keystrokes("up");
    assert_eq!(status(&view, cx), Some((1, 3)));
    cx.simulate_keystrokes("enter");
    assert_eq!(status(&view, cx), Some((3, 3)));
    cx.simulate_keystrokes("down");
    assert_eq!(status(&view, cx), Some((1, 3)));
    cx.simulate_keystrokes("shift-enter");
    assert_eq!(status(&view, cx), Some((2, 3)));
}

#[gpui::test]
fn a_place_in_the_scrollback_is_brought_into_view(cx: &mut TestAppContext) {
    let (view, cx, _events) = open(cx, &sixty_lines());
    cx.simulate_keystrokes("ctrl-shift-f");
    cx.simulate_input("needle");
    // The newest place, in line 58, is on the screen: nothing scrolls.
    assert_eq!(
        view.read_with(cx, |view, _| view.terminal().display_offset()),
        0
    );

    // The oldest, in line 5, is far up.
    cx.simulate_keystrokes("up up");
    assert_eq!(status(&view, cx), Some((1, 3)));

    let (offset, rows) = view.read_with(cx, |view, _| {
        (
            view.terminal().display_offset() as i32,
            view.terminal().screen_lines() as i32,
        )
    });
    assert!(offset > 0);
    // Line 5 of 60, with the prompt row below them: 61 rows in all, the
    // last 24 on the screen. Line 5 is row 4 - (61 - 24).
    let row = 4 - (61 - rows);
    assert!(
        (-offset..-offset + rows).contains(&row),
        "row {row}, offset {offset}"
    );
}

#[gpui::test]
fn places_that_are_shown_are_marked_and_the_one_the_search_stands_on_is_framed(
    cx: &mut TestAppContext,
) {
    let (_view, cx, _events) = open(cx, &sixty_lines());
    assert_eq!(painted(cx, theme::MATCH), 0);
    cx.simulate_keystrokes("ctrl-shift-f");

    cx.simulate_input("needle");

    // Lines 40 and 58 are on the screen, line 5 is not: two marks, and a
    // frame of four sides around the newest. The field of the search has a
    // border of the same colour; it lies at the right edge of the pane.
    assert_eq!(painted(cx, theme::MATCH), 2);
    assert_eq!(frame_sides(cx), 4);

    // On the place in line 40 the frame is there, not here.
    cx.simulate_keystrokes("up");
    assert_eq!(painted(cx, theme::MATCH), 2);
    assert_eq!(frame_sides(cx), 4);
}

/// The sides of frames in the left half of the grid, where the lines of the
/// output begin and the field of the search is not.
fn frame_sides(cx: &mut VisualTestContext) -> usize {
    let frame: Hsla = rgb(theme::TEXT).into();
    cx.update(|window, _| {
        let half = 200. * window.scale_factor();
        window
            .painted_quads()
            .iter()
            .filter(|quad| quad.bounds.origin.x.0 < half)
            .filter(|quad| quad.background.as_solid() == Some(frame) || quad.border_color == frame)
            .count()
    })
}

#[gpui::test]
fn escape_closes_the_search_and_gives_the_keys_back_to_the_program(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx, &sixty_lines());
    cx.simulate_keystrokes("ctrl-shift-f");
    cx.simulate_input("needle");
    cx.simulate_keystrokes("up up");

    cx.simulate_keystrokes("escape");

    assert_eq!(query(&view, cx), None);
    assert_eq!(painted(cx, theme::MATCH), 0);
    assert!(cx.debug_bounds("terminal-search").is_none());
    assert_eq!(
        input(&events),
        b"",
        "the key that closed the search is no input"
    );
    cx.simulate_keystrokes("x");
    assert_eq!(input(&events), b"x");
    // A key press brings the pane back to its end, as always.
    assert_eq!(
        view.read_with(cx, |view, _| view.terminal().display_offset()),
        0
    );
}

#[gpui::test]
fn small_letters_find_both_cases_and_a_capital_only_its_own(cx: &mut TestAppContext) {
    let (view, cx, _events) = open(cx, "Needle needle NEEDLE\r\n");
    cx.simulate_keystrokes("ctrl-shift-f");

    cx.simulate_input("needle");
    assert_eq!(status(&view, cx), Some((3, 3)));

    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("Needle");
    assert_eq!(status(&view, cx), Some((1, 1)));

    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("nothing like it");
    assert_eq!(status(&view, cx), Some((0, 0)));
}

#[gpui::test]
fn what_the_program_writes_while_the_search_is_open_is_found_too(cx: &mut TestAppContext) {
    let (view, cx, _events) = open(cx, "needle\r\n");
    cx.simulate_keystrokes("ctrl-shift-f");
    cx.simulate_input("needle");
    assert_eq!(status(&view, cx), Some((1, 1)));

    view.update(cx, |view, cx| view.feed(b"another needle\r\n", cx));
    // The places are counted again once the output has been quiet for a
    // moment, not for every piece of it.
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();

    assert_eq!(status(&view, cx).map(|(_, total)| total), Some(2));
}

#[gpui::test]
fn the_search_key_goes_back_into_an_open_search(cx: &mut TestAppContext) {
    let (view, cx, events) = open(cx, &sixty_lines());
    cx.simulate_keystrokes("ctrl-shift-f");
    cx.simulate_input("need");
    // The keyboard goes to the pane, as by a click into it.
    cx.focus(&view);
    cx.simulate_keystrokes("x");
    assert_eq!(input(&events), b"x");

    cx.simulate_keystrokes("ctrl-shift-f");
    cx.simulate_input("le");

    assert_eq!(query(&view, cx).as_deref(), Some("needle"));
    assert_eq!(input(&events), b"x");
}

/// The search has a visible way out beside Escape (`docs/SPEC.md`, "Jede
/// Meldung lässt sich schließen").
#[gpui::test]
fn the_search_is_closed_with_the_pointer(cx: &mut TestAppContext) {
    let (view, cx, _events) = open(cx, &sixty_lines());
    cx.simulate_keystrokes("ctrl-shift-f");
    let close = cx
        .debug_bounds("terminal-search-close")
        .expect("a control that closes it");
    cx.simulate_click(close.center(), gpui::Modifiers::none());
    assert_eq!(query(&view, cx), None);
    assert!(cx.debug_bounds("terminal-search").is_none());
}
