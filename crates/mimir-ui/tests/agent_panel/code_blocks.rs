//! Code blocks, their copy action, and tool calls.

use super::*;

/// The answers of the tests that copy code: what the agent wrote, and what
/// its code block holds.
fn code_cases() -> Vec<(&'static str, String, String)> {
    let long_line = format!("echo {}", "x".repeat(5000));
    vec![
        (
            "plain",
            "```rust\nfn main() {}\n```\n".to_owned(),
            "fn main() {}".to_owned(),
        ),
        (
            "a line break at its end",
            "```sh\ncargo test\n\n```\n".to_owned(),
            "cargo test\n".to_owned(),
        ),
        (
            "blank lines inside and blanks at the end of a line",
            "```\none  \n\n\nfour\n```\n".to_owned(),
            "one  \n\n\nfour".to_owned(),
        ),
        (
            "tabs",
            "```make\nall:\n\tcc -o a a.c\n\t\techo done\n```\n".to_owned(),
            "all:\n\tcc -o a a.c\n\t\techo done".to_owned(),
        ),
        (
            "a very long line",
            format!("```sh\n{long_line}\n```\n"),
            long_line,
        ),
        (
            "backticks inside",
            "````md\n```rust\nlet x = `y`;\n```\n````\n".to_owned(),
            "```rust\nlet x = `y`;\n```".to_owned(),
        ),
    ]
}

#[gpui::test]
fn the_copy_action_puts_exactly_the_code_on_the_clipboard(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);

    for (case, markdown, code) in code_cases() {
        cx.write_to_clipboard(ClipboardItem::new_string("something else".into()));
        show(
            &panel,
            cx,
            session(vec![
                user(case),
                says(&format!("Run this:\n\n{markdown}\nThat is all.")),
            ]),
        );
        assert!(shown(cx, "agent-panel-code-0"), "{case}");
        assert!(!shown(cx, "agent-panel-copy-1"), "{case}");

        click(cx, "agent-panel-copy-0");

        // Byte for byte: no frame, no line number, no line break added.
        assert_eq!(
            clipboard(cx).map(String::into_bytes),
            Some(code.into_bytes()),
            "{case}"
        );
    }
}

#[gpui::test]
fn each_code_block_has_its_own_copy_action(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(
        &panel,
        cx,
        session(vec![
            says("First:\n\n```sh\nmake\n```\n"),
            user("And then?"),
            says("Then:\n\n```sh\nmake test\n```\n\nor\n\n```sh\nmake check\n```\n"),
        ]),
    );

    // They count through the session in the order they are read.
    for (number, code) in ["make", "make test", "make check"].into_iter().enumerate() {
        click(cx, &format!("agent-panel-copy-{number}"));
        assert_eq!(clipboard(cx).as_deref(), Some(code));
        let code = bounds(cx, &format!("agent-panel-code-{number}"));
        let action = bounds(cx, &format!("agent-panel-copy-{number}"));
        assert!(
            action.bottom() <= code.top() + px(0.5),
            "the action is above"
        );
    }
    assert!(!shown(cx, "agent-panel-copy-3"));
}

#[gpui::test]
fn the_copy_action_says_copied_for_a_moment_and_starts_no_selection(cx: &mut TestAppContext) {
    let (panel, cx, events) = open(cx);
    show(
        &panel,
        cx,
        answer("First:\n\n```sh\nmake\n```\n\nThen:\n\n```sh\nmake test\n```\n"),
    );
    let copied =
        |cx: &mut VisualTestContext| panel.read_with(cx, |panel, cx| panel.copied_code(cx));
    assert_eq!(copied(cx), None);

    click(cx, "agent-panel-copy-1");
    assert_eq!(copied(cx), Some(1));
    // Nothing was selected, and nothing went to the primary selection.
    let view = view_of(&panel, cx, 1, 0);
    assert!(view.read_with(cx, |view, _| view.selection().is_none()));
    let primary = cx.update(|_, cx| cx.read_from_primary());
    assert_eq!(primary.and_then(|item| item.text()), None);

    cx.executor().advance_clock(COPIED_FOR / 2);
    cx.run_until_parked();
    assert_eq!(copied(cx), Some(1));
    cx.executor().advance_clock(COPIED_FOR);
    cx.run_until_parked();
    assert_eq!(copied(cx), None);
    assert!(events.borrow().is_empty());
}

#[gpui::test]
fn a_long_line_of_code_does_not_widen_the_panel(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    let long_line = format!("echo {}", "x".repeat(5000));
    show(
        &panel,
        cx,
        answer(&format!("Run:\n\n```sh\n{long_line}\n```\n")),
    );

    let whole = bounds(cx, "agent-panel");
    assert!(near(whole.size.width, px(PANEL)), "{whole:?}");
    for part in [
        "agent-panel-turn-1",
        "agent-panel-code-0",
        "agent-panel-copy-0",
        "agent-panel-band",
    ] {
        let place = bounds(cx, part);
        assert!(
            place.left() >= whole.left() - px(0.5) && place.right() <= whole.right() + px(0.5),
            "{part}: {place:?} in {whole:?}"
        );
    }
    // The code is one line high, not wrapped into many.
    let code = bounds(cx, "agent-panel-code-0");
    assert!(code.size.height < px(3. * TEXT_LINE), "{code:?}");
    assert_nothing_beside_the_panel(cx);
}

#[gpui::test]
fn a_tool_call_is_one_line_whatever_it_was_called_on(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    let endless = "cargo test --workspace ".repeat(200);
    show(
        &panel,
        cx,
        session(vec![agent(vec![
            tool("Read", "src/parser.rs"),
            tool("Bash", &endless),
            tool("Bash", "printf 'a\nb\nc'\n\n\necho done"),
            tool(&"VeryLongToolName".repeat(40), "x"),
            text("Done."),
        ])]),
    );

    let turn = bounds(cx, "agent-panel-turn-0");
    let mut lines = Vec::new();
    for number in 0..4 {
        let line = bounds(cx, &format!("agent-panel-tool-{number}"));
        assert_eq!(line.size.height, px(TEXT_LINE), "tool call {number}");
        assert!(inside(line, turn), "tool call {number}: {line:?}");
        lines.push(line);
    }
    assert!(!shown(cx, "agent-panel-tool-4"));
    // One under the other, in the order the agent called them.
    for pair in lines.windows(2) {
        assert!(pair[1].top() >= pair[0].bottom() - px(0.5), "{pair:?}");
    }
    assert_nothing_beside_the_panel(cx);
}
