//! Links are shown before they are opened, by pointer and by keyboard.

use super::*;

#[gpui::test]
fn a_click_on_a_link_tells_the_owner_its_target_and_does_nothing_else(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    cx.write_to_clipboard(ClipboardItem::new_string("kept".into()));
    show(
        &panel,
        cx,
        answer("See [the docs](https://example.org/vte) for more."),
    );
    assert_eq!(links(&panel, cx), [DOCS]);

    click(cx, "agent-panel-link-0");

    assert_eq!(
        *events.borrow(),
        [AgentPanelEvent::LinkChosen(DOCS.to_owned())]
    );
    assert_eq!(clipboard(cx).as_deref(), Some("kept"));

    // Beside the link a click tells nothing.
    events.borrow_mut().clear();
    let view = view_of(&panel, cx, 1, 0);
    for word in ["See", "more"] {
        let position = middle_of(&view, cx, 0, word);
        cx.simulate_click(position, Modifiers::none());
    }
    assert!(events.borrow().is_empty());
}

#[gpui::test]
fn a_link_shows_where_it_really_leads_before_it_is_opened(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    // The words of the second link name one address, the link another.
    show(
        &panel,
        cx,
        answer(
            "See [the docs](https://example.org/vte).\n\n\
             Then open [https://example.org/safe](https://example.net/other).",
        ),
    );
    assert_eq!(links(&panel, cx), [DOCS, "https://example.net/other"]);
    assert_eq!(target(&panel, cx), None);
    assert!(!shown(cx, "agent-panel-target"));
    assert!(shown(cx, "agent-panel-hint"));
    let foot = bounds(cx, "agent-panel-foot");
    let first_turn = bounds(cx, "agent-panel-turn-0");

    point_at(cx, "agent-panel-link-0");
    assert_eq!(target(&panel, cx).as_deref(), Some(DOCS));
    assert!(shown(cx, "agent-panel-target"));
    assert!(!shown(cx, "agent-panel-target-differs"));
    assert!(inside(
        bounds(cx, "agent-panel-target"),
        bounds(cx, "agent-panel")
    ));
    // The line is fixed: showing an address moves nothing in the list.
    assert_eq!(bounds(cx, "agent-panel-turn-0"), first_turn);
    assert!(near(bounds(cx, "agent-panel-foot").bottom(), foot.bottom()));

    // The address, not the words, and the panel says that they differ.
    point_at(cx, "agent-panel-link-1");
    assert_eq!(
        target(&panel, cx).as_deref(),
        Some("https://example.net/other")
    );
    assert!(shown(cx, "agent-panel-target-differs"));
    assert!(panel.read_with(cx, |panel, _| panel.target_differs()));

    // Nothing was opened by pointing.
    assert!(events.borrow().is_empty());
    click(cx, "agent-panel-link-1");
    assert_eq!(
        *events.borrow(),
        [AgentPanelEvent::LinkChosen(
            "https://example.net/other".to_owned()
        )]
    );

    // Off the links the line shows no address any more.
    point_at(cx, "agent-panel-band");
    assert_eq!(target(&panel, cx), None);
    assert!(!shown(cx, "agent-panel-target"));
}

#[gpui::test]
fn enter_chooses_the_link_with_the_keyboard_once_its_target_is_shown(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(
        &panel,
        cx,
        answer("See [the docs](https://example.org/vte) and https://ci.example.org/run/7 too."),
    );
    assert_eq!(links(&panel, cx), [DOCS, RUN]);
    cx.focus(&panel);
    assert_eq!(target(&panel, cx), None);

    cx.simulate_keystrokes("tab");
    assert!(outlined(cx, "agent-panel-link-0"));
    assert!(!outlined(cx, "agent-panel-link-1"));
    assert_eq!(target(&panel, cx).as_deref(), Some(DOCS));
    assert!(shown(cx, "agent-panel-target"));
    assert!(
        events.borrow().is_empty(),
        "the keyboard on a link opens nothing"
    );

    cx.simulate_keystrokes("enter");
    assert_eq!(
        *events.borrow(),
        [AgentPanelEvent::LinkChosen(DOCS.to_owned())]
    );

    cx.simulate_keystrokes("tab");
    assert!(outlined(cx, "agent-panel-link-1"));
    assert_eq!(target(&panel, cx).as_deref(), Some(RUN));
    cx.simulate_keystrokes("space");
    assert_eq!(
        *events.borrow(),
        [
            AgentPanelEvent::LinkChosen(DOCS.to_owned()),
            AgentPanelEvent::LinkChosen(RUN.to_owned())
        ]
    );
}

#[gpui::test]
fn the_keyboard_opens_only_what_the_fixed_line_shows(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(
        &panel,
        cx,
        answer("See [the docs](https://example.org/vte) and https://ci.example.org/run/7 too."),
    );
    cx.focus(&panel);
    cx.simulate_keystrokes("tab");
    assert_eq!(target(&panel, cx).as_deref(), Some(DOCS));

    // The pointer comes onto the other link: the line shows that one.
    point_at(cx, "agent-panel-link-1");
    assert_eq!(target(&panel, cx).as_deref(), Some(RUN));

    // Enter does not open a link whose address is not the one shown. It
    // shows the address of the link with the keyboard and opens nothing.
    cx.simulate_keystrokes("enter");
    assert!(events.borrow().is_empty());
    assert_eq!(target(&panel, cx).as_deref(), Some(DOCS));

    cx.simulate_keystrokes("enter");
    assert_eq!(
        *events.borrow(),
        [AgentPanelEvent::LinkChosen(DOCS.to_owned())]
    );
}

#[gpui::test]
fn a_target_that_is_not_on_the_web_cannot_be_chosen(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(
        &panel,
        cx,
        answer(
            "Now [run](javascript:alert(1)) it, [open](file:///etc/passwd) it, \
             [connect](ssh://host.example/) or go to \
             [https://example.org/safe](javascript:alert(2)).",
        ),
    );

    // None of them is a link: not for the pointer,
    assert!(links(&panel, cx).is_empty());
    assert!(!shown(cx, "agent-panel-link-0"));
    let view = view_of(&panel, cx, 1, 0);
    // (Of the last link a word in its middle: the line breaks inside the
    // address, and a place at the break is the end of one line and the
    // start of the next.)
    for word in ["run", "open", "connect", "safe"] {
        let position = middle_of(&view, cx, 0, word);
        cx.simulate_mouse_move(position, None::<MouseButton>, Modifiers::none());
        assert_eq!(target(&panel, cx), None, "{word}");
        cx.simulate_click(position, Modifiers::none());
    }
    assert!(events.borrow().is_empty());

    // and not for the keyboard, which finds nothing to stop at.
    cx.focus(&panel);
    cx.simulate_keystrokes("tab");
    assert!(outlined(cx, "agent-panel-close"));
    assert_eq!(target(&panel, cx), None);
    cx.simulate_keystrokes("shift-tab");
    assert!(outlined(cx, "agent-panel-close"));
    assert!(events.borrow().is_empty());
}

#[gpui::test]
fn a_bare_address_is_a_link_to_itself(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(
        &panel,
        cx,
        answer("The run is at https://ci.example.org/run/7."),
    );
    // Without the full stop of the sentence.
    assert_eq!(links(&panel, cx), [RUN]);

    point_at(cx, "agent-panel-link-0");
    assert_eq!(target(&panel, cx).as_deref(), Some(RUN));
    assert!(!panel.read_with(cx, |panel, _| panel.target_differs()));
    click(cx, "agent-panel-link-0");

    assert_eq!(
        *events.borrow(),
        [AgentPanelEvent::LinkChosen(RUN.to_owned())]
    );
}

#[gpui::test]
fn a_drag_that_starts_on_a_link_selects_and_opens_nothing(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(
        &panel,
        cx,
        answer("See [the docs](https://example.org/vte) for more."),
    );
    let view = view_of(&panel, cx, 1, 0);
    // "See the docs for more.": from the "d" of "docs" to behind "for".
    let from = middle_of(&view, cx, 0, "docs");
    let to = left_edge(&view, cx, 0, 16);

    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());

    assert!(events.borrow().is_empty());
    let copied = clipboard(cx).expect("the drag selected text");
    assert!(copied.ends_with("ocs for"), "{copied:?}");
}
