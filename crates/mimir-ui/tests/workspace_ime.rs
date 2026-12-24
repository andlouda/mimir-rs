//! Text an input method commits, in the workspace: it goes to the core as
//! the input of the pane that has the keyboard, by the way of a key press
//! and with what follows from one (docs/SPEC.md, "Eingabemethoden (IME,
//! Compose, tote Tasten)"; finding P5 of the audit of portability).
//!
//! The core here is the stand-in of the other `workspace_*.rs` programs.
//! How the text gets to the input handler without an input method is said
//! in `terminal_ime.rs`.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

/// As `commit` in `terminal_ime.rs`: the text of a key-down that nothing
/// handled, which the window hands to the input handler of the focused
/// element.
fn commit(setup: &mut Setup, text: &str) {
    let window = setup.cx.update(|window, _| window.window_handle());
    setup.cx.cx.dispatch_keystroke(
        window,
        gpui::Keystroke {
            modifiers: gpui::Modifiers {
                control: true,
                ..gpui::Modifiers::default()
            },
            key: "§".to_owned(),
            key_char: Some(text.to_owned()),
        },
    );
    setup.cx.run_until_parked();
}

/// Committed text is input of the active pane, as one request, and of no
/// other pane.
///
/// Fails without the `window.handle_input(..)` in `TerminalElement::paint`
/// (crates/mimir-ui/src/terminal.rs): the core hears nothing.
#[gpui::test]
fn committed_text_goes_to_the_core_as_input_of_the_active_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.core.take();

    commit(&mut setup, "日本語");

    let input: Vec<Request> = setup
        .core
        .take()
        .into_iter()
        .filter(|request| matches!(request, Request::Input { .. } | Request::Paste { .. }))
        .collect();
    assert_eq!(
        input,
        [Request::Input {
            pane: PaneId(2),
            bytes: "日本語".as_bytes().to_vec()
        }]
    );
}

/// What holds for a key holds for committed text, because it is the same
/// request: input the core refuses is said in the pane, as for a key
/// (finding S2).
///
/// Fails if committed text went to the core by a way of its own beside
/// `TerminalViewEvent::Input` (then the pane says nothing of the refusal).
#[gpui::test]
fn committed_text_the_core_refuses_is_said_like_a_refused_key(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let says = |setup: &mut Setup| {
        setup.cx.run_until_parked();
        setup.cx.debug_bounds("pane-input-held-2").is_some()
    };
    commit(&mut setup, "あ");
    assert!(!says(&mut setup));

    setup.core.input_refused.set(true);
    commit(&mut setup, "い");
    assert!(says(&mut setup), "in the pane that was typed into");

    setup.core.input_refused.set(false);
    commit(&mut setup, "う");
    assert!(!says(&mut setup));
}
