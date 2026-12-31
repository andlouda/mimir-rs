//! Every message the window shows can be closed, by its control and by the
//! key, and closing changes nothing it stands for (`docs/SPEC.md`, "Jede
//! Meldung lässt sich schließen"; the owner's rule of 30 December 2026).
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

use mimir_core::access::{Void, VoidReason};
use mimir_testkit::sources::{production_sources, AtLeast};
use mimir_ui::workspace::MessageKind;

const DATA: &str = "the data directory cannot be used";

fn shows(setup: &mut Setup, name: &str) -> bool {
    let name: &'static str = Box::leak(name.to_owned().into_boxed_str());
    setup.cx.run_until_parked();
    setup.cx.debug_bounds(name).is_some()
}

/// Every message the window shows now.
fn said(setup: &mut Setup) -> Vec<(MessageKind, String)> {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.said())
}

fn closed(setup: &mut Setup) -> Vec<String> {
    setup
        .cx
        .update(|_, cx| mimir_ui::closing::closed(cx).to_vec())
}

fn close_by_key(setup: &mut Setup) {
    setup.cx.simulate_keystrokes("ctrl-shift-j");
    setup.cx.run_until_parked();
}

/// Has the window say something of this kind, on the way it comes in the
/// program. A new kind fails the first test below until it has a way here.
fn raise(setup: &mut Setup, kind: MessageKind) {
    match kind {
        MessageKind::CoreFailed => setup.event(Event::CoreFailed {}),
        MessageKind::CoreStalled => setup.event(Event::CoreStalled {}),
        MessageKind::Note => setup.event(Event::VaultLocked {
            why: mimir_proto::VaultLockReason::Idle,
        }),
        MessageKind::BoxSenders => setup.event(Event::BoxSendersUnnamed { pane: PaneId(2) }),
        _ => setup
            .workspace
            .update(setup.cx, |workspace, cx| match kind {
                MessageKind::DataUnusable => workspace.stand_on_unusable_data(DATA.to_owned(), cx),
                MessageKind::Start => {
                    workspace.set_start_notices(vec!["at the start".to_owned()], cx)
                }
                MessageKind::Standing => {
                    workspace.set_standing_notices(vec!["for the run".to_owned()], cx)
                }
                _ => workspace.show_notice("went wrong".to_owned(), cx),
            }),
    }
    setup.cx.run_until_parked();
}

/// Fails for a kind without a bar or without a control in it, for one that
/// stays once it was closed, and for one the settings page does not list.
#[gpui::test]
fn every_kind_of_message_has_a_control_that_closes_it_and_is_listed_afterwards(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    // Tall enough for the whole settings page.
    setup.cx.simulate_resize(size(px(1200.), px(9000.)));
    let mut expected = Vec::new();
    for kind in MessageKind::ALL {
        raise(&mut setup, kind);
        if matches!(
            kind,
            MessageKind::CoreFailed | MessageKind::CoreStalled | MessageKind::Note
        ) {
            // The vault was locked with it, which empties the list.
            expected.clear();
        }
        let shown = said(&mut setup);
        let (first, words) = shown.first().cloned().expect("the window says it");
        assert_eq!(first, kind);
        assert!(shows(&mut setup, &kind.bar_selector(0)), "{kind:?}");
        press(&mut setup, &kind.close_selector(0));
        assert!(said(&mut setup).is_empty(), "{kind:?} is gone");
        assert!(!shows(&mut setup, &kind.bar_selector(0)), "{kind:?}");
        expected.push(words);
        assert_eq!(closed(&mut setup), expected, "{kind:?}");
    }
    choose_in_sidebar(&mut setup, SidebarEvent::SettingsRequested);
    for (index, words) in expected.iter().enumerate() {
        assert!(
            shows(&mut setup, &format!("settings-closed-{index}")),
            "{words} is not listed"
        );
    }
}

/// The words may name hosts and profiles. Fails if they can still be read on
/// the settings page once the vault is locked, however it was locked, or if
/// what is still shown goes with them.
#[gpui::test]
fn what_was_closed_is_forgotten_when_the_vault_is_locked(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.simulate_resize(size(px(1200.), px(9000.)));
    let say = |setup: &mut Setup, words: &str| {
        setup.workspace.update(setup.cx, |workspace, cx| {
            workspace.show_notice(words.to_owned(), cx)
        });
        setup.cx.run_until_parked();
    };
    say(&mut setup, "profile example does not connect");
    close_by_key(&mut setup);
    choose_in_sidebar(&mut setup, SidebarEvent::SettingsRequested);
    assert!(shows(&mut setup, "settings-closed-0"));
    say(&mut setup, "still there");
    setup.event(Event::VaultLocked {
        why: mimir_proto::VaultLockReason::Asked,
    });
    setup.cx.run_until_parked();
    assert_eq!(closed(&mut setup), [""; 0]);
    assert!(!shows(&mut setup, "settings-closed-0"));
    assert_eq!(notice_of(&mut setup).as_deref(), Some("still there"));
}

/// The log takes no entry, so a yes comes to nothing, and the line about that is
/// missing as well. Fails if the count of missing lines stands in the place of
/// the reason ("what Mimir did holds all the same" is wrong of a yes), or if it
/// is not said where the reason is another one or none.
#[gpui::test]
fn a_missing_line_never_hides_why_a_yes_came_to_nothing(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let mut after = |void: Option<bool>| {
        setup.workspace.update(setup.cx, |workspace, cx| {
            if let Some(is_the_log) = void {
                workspace.say_void("why".to_owned(), is_the_log, cx);
            } else {
                workspace.show_notice("else".to_owned(), cx);
            }
            workspace.say_unwritten("lines are missing".to_owned(), cx);
        });
        notice_of(&mut setup).expect("something is said")
    };
    assert_eq!(after(Some(true)), "why");
    assert_eq!(after(Some(false)), "why lines are missing");
    assert_eq!(after(None), "lines are missing");
}

/// The case the owner met: the notice about an end that was not clean.
#[gpui::test]
fn the_notice_of_an_end_that_was_not_clean_is_closed_by_pointer_and_by_key(
    cx: &mut TestAppContext,
) {
    let words = mimir_ui::run_mark::LastEnd::NotClean
        .notice()
        .expect("it is said");
    let mut setup = open_two(cx);
    // The narrowest window: the words wrap, the control stays in view.
    setup.cx.simulate_resize(size(px(640.), px(480.)));
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_standing_notices(vec![words.clone(), "another".to_owned()], cx)
    });
    setup.cx.run_until_parked();
    let control = MessageKind::Standing.close_selector(0);
    let name: &'static str = Box::leak(control.clone().into_boxed_str());
    let place = setup.cx.debug_bounds(name).expect("a control");
    assert!(place.left() >= px(0.) && place.right() <= px(640.));
    assert!(place.top() >= px(0.) && place.bottom() <= px(480.));

    // Singly: the other one stays.
    press(&mut setup, &control);
    assert_eq!(
        said(&mut setup),
        [(MessageKind::Standing, "another".to_owned())]
    );
    // Said again with the same words it stays closed; with others it shows.
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_standing_notices(vec![words.clone(), "changed".to_owned()], cx)
    });
    assert_eq!(notice_of(&mut setup).as_deref(), Some("changed"));

    setup.core.take();
    close_by_key(&mut setup);
    assert_eq!(notice_of(&mut setup), None);
    assert_eq!(closed(&mut setup), [words, "changed".to_owned()]);
    assert_eq!(setup.core.take(), [], "the key is not typed into the pane");
}

/// Escape is input for the program in the pane, whatever the window says.
#[gpui::test]
fn escape_closes_no_message_and_reaches_the_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    raise(&mut setup, MessageKind::Failure);
    setup.core.take();
    setup.cx.simulate_keystrokes("escape");
    assert_eq!(notice_of(&mut setup).as_deref(), Some("went wrong"));
    assert_eq!(setup.core.take(), [input(2, b"\x1b")]);
}

/// Fails where the isolation or the refusal of the toggle reads whether the
/// bar is still there, and where another message hides that bar (SO-16).
#[gpui::test]
fn closing_the_bar_of_the_data_directory_changes_nothing_that_holds(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    raise(&mut setup, MessageKind::DataUnusable);
    raise(&mut setup, MessageKind::Failure);
    assert!(shows(&mut setup, "unusable-data-notice") && shows(&mut setup, "notice"));
    // Closing the other one leaves it.
    press(&mut setup, &MessageKind::Failure.close_selector(0));
    assert_eq!(
        said(&mut setup),
        [(MessageKind::DataUnusable, DATA.to_owned())]
    );
    close_by_key(&mut setup);
    assert!(!shows(&mut setup, "unusable-data-notice"));

    setup.event(Event::PaneOpened {
        pane: PaneId(3),
        columns: 80,
        rows: 24,
    });
    assert_eq!(
        isolated(&mut setup),
        [3],
        "every pane still begins isolated"
    );
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(3)));
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    assert_eq!(isolated(&mut setup), [3], "and the toggle is still refused");
    let refused = mimir_ui::text("notice.data_unusable_no_lift", "en").replace("%{pane}", "3");
    assert_eq!(notice_of(&mut setup), Some(refused));
}

/// Fails where a stall that comes again stays hidden (`say_again`).
#[gpui::test]
fn a_closed_stall_is_said_again_when_the_core_hangs_again(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let words = mimir_ui::text("notice.core_stalled", "en");
    raise(&mut setup, MessageKind::CoreStalled);
    press(&mut setup, &MessageKind::CoreStalled.close_selector(0));
    assert_eq!(notice_of(&mut setup), None);
    // That it is over is said although the first word was closed.
    setup.event(Event::CoreRecovered {});
    let over = mimir_ui::text("notice.core_recovered", "en");
    assert_eq!(notice_of(&mut setup), Some(over));
    close_by_key(&mut setup);
    raise(&mut setup, MessageKind::CoreStalled);
    assert_eq!(notice_of(&mut setup), Some(words));
}

/// The box of a pane names no sender any more. Fails if two panes share one
/// bar, if closing one closes the other, if it is said again of a pane it is
/// said of, or if the word stays when its pane is gone; and if the bar names
/// anything but the pane.
#[gpui::test]
fn that_a_box_names_no_sender_is_said_for_each_pane_and_goes_with_it(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let words = |pane: u64| {
        let text = mimir_ui::text("notice.box_senders_unnamed", "en");
        text.replace("%{pane}", &pane.to_string())
    };
    // Of a pane the window does not have nothing is said.
    for pane in [1, 2, 2, 7] {
        setup.event(Event::BoxSendersUnnamed { pane: PaneId(pane) });
    }
    setup.cx.run_until_parked();
    let kind = MessageKind::BoxSenders;
    assert_eq!(said(&mut setup), [(kind, words(1)), (kind, words(2))]);
    let is_failure = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.notice_is_failure());
    assert!(!is_failure, "a program in the box brings it about");
    press(&mut setup, &kind.close_selector(0));
    assert_eq!(said(&mut setup), [(kind, words(2))]);
    setup.event(Event::PaneClosed { pane: PaneId(2) });
    setup.cx.run_until_parked();
    // That the pane with the keyboard has ended is said before it, and would
    // cover it: closed, nothing is left.
    let first: Vec<_> = said(&mut setup).into_iter().map(|(kind, _)| kind).collect();
    assert_eq!(first, [MessageKind::Note]);
    press(&mut setup, &MessageKind::Note.close_selector(0));
    assert_eq!(said(&mut setup), []);
}

/// The line over a pane that takes no input: closed, and back with the next
/// input that does not arrive.
#[gpui::test]
fn the_line_about_input_that_did_not_arrive_is_closed_until_more_is_refused(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.core.input_refused.set(true);
    setup.cx.simulate_keystrokes("a");
    assert!(shows(&mut setup, "pane-input-held-2"));
    press(&mut setup, "pane-input-held-close-2");
    assert!(!shows(&mut setup, "pane-input-held-2"));
    setup.workspace.read_with(setup.cx, |workspace, _| {
        assert!(workspace.says_input_is_held(PaneId(2)), "it still holds");
    });
    setup.cx.simulate_keystrokes("b");
    assert!(shows(&mut setup, "pane-input-held-2"));
    close_by_key(&mut setup);
    assert!(!shows(&mut setup, "pane-input-held-2"));
    assert_eq!(closed(&mut setup).len(), 2);
}

/// The line about a connection that was not made closes too, and the pane
/// stays as it is.
#[gpui::test]
fn the_line_about_a_connection_that_was_not_made_is_closed(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let unreached = || Event::PaneUnreached {
        pane: PaneId(2),
        failure: ConnectFailure::LoginRefused {
            methods: vec![AuthMethod::PublicKey],
            way: SshAuth::Key,
        },
    };
    setup.event(unreached());
    assert!(shows(&mut setup, "pane-unreached-2"));
    press(&mut setup, "pane-unreached-close-2");
    assert!(!shows(&mut setup, "pane-unreached-2"));
    assert_eq!(closed(&mut setup).len(), 1);
    // It fails again: said again.
    setup.event(unreached());
    assert!(shows(&mut setup, "pane-unreached-2"));
}

/// Asks before an isolation ends; the key says no, and only once no message
/// is left.
#[gpui::test]
fn the_key_says_no_to_a_bar_that_asks_after_the_messages(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    assert_eq!(isolated(&mut setup), [2]);
    while !said(&mut setup).is_empty() {
        close_by_key(&mut setup);
    }
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    raise(&mut setup, MessageKind::Failure);
    assert!(shows(&mut setup, "lift"));
    close_by_key(&mut setup);
    assert!(shows(&mut setup, "lift") && !shows(&mut setup, "notice"));
    close_by_key(&mut setup);
    assert!(!shows(&mut setup, "lift"));
    assert_eq!(isolated(&mut setup), [2], "it stays isolated");
}

/// The class, not the case: a bar in the colour of a failure is built by the
/// one function, or carries the shared control. Fails for a file that paints
/// one without it, and for a second place that names the selector.
#[test]
fn no_message_bar_is_built_without_the_control() {
    let sources = production_sources(
        &["mimir-ui"],
        AtLeast {
            files: 50,
            bytes: 100_000,
        },
    );
    let mut painting = Vec::new();
    for source in &sources {
        if source.is("mimir-ui/src/theme.rs") {
            continue;
        }
        if source.code.contains("FAILED_SURFACE") {
            assert!(
                source.code.contains("closing::control("),
                "{} paints a message nobody can close",
                source.name
            );
            painting.push(source.name.as_str());
        }
        if !source.is("mimir-ui/src/workspace/said.rs") {
            for selector in ["\"notice\"", "\"unusable-data-notice\""] {
                assert!(
                    !source.code.contains(selector),
                    "{} builds a message bar of its own",
                    source.name
                );
            }
        }
    }
    assert_eq!(
        painting,
        [
            "mimir-ui/src/workspace/held_input.rs",
            "mimir-ui/src/workspace/said.rs",
            "mimir-ui/src/workspace/unreached.rs",
        ],
        "a new place that says a failure: give it the control and a test, then list it"
    );
}

#[test]
fn the_control_and_its_key_have_words_in_both_languages() {
    for locale in ["en", "de"] {
        let file = format!("{}/locales/{locale}.yml", env!("CARGO_MANIFEST_DIR"));
        let texts = std::fs::read_to_string(&file).expect("the locale file");
        for key in [
            "notice.close",
            "keys.close_message",
            "settings.closed_messages",
            "settings.closed_messages_note",
        ] {
            assert!(
                texts
                    .lines()
                    .any(|line| line.starts_with(&format!("{key}: "))),
                "{file} has no {key}"
            );
        }
    }
    assert_ne!(
        mimir_ui::text("notice.close", "de"),
        mimir_ui::text("notice.close", "en")
    );
}

/// Finding L6 of the review of `w-open`: text and Enter for an agent do not
/// go through the window, and nothing in it said that a client had written.
/// Fails if the window drops what it is told of it.
#[gpui::test]
fn text_of_a_client_for_an_agent_is_said_like_every_other(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    for (wrote, key) in [(true, "notice.ai_wrote"), (false, "notice.ai_entered")] {
        setup
            .workspace
            .update_in(setup.cx, |workspace, window, cx| {
                workspace.handle_ask(Ask::Talked { pane: 2, wrote }, window, cx);
            });
        let said = notice_of(&mut setup).expect("something is said");
        assert_eq!(said, mimir_ui::text(key, "en").replace("%{pane}", "2"));
    }
}

/// An answer to the question of a client that said more than "once" and came
/// to nothing beyond that is said, with the reason of the gate and what to do.
/// Fails if the window drops what the gate tells it.
#[gpui::test]
fn an_answer_that_counts_only_once_is_said_with_its_reason(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let why = Void::from(VoidReason::VaultLocked);
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::NoMoreThanOnce(why.clone()), window, cx);
        });
    let said = notice_of(&mut setup).expect("something is said");
    assert_eq!(said, mimir_ui::void_texts::once_only(&why));
    assert!(
        said.contains(&mimir_ui::void_texts::why_text(&why)),
        "{said}"
    );
    assert!(!said.contains("notice."), "a text that is there: {said}");
}
