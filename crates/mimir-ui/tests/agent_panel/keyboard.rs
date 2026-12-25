//! The panel is walked, closed and left with the keyboard.

use super::*;

#[gpui::test]
fn tab_walks_links_and_copy_actions_in_the_order_they_are_read(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(
        &panel,
        cx,
        session(vec![
            user("Where is it? See https://example.org/typed"),
            agent(vec![
                tool("Read", "https://example.org/tool"),
                text(
                    "See [the docs](https://example.org/vte).\n\n\
                     ```sh\nmake\n```\n\n\
                     The run: https://ci.example.org/run/7\n",
                ),
            ]),
            says("And <https://example.org/last>."),
        ]),
    );
    // What the user typed and what a tool was called on are no links.
    assert_eq!(links(&panel, cx), [DOCS, RUN, "https://example.org/last"]);
    let stops = [
        "agent-panel-close",
        "agent-panel-link-0",
        "agent-panel-copy-0",
        "agent-panel-link-1",
        "agent-panel-link-2",
    ];
    let on = |cx: &mut VisualTestContext| -> Vec<&'static str> {
        stops
            .into_iter()
            .filter(|stop| outlined(cx, stop))
            .collect()
    };
    assert!(on(cx).is_empty(), "nothing has the keyboard yet");

    cx.focus(&panel);
    assert_eq!(on(cx), ["agent-panel-close"]);
    for stop in &stops[1..] {
        cx.simulate_keystrokes("tab");
        assert_eq!(on(cx), [*stop]);
    }
    // Behind the last one the keyboard is back in the band.
    cx.simulate_keystrokes("tab");
    assert_eq!(on(cx), ["agent-panel-close"]);

    // And back with Shift.
    for stop in stops[1..].iter().rev() {
        cx.simulate_keystrokes("shift-tab");
        assert_eq!(on(cx), [*stop]);
    }
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(on(cx), ["agent-panel-close"]);
    assert!(events.borrow().is_empty(), "walking opens nothing");

    // Enter on a copy action copies its code.
    cx.simulate_keystrokes("tab tab enter");
    assert_eq!(on(cx), ["agent-panel-copy-0"]);
    assert_eq!(clipboard(cx).as_deref(), Some("make"));
    assert_eq!(target(&panel, cx), None);
    assert!(events.borrow().is_empty());
}

#[gpui::test]
fn tab_starts_with_what_is_in_view_and_brings_what_it_reaches_into_view(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    let mut content = long(40);
    content.turns[1] = says("An early link: <https://example.org/early>.");
    content.turns[79] = says("A late link: <https://example.org/late>.");
    show(&panel, cx, content);
    assert!(shown(cx, "agent-panel-link-1"));
    assert!(!shown(cx, "agent-panel-link-0"));
    cx.focus(&panel);

    // The newest answer is in view: its link is the first stop, and the
    // list stays at its end.
    cx.simulate_keystrokes("tab");
    assert!(outlined(cx, "agent-panel-link-1"));
    assert_eq!(
        target(&panel, cx).as_deref(),
        Some("https://example.org/late")
    );
    assert!(follows(&panel, cx));
    assert!(!shown(cx, "agent-panel-newer"));

    // The one before it is far up: the list goes there.
    cx.simulate_keystrokes("shift-tab");
    assert!(outlined(cx, "agent-panel-link-0"));
    assert_eq!(
        target(&panel, cx).as_deref(),
        Some("https://example.org/early")
    );
    let turns = bounds(cx, "agent-panel-turns");
    let link = bounds(cx, "agent-panel-link-0");
    assert!(link.top() >= turns.top() - px(0.5) && link.bottom() <= turns.bottom() + px(0.5));
    assert!(!follows(&panel, cx));
}

#[gpui::test]
fn the_keyboard_arrives_on_the_way_out_and_on_nothing_that_opens(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(
        &panel,
        cx,
        answer("See [the docs](https://example.org/vte)."),
    );
    cx.focus(&panel);
    cx.simulate_keystrokes("tab");
    assert!(outlined(cx, "agent-panel-link-0"));

    // The keyboard leaves and comes back: it is not on the link any more.
    cx.update(|window, cx| window.blur(cx));
    assert!(!outlined(cx, "agent-panel-link-0"));
    assert_eq!(target(&panel, cx), None);
    cx.focus(&panel);
    assert!(outlined(cx, "agent-panel-close"));
    assert!(!outlined(cx, "agent-panel-link-0"));

    // A stray Enter closes the panel and opens nothing.
    cx.simulate_keystrokes("enter");
    assert_eq!(*events.borrow(), [AgentPanelEvent::Closed]);
}

#[gpui::test]
fn new_content_takes_the_keyboard_off_a_link_that_changed(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(
        &panel,
        cx,
        answer("See [the docs](https://example.org/vte)."),
    );
    cx.focus(&panel);
    cx.simulate_keystrokes("tab");
    assert_eq!(target(&panel, cx).as_deref(), Some(DOCS));

    // The same words now lead elsewhere. Enter must not open that.
    show(
        &panel,
        cx,
        answer("See [the docs](https://example.net/other)."),
    );
    assert_eq!(target(&panel, cx), None);
    assert!(outlined(cx, "agent-panel-close"));
    cx.simulate_keystrokes("enter");
    assert_eq!(*events.borrow(), [AgentPanelEvent::Closed]);
}

#[gpui::test]
fn escape_asks_the_owner_to_close_the_panel(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(
        &panel,
        cx,
        answer("See [the docs](https://example.org/vte)."),
    );

    // Without the keyboard Escape is not the panel's.
    cx.simulate_keystrokes("escape");
    assert!(events.borrow().is_empty());

    cx.focus(&panel);
    cx.simulate_keystrokes("escape");
    assert_eq!(*events.borrow(), [AgentPanelEvent::Closed]);

    // From a link as well, and a press into the text gives the keyboard.
    events.borrow_mut().clear();
    cx.update(|window, cx| window.blur(cx));
    let view = view_of(&panel, cx, 1, 0);
    let position = middle_of(&view, cx, 0, "See");
    cx.simulate_click(position, Modifiers::none());
    cx.simulate_keystrokes("tab escape");
    assert_eq!(*events.borrow(), [AgentPanelEvent::Closed]);
}

#[gpui::test]
fn the_close_action_asks_the_owner_once_and_does_nothing_else(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);

    // Without an agent the way out is there all the same.
    click(cx, "agent-panel-close");
    assert_eq!(*events.borrow(), [AgentPanelEvent::Closed]);

    show(&panel, cx, answer("An answer."));
    click(cx, "agent-panel-close");
    assert_eq!(
        *events.borrow(),
        [AgentPanelEvent::Closed, AgentPanelEvent::Closed]
    );
    // The panel shows what it showed: closing is the owner's to do.
    assert!(shown(cx, "agent-panel-turn-1"));
}

#[gpui::test]
fn nothing_paints_outside_the_panel_at_320_and_at_900_pixels(cx: &mut TestAppContext) {
    let (host, panel, cx, _events) = open_in_host(cx);
    let long_line = format!("echo {}", "x".repeat(5000));
    let content = PanelContent {
        agent: "Claude Code with a name that goes on and on".to_owned(),
        place: "a-host-with-a-long-name.example ~/src/a/directory/far/down/in/the/tree".to_owned(),
        state: PanelState::Waiting,
        skipped: 12,
        turns: vec![
            PanelTurn {
                time_ms: Some(1_797_638_400_000),
                ..user(&"a prompt without an end ".repeat(60))
            },
            PanelTurn {
                time_ms: Some(1_797_638_460_000),
                ..agent(vec![
                    tool("Bash", &"cargo test --workspace ".repeat(100)),
                    text(&format!(
                        "# A heading that is long enough to need more than one line here\n\n\
                         See [the docs](https://example.org/vte) and \
                         https://example.org/{}.\n\n\
                         ```sh\n{long_line}\n```\n\n\
                         | a | b |\n|---|---|\n| {} | 2 |\n\n\
                         > a quote\n\n- [x] done\n",
                        "a".repeat(300),
                        "wide ".repeat(80),
                    )),
                ])
            },
        ],
    };

    for width in [320., 900.] {
        host.update(cx, |host, cx| {
            host.width = width;
            cx.notify();
        });
        show(&panel, cx, content.clone());
        let whole = bounds(cx, "agent-panel");
        assert!(near(whole.size.width, px(width)), "{whole:?}");
        assert!(near(whole.right(), px(WINDOW)), "{whole:?}");
        assert_nothing_beside_the_panel(cx);

        // Nor with the keyboard on a link, whose address is long, and
        // with the list scrolled up and its marker shown.
        cx.focus(&panel);
        cx.simulate_keystrokes("tab tab");
        assert!(shown(cx, "agent-panel-target"));
        assert_nothing_beside_the_panel(cx);
        cx.simulate_keystrokes("home");
        assert_nothing_beside_the_panel(cx);
        for part in [
            "agent-panel-band",
            "agent-panel-state",
            "agent-panel-place",
            "agent-panel-close",
            "agent-panel-skipped",
            "agent-panel-turns",
            "agent-panel-foot",
        ] {
            let place = bounds(cx, part);
            assert!(
                inside(place, whole),
                "{width}: {part} is {place:?} in {whole:?}"
            );
        }
        cx.simulate_keystrokes("end");
        cx.update(|window, cx| window.blur(cx));
    }
}

#[gpui::test]
fn the_keys_of_the_panel_do_nothing_while_it_has_no_keyboard(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    cx.write_to_clipboard(ClipboardItem::new_string("kept".into()));
    show(
        &panel,
        cx,
        answer("See [the docs](https://example.org/vte).\n\n```sh\nmake\n```\n"),
    );

    cx.simulate_keystrokes("tab enter space escape end home pageup ctrl-shift-a ctrl-c");

    assert!(events.borrow().is_empty());
    assert_eq!(clipboard(cx).as_deref(), Some("kept"));
    assert_eq!(target(&panel, cx), None);
    for stop in [
        "agent-panel-close",
        "agent-panel-link-0",
        "agent-panel-copy-0",
    ] {
        assert!(!outlined(cx, stop), "{stop}");
    }
}
