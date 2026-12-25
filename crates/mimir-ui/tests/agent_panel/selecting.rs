//! Text of the panel is selected and copied.

use super::*;

#[gpui::test]
fn what_the_user_typed_stands_behind_a_prompt_sign(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(
        &panel,
        cx,
        session(vec![
            user("fix the parser, it loses the last byte"),
            says("The bug is in `advance`."),
        ]),
    );

    // The shape tells the two apart, not a colour: what was typed has the
    // sign of a prompt before it and stands further in.
    let sign = bounds(cx, "agent-panel-prompt-0");
    let typed = bounds(cx, "agent-panel-typed-0");
    let turn = bounds(cx, "agent-panel-turn-0");
    assert!(inside(sign, turn) && inside(typed, turn));
    assert!(
        sign.right() <= typed.left() + px(0.5),
        "{sign:?}, {typed:?}"
    );
    assert!(near(sign.top(), typed.top()));
    assert!(!shown(cx, "agent-panel-prompt-1"));
    assert!(!shown(cx, "agent-panel-typed-1"));
    // The answer starts at the edge the sign stands at.
    let answer = view_of(&panel, cx, 1, 0);
    let said = left_edge(&answer, cx, 0, 0);
    assert!(near(said.x, sign.left()), "{said:?}, {sign:?}");
    assert!(typed.left() > said.x);
}

#[gpui::test]
fn characters_that_do_not_show_are_neither_shown_nor_copied(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(
        &panel,
        cx,
        session(vec![
            user("ok\u{1b}[2J"),
            agent(vec![
                tool("Bash\u{7}", "echo \u{1b}[31mred\nrm -rf \u{202e}x"),
                text(
                    "Fine\u{1b}[0m.\u{200b} See https://example.org/\u{202e}evil too.\n\n\
                     ```sh\necho \u{1b}]0;title\u{7}\n```\n",
                ),
            ]),
        ]),
    );

    // The text the panel shows and copies holds none of them.
    let hidden = |text: &str| {
        text.chars()
            .any(|character| character.is_control() && character != '\n')
            || text.contains(['\u{200b}', '\u{202e}'])
    };
    let said = panel
        .read_with(cx, |panel, _| panel.last_answer())
        .expect("the agent said something");
    assert!(!hidden(&said), "{said:?}");
    assert!(said.contains(REPLACEMENT));
    let view = view_of(&panel, cx, 1, 1);
    view.read_with(cx, |view, _| {
        for block in view.document().blocks() {
            assert!(!hidden(&block.text), "{:?}", block.text);
        }
    });

    // The copy of the code is what was seen, not what was hidden in it.
    click(cx, "agent-panel-copy-0");
    let copied = clipboard(cx).expect("the code was copied");
    assert_eq!(copied, format!("echo {REPLACEMENT}]0;title{REPLACEMENT}"));

    // An address ends where such a character stood.
    assert_eq!(links(&panel, cx), ["https://example.org/"]);
    // The tool call is still one line.
    let line = bounds(cx, "agent-panel-tool-0");
    assert_eq!(line.size.height, px(TEXT_LINE));
    assert!(events.borrow().is_empty());
}

#[gpui::test]
fn text_is_selected_across_paragraphs_and_copied_with_the_usual_key(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(
        &panel,
        cx,
        answer("The **bold** truth.\n\nSecond paragraph.\n\n```sh\nmake\n```\n"),
    );
    let view = view_of(&panel, cx, 1, 0);
    let from = left_edge(&view, cx, 0, 4);
    let to = left_edge(&view, cx, 1, 6);

    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());

    // Selecting copies at once, without the marks of the formatting.
    assert_eq!(clipboard(cx).as_deref(), Some("bold truth.\n\nSecond"));

    // The press gave the panel the keyboard: the usual keys copy again.
    for keystroke in ["ctrl-shift-c", "ctrl-c"] {
        cx.write_to_clipboard(ClipboardItem::new_string("something else".into()));
        cx.simulate_keystrokes(keystroke);
        assert_eq!(
            clipboard(cx).as_deref(),
            Some("bold truth.\n\nSecond"),
            "{keystroke}"
        );
    }

    // News about something else leaves the selection where it is.
    show(
        &panel,
        cx,
        PanelContent {
            state: PanelState::Waiting,
            ..answer("The **bold** truth.\n\nSecond paragraph.\n\n```sh\nmake\n```\n")
        },
    );
    assert!(view_of(&panel, cx, 1, 0) == view, "the text is the same");
    assert_eq!(
        view.read_with(cx, |view, _| view.selected_text())
            .as_deref(),
        Some("bold truth.\n\nSecond")
    );
}

#[gpui::test]
fn a_turn_that_gets_longer_keeps_what_it_had(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    let mut content = session(vec![
        user("Fix it"),
        agent(vec![text("I will look at the parser first.")]),
    ]);
    show(&panel, cx, content.clone());
    let view = view_of(&panel, cx, 1, 0);
    let from = left_edge(&view, cx, 0, 2);
    let to = left_edge(&view, cx, 0, 11);
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    assert_eq!(clipboard(cx).as_deref(), Some("will look"));

    // The agent goes on in the same turn.
    content.turns[1].parts.push(tool("Read", "src/parser.rs"));
    content.turns[1].parts.push(text("Found it."));
    show(&panel, cx, content);

    assert!(
        view_of(&panel, cx, 1, 0) == view,
        "the first text is the same"
    );
    assert_eq!(
        view.read_with(cx, |view, _| view.selected_text())
            .as_deref(),
        Some("will look")
    );
    assert!(shown(cx, "agent-panel-tool-0"));
    assert!(panel.read_with(cx, |panel, _| panel.answer_view(1, 2).is_some()));
}

#[gpui::test]
fn a_press_into_another_text_takes_the_selection_back(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(
        &panel,
        cx,
        session(vec![
            says("The first answer."),
            user("And?"),
            says("The second answer."),
        ]),
    );
    let first = view_of(&panel, cx, 0, 0);
    let second = view_of(&panel, cx, 2, 0);
    let from = left_edge(&first, cx, 0, 4);
    let to = left_edge(&first, cx, 0, 9);
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    assert_eq!(
        first
            .read_with(cx, |view, _| view.selected_text())
            .as_deref(),
        Some("first")
    );

    let from = left_edge(&second, cx, 0, 4);
    let to = left_edge(&second, cx, 0, 10);
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());

    // One selection in the panel, and the key copies that one.
    assert!(first.read_with(cx, |view, _| view.selection().is_none()));
    cx.write_to_clipboard(ClipboardItem::new_string("something else".into()));
    cx.simulate_keystrokes("ctrl-shift-c");
    assert_eq!(clipboard(cx).as_deref(), Some("second"));
}

#[gpui::test]
fn one_key_copies_the_last_answer_of_the_agent_as_text(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(
        &panel,
        cx,
        session(vec![
            user("Fix it"),
            says("An older answer."),
            user("And the tests?"),
            agent(vec![
                text("First the **plan**."),
                tool("Bash", "make test"),
                text("Then run:\n\n```sh\nmake test\n```\n"),
            ]),
            user("Thanks"),
        ]),
    );
    let said = "First the plan.\n\nThen run:\n\nmake test";
    assert_eq!(
        panel
            .read_with(cx, |panel, _| panel.last_answer())
            .as_deref(),
        Some(said)
    );

    // Not without the keyboard.
    cx.write_to_clipboard(ClipboardItem::new_string("something else".into()));
    cx.simulate_keystrokes("ctrl-shift-a");
    assert_eq!(clipboard(cx).as_deref(), Some("something else"));

    cx.focus(&panel);
    cx.simulate_keystrokes("ctrl-shift-a");
    assert_eq!(clipboard(cx).as_deref(), Some(said));
    // The panel says so for a moment, in its fixed line.
    assert!(panel.read_with(cx, |panel, _| panel.says_copied()));
    assert!(shown(cx, "agent-panel-said"));
    cx.executor().advance_clock(SAID_FOR / 2);
    cx.run_until_parked();
    assert!(shown(cx, "agent-panel-said"));
    cx.executor().advance_clock(SAID_FOR);
    cx.run_until_parked();
    assert!(!panel.read_with(cx, |panel, _| panel.says_copied()));
    assert!(!shown(cx, "agent-panel-said"));

    // Where the agent has said nothing, the key copies nothing.
    show(&panel, cx, session(vec![user("Hello")]));
    cx.write_to_clipboard(ClipboardItem::new_string("something else".into()));
    cx.simulate_keystrokes("ctrl-shift-a");
    assert_eq!(clipboard(cx).as_deref(), Some("something else"));
    assert!(!panel.read_with(cx, |panel, _| panel.says_copied()));
}
