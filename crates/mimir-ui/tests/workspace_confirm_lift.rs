//! The workspace: lifting the isolation of a pane never happens at one key
//! press or click, nor does anything else that gives an AI more
//! (`docs/SPEC.md`,"Aufheben braucht eine Bestätigung"; finding T2 of the
//! threat model, 24 December 2026). The window asks first, says what AI
//! clients will reach, takes a yes only after the rest of every question,
//! and tells its owner how the yes came, for the audit log. The bar has an
//! answer of its own: a click, never the keys of the questions of AI
//! clients (finding GF-M1 of the review of the branch).
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

use mimir_core::access::{AnswerWay, DeveloperMode, PaneSite, Widening};

fn lift_asked(setup: &mut Setup) -> Option<Widening> {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.lift_asked())
}

/// Lets the bar stand in the active window for as long as it takes no yes.
fn let_the_bar_rest(setup: &mut Setup) {
    setup.cx.update(|window, _| window.activate_window());
    setup.cx.run_until_parked();
    setup
        .cx
        .executor()
        .advance_clock(mimir_ui::workspace::ANSWER_REST);
    setup.cx.run_until_parked();
}

/// The finding of T2. Fails if `Workspace::isolate_by_user` lifts without
/// asking `lift_is_confirmed` (one Ctrl+Shift+I then ends the isolation).
#[gpui::test]
fn one_key_press_does_not_end_an_isolation(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let events = told(&mut setup);
    // Isolating is one key press, as ever.
    setup.cx.simulate_keystrokes("ctrl-shift-i");
    assert_eq!(isolated(&mut setup), [2]);
    assert_eq!(lift_asked(&mut setup), None);

    setup.cx.simulate_keystrokes("ctrl-shift-i");
    setup.cx.run_until_parked();

    // Still isolated: the window asks, and says for which pane.
    assert_eq!(isolated(&mut setup), [2]);
    assert_eq!(
        lift_asked(&mut setup),
        Some(Widening::IsolationLifted { pane: 2 })
    );
    assert!(setup.cx.debug_bounds("lift").is_some());
    // Pressed again, and again: nothing is confirmed by asking.
    setup.cx.simulate_keystrokes("ctrl-shift-i ctrl-shift-i");
    setup.cx.run_until_parked();
    assert_eq!(isolated(&mut setup), [2]);
    // A click on the yes that comes at once, on the heels of the key that
    // asked, does not count: the bar has not stood.
    press(&mut setup, "lift-confirm");
    press(&mut setup, "lift-confirm");
    assert_eq!(isolated(&mut setup), [2]);
    assert!(lift_asked(&mut setup).is_some());

    // After its rest the click ends the isolation, and the owner hears
    // how the yes came before it hears of the change.
    let_the_bar_rest(&mut setup);
    press(&mut setup, "lift-confirm");
    assert_eq!(isolated(&mut setup), Vec::<u64>::new());
    assert_eq!(lift_asked(&mut setup), None);
    assert!(setup.cx.debug_bounds("lift").is_none());
    assert_eq!(
        decided(&events),
        [
            WorkspaceEvent::Isolated {
                pane: PaneId(2),
                isolated: true
            },
            confirmed_by_click(Widening::IsolationLifted { pane: 2 }),
            WorkspaceEvent::Isolated {
                pane: PaneId(2),
                isolated: false
            },
        ]
    );
    // Nothing of this is input for a program.
    assert!(!typed_into_a_pane(&setup.core.take()));
}

/// Finding GF-M1: the bar takes no key at all, rested or not. Fails if
/// `allow_ai` or `refuse_ai` hands a key press to `answer_lift` again.
#[gpui::test]
fn the_keys_of_the_questions_of_clients_do_not_answer_the_bar(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    let_the_bar_rest(&mut setup);

    setup.cx.simulate_keystrokes("ctrl-shift-y");
    setup.cx.run_until_parked();
    assert_eq!(isolated(&mut setup), [2]);
    assert!(lift_asked(&mut setup).is_some());

    // Nor does the key for no take it away: it is not this bar's.
    setup.cx.simulate_keystrokes("ctrl-shift-n");
    setup.cx.run_until_parked();
    assert!(lift_asked(&mut setup).is_some());
}

/// Finding GF-M1, forward: a client keeps a question standing, rested and
/// read; the user asks to lift an isolation and presses the key for yes.
/// Neither is answered by that key, the yes of the bar is not even
/// offered while the question stands, and once the question is answered
/// (by a click) the bar rests anew. Fails if the keys reach the question
/// while the bar stands, or the bar offers its yes beside a question.
#[gpui::test]
fn a_yes_for_the_bar_does_not_answer_a_clients_question_that_stands(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    let mut verdict = ask_the_user(&mut setup, 1, Tool::SendEnter { pane: 1 });
    let_the_question_be_read(&mut setup);

    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    let_the_bar_rest(&mut setup);
    setup.cx.simulate_keystrokes("ctrl-shift-y");
    setup.cx.run_until_parked();

    // The client's call was not allowed, and the isolation stands.
    assert_eq!(answered(&mut verdict), None);
    assert_eq!(isolated(&mut setup), [2]);
    assert!(lift_asked(&mut setup).is_some());
    // The bar is there and says to answer the question first; its yes is
    // not.
    assert!(setup.cx.debug_bounds("lift").is_some());
    assert!(setup.cx.debug_bounds("lift-confirm").is_none());
    let offered = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.lift_is_offered());
    assert!(!offered);

    // The user refuses the question with a click: now the yes of the bar
    // is offered, and it has to rest anew.
    press(&mut setup, "ai-question-refuse");
    assert_eq!(answered(&mut verdict), Some(false));
    press(&mut setup, "lift-confirm");
    press(&mut setup, "lift-confirm");
    assert_eq!(isolated(&mut setup), [2]);
    let_the_bar_rest(&mut setup);
    press(&mut setup, "lift-confirm");
    assert_eq!(isolated(&mut setup), Vec::<u64>::new());
}

/// Finding GF-M1, reverse: the bar stands, a client's question stands, the
/// user presses the key for yes, and the client takes its question back a
/// moment before. The key lifts nothing. Fails if the keys of the
/// questions answer the bar once no question stands.
#[gpui::test]
fn a_yes_for_a_clients_question_that_was_taken_back_does_not_answer_the_bar(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    let _verdict = ask_the_user(&mut setup, 7, Tool::SendEnter { pane: 1 });
    let_the_question_be_read(&mut setup);
    let_the_bar_rest(&mut setup);

    // The client goes; its question leaves the window.
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::Withdraw { id: 7 }, window, cx)
        });
    setup.cx.run_until_parked();
    setup.cx.simulate_keystrokes("ctrl-shift-y");
    setup.cx.run_until_parked();

    assert_eq!(isolated(&mut setup), [2]);
    assert!(lift_asked(&mut setup).is_some());
    // And a click right then does not count either: the questions
    // changed, so the bar rests anew.
    press(&mut setup, "lift-confirm");
    press(&mut setup, "lift-confirm");
    assert_eq!(isolated(&mut setup), [2]);
}

/// While the bar stands, a client's question takes no key; it is answered
/// by a click. Fails if `allow_ai` answers a question while a bar stands.
#[gpui::test]
fn a_clients_question_takes_no_key_while_the_bar_stands(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    let mut verdict = ask_the_user(&mut setup, 1, Tool::SendEnter { pane: 1 });
    let_the_question_be_read(&mut setup);

    setup.cx.simulate_keystrokes("ctrl-shift-y");
    setup.cx.run_until_parked();
    assert_eq!(answered(&mut verdict), None);

    // The user leaves the bar as it is: the keys are the question's again.
    press(&mut setup, "lift-keep");
    assert_eq!(lift_asked(&mut setup), None);
    let_the_question_be_read(&mut setup);
    setup.cx.simulate_keystrokes("ctrl-shift-y");
    setup.cx.run_until_parked();
    assert_eq!(answered(&mut verdict), Some(true));
    assert_eq!(isolated(&mut setup), [2]);
}

/// The safe answer needs nothing and waits for nothing.
#[gpui::test]
fn no_takes_the_bar_away_at_once(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    let events = told(&mut setup);

    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    press(&mut setup, "lift-keep");

    assert_eq!(lift_asked(&mut setup), None);
    assert_eq!(isolated(&mut setup), [2]);
    assert_eq!(decided(&events), []);
}

/// Before, this guarded that simple commands run unasked only after the bar.
/// Nothing in the window lets them any more (31 December 2026): it guards
/// that the one event left for it only takes. Fails if the event of the page
/// "AI" gives where the gate says that they ask.
#[gpui::test]
fn nothing_in_the_window_lets_simple_commands_run_unasked(cx: &mut TestAppContext) {
    use mimir_ui::ai_page::AiPageEvent;
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    let page = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.ai_page().cloned())
        .expect("the page is shown");
    let events = told(&mut setup);
    page.update(setup.cx, |_, cx| cx.emit(AiPageEvent::PaneSimpleToggled(2)));
    setup.cx.run_until_parked();
    assert_eq!(*events.borrow(), []);
    assert_eq!(lift_asked(&mut setup), None);

    // The gate says it is on, from an earlier run: asking again is one
    // click, and the window asks nobody.
    gate_says(&mut setup, &[2], DeveloperMode::default());
    page.update(setup.cx, |_, cx| cx.emit(AiPageEvent::PaneSimpleToggled(2)));
    setup.cx.run_until_parked();
    assert_eq!(lift_asked(&mut setup), None);
    assert_eq!(
        *events.borrow(),
        [simple_commands_asked(2, false, PaneSite::Local)]
    );
}

/// The bar goes by itself, as a no, and with its pane: no yes waits for a
/// click an hour later. Fails if `ask_to_lift` starts no clock.
#[gpui::test]
fn the_bar_goes_with_its_time_and_with_its_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.dispatch_action(ToggleIsolation);
    assert!(lift_asked(&mut setup).is_some());

    setup
        .cx
        .executor()
        .advance_clock(std::time::Duration::from_secs(61));
    setup.cx.run_until_parked();

    assert_eq!(lift_asked(&mut setup), None);
    assert!(setup.cx.debug_bounds("lift-confirm").is_none());
    assert_eq!(isolated(&mut setup), [2]);

    // Asked again, and the pane closes: the bar goes with it.
    setup.cx.dispatch_action(ToggleIsolation);
    assert!(lift_asked(&mut setup).is_some());
    setup.event(Event::PaneClosed { pane: PaneId(2) });
    assert_eq!(lift_asked(&mut setup), None);
}

/// Finding GF-M4: the window tells the owner of the gate that it asks,
/// with a ticket, and presents that same ticket with the yes; a bar that
/// goes without a yes takes its ticket back. Fails if `ask_to_lift` or
/// `drop_lift` stops telling the owner.
#[gpui::test]
fn the_owner_of_the_gate_hears_of_every_asking_and_of_its_end(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    let events = told(&mut setup);
    let lifted = Widening::IsolationLifted { pane: 2 };

    // Asked, and left as it is.
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    press(&mut setup, "lift-keep");
    // Asked again, and confirmed.
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    let_the_bar_rest(&mut setup);
    press(&mut setup, "lift-confirm");

    assert_eq!(
        *events.borrow(),
        [
            WorkspaceEvent::WideningAsked {
                ticket: 1,
                what: lifted.clone()
            },
            WorkspaceEvent::WideningDropped { ticket: 1 },
            WorkspaceEvent::WideningAsked {
                ticket: 2,
                what: lifted.clone()
            },
            WorkspaceEvent::Confirmed {
                ticket: 2,
                what: lifted,
                way: AnswerWay::Click
            },
            // The owner decides, and only then is the pane let go.
            WorkspaceEvent::LiftWanted {
                pane: PaneId(2),
                number: 2
            },
            WorkspaceEvent::Isolated {
                pane: PaneId(2),
                isolated: false
            },
        ]
    );
}

/// The other switches that give an AI more stand behind the same bar: a
/// level switched on, on the page "AI". Switching one off is passed on at
/// once. Fails if `page_asks` passes a widening on without the bar.
#[gpui::test]
fn a_level_is_switched_on_only_after_the_bar_and_off_at_once(cx: &mut TestAppContext) {
    use mimir_proto::control::Level;
    use mimir_ui::ai_page::AiPageEvent;
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    let events = told(&mut setup);
    let page = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.ai_page().cloned())
        .expect("the page is shown");

    page.update(setup.cx, |_, cx| {
        cx.emit(AiPageEvent::LevelToggled(Level::Run, true))
    });
    setup.cx.run_until_parked();
    assert_eq!(decided(&events), []);
    assert_eq!(lift_asked(&mut setup), Some(Widening::LevelOn(Level::Run)));
    confirm_lift(&mut setup);
    assert_eq!(
        decided(&events),
        [
            confirmed_by_click(Widening::LevelOn(Level::Run)),
            WorkspaceEvent::Ai(AiPageEvent::LevelToggled(Level::Run, true)),
        ]
    );

    page.update(setup.cx, |_, cx| {
        cx.emit(AiPageEvent::LevelToggled(Level::Run, false))
    });
    setup.cx.run_until_parked();
    assert_eq!(lift_asked(&mut setup), None);
    assert_eq!(
        decided(&events).last(),
        Some(&WorkspaceEvent::Ai(AiPageEvent::LevelToggled(
            Level::Run,
            false
        )))
    );
}

/// The report of the owner of 30 December 2026: the vault was locked, the bar
/// asked for level 3 every time, and every yes came to nothing. Fails if the
/// window asks for what the gate cannot give, says nothing instead, holds back a
/// level that can go on, or keeps saying it once the vault is open.
#[gpui::test]
fn a_level_that_waits_for_the_vault_is_not_asked_about(cx: &mut TestAppContext) {
    use mimir_core::access::{LevelsWait, VoidReason};
    use mimir_proto::control::Level;
    use mimir_proto::control::Levels;
    use mimir_ui::ai_page::AiPageEvent;
    let mut setup = open_two(cx);
    let state = |levels_wait: Option<LevelsWait>| mimir_ui::ai_page::AiState {
        levels_wait,
        ..Default::default()
    };
    let wait = LevelsWait {
        levels: Levels {
            read: false,
            navigate: false,
            write: true,
            run: false,
        },
        why: VoidReason::VaultLocked,
    };
    let set = |setup: &mut Setup, state| {
        setup.workspace.update(setup.cx, |workspace, cx| {
            workspace.set_ai_state(state, 1, cx)
        });
        setup.cx.run_until_parked();
    };
    set(&mut setup, state(Some(wait)));
    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    setup.cx.simulate_resize(size(px(1200.), px(9000.)));
    setup.cx.run_until_parked();
    unfold_ai(&mut setup);
    assert!(setup.cx.debug_bounds("ai-levels-wait").is_some());
    assert!(setup.cx.debug_bounds("ai-levels-vault").is_some());
    let events = told(&mut setup);
    let page = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.ai_page().cloned())
        .expect("the page is shown");
    let toggle = |setup: &mut Setup, level| {
        page.update(setup.cx, |_, cx| {
            cx.emit(AiPageEvent::LevelToggled(level, true))
        });
        setup.cx.run_until_parked();
    };
    toggle(&mut setup, Level::Write);
    assert_eq!(lift_asked(&mut setup), None);
    assert_eq!(decided(&events), []);
    let said = notice_of(&mut setup).expect("the window says why");
    assert!(
        said.contains(&mimir_ui::text("void.vault_locked", "en")),
        "{said}"
    );
    // Another level is asked about, and what was said before goes.
    toggle(&mut setup, Level::Run);
    assert_eq!(lift_asked(&mut setup), Some(Widening::LevelOn(Level::Run)));
    assert_eq!(notice_of(&mut setup), None);

    toggle(&mut setup, Level::Write);
    assert!(notice_of(&mut setup).is_some());
    set(&mut setup, state(None));
    assert_eq!(notice_of(&mut setup), None, "the vault is open");
    assert!(setup.cx.debug_bounds("ai-levels-wait").is_none());
    toggle(&mut setup, Level::Write);
    assert_eq!(
        lift_asked(&mut setup),
        Some(Widening::LevelOn(Level::Write))
    );
}

/// Making a client gives an AI more: the bar asks first, for exactly this
/// name and level. Removing one is passed on at once. What goes into the
/// clipboard is the command that names the key file, never the key.
/// Fails if `widening_of_page` does not know the clients.
#[gpui::test]
fn a_client_is_made_only_after_the_bar_and_removed_at_once(cx: &mut TestAppContext) {
    use mimir_core::access::MadeClient;
    use mimir_core::client_keys::ClientKey;
    use mimir_proto::control::Level;
    use mimir_ui::ai_page::AiPageEvent;
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    let events = told(&mut setup);
    let page = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.ai_page().cloned())
        .expect("the page is shown");

    let add = AiPageEvent::ClientAdded("laptop".to_owned(), Level::Read);
    page.update(setup.cx, |_, cx| cx.emit(add.clone()));
    setup.cx.run_until_parked();
    let what = Widening::ClientMade {
        name: "laptop".to_owned(),
        highest: Level::Read,
    };
    assert_eq!(decided(&events), []);
    assert_eq!(lift_asked(&mut setup), Some(what.clone()));
    confirm_lift(&mut setup);
    assert_eq!(
        decided(&events),
        [confirmed_by_click(what), WorkspaceEvent::Ai(add)]
    );

    let key = ClientKey::make().unwrap();
    let made = MadeClient {
        id: "aa11aa11aa11aa11aa11aa11aa11aa11".to_owned(),
        name: "laptop".to_owned(),
        key,
        file: Some("/k/a.key".into()),
    };
    let mut state = access_on();
    let command = "claude mcp add mimir -- /m mcp --key-file /k/a.key".to_owned();
    state
        .client_commands
        .insert(made.id.clone(), command.clone());
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_ai_state(state, 1_766_160_000_000, cx)
    });
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.show_made_client(Ok(made), cx)
    });
    let copy = AiPageEvent::ClientCommandCopied("aa11aa11aa11aa11aa11aa11aa11aa11".to_owned());
    page.update(setup.cx, |_, cx| cx.emit(copy));
    setup.cx.run_until_parked();
    let copied = setup.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied, Some(command));
    assert!(page.read_with(setup.cx, |page, _| page.made().is_some()));

    let remove = AiPageEvent::ClientRemoved("aa11aa11aa11aa11aa11aa11aa11aa11".to_owned());
    page.update(setup.cx, |_, cx| cx.emit(remove.clone()));
    setup.cx.run_until_parked();
    assert_eq!(lift_asked(&mut setup), None);
    assert_eq!(decided(&events).last(), Some(&WorkspaceEvent::Ai(remove)));
}

// All levels with one yes (`docs/SPEC.md`, "Alle Stufen mit einem Ja").

fn lift_asked_all(setup: &mut Setup) -> Vec<Widening> {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.lift_asked_all())
}

/// The page "AI" of the workspace, with what it asks of its owner.
fn ai_page_of(setup: &mut Setup) -> gpui::Entity<mimir_ui::ai_page::AiPage> {
    choose_in_sidebar(setup, SidebarEvent::AiRequested);
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.ai_page().cloned())
        .expect("the page is shown")
}

/// One bar, one ticket for the list, one yes; the change that follows names
/// exactly what the bar named. Fails if the window asks about a level that is
/// on already, asks level by level, or passes on more than it asked about.
#[gpui::test]
fn all_levels_go_on_after_one_yes_to_one_bar_that_names_each(cx: &mut TestAppContext) {
    use mimir_proto::control::Level;
    use mimir_ui::ai_page::AiPageEvent;
    let mut setup = open_two(cx);
    let page = ai_page_of(&mut setup);
    let events = told(&mut setup);
    // Reading and navigating are on already: the page may be a frame old,
    // and the window asks only for what is off as it knows the state.
    let wanted = vec![Level::Navigate, Level::Write, Level::Run];
    page.update(setup.cx, |_, cx| cx.emit(AiPageEvent::LevelsOn(wanted)));
    setup.cx.run_until_parked();

    let list = vec![
        Widening::LevelOn(Level::Write),
        Widening::LevelOn(Level::Run),
    ];
    assert_eq!(lift_asked_all(&mut setup), list);
    assert_eq!(decided(&events), [], "nothing happens before the yes");
    let asked: Vec<_> = (events.borrow().iter())
        .filter_map(|event| match event {
            WorkspaceEvent::WideningsAsked { what, .. } => Some(what.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        asked,
        std::slice::from_ref(&list),
        "one ticket, for the list"
    );
    // The bar names each level, with what a client does with it.
    let says = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.lift_says())
        .expect("the bar stands");
    for level in ["lift.level_write_short", "lift.level_run_short"] {
        assert!(says.contains(&mimir_ui::text(level, "en")), "{says}");
    }
    for level in ["lift.level_read_short", "lift.level_navigate_short"] {
        assert!(!says.contains(&mimir_ui::text(level, "en")), "{says}");
    }

    confirm_lift(&mut setup);
    assert_eq!(
        decided(&events),
        [
            confirmed_by_click(Widening::LevelOn(Level::Write)),
            WorkspaceEvent::Ai(AiPageEvent::LevelsOn(vec![Level::Write, Level::Run])),
        ]
    );
}

/// "Leave it as it is" ends the question, and nothing is passed on. Fails if
/// a no to the list still switches something.
#[gpui::test]
fn a_no_to_all_levels_switches_none(cx: &mut TestAppContext) {
    use mimir_proto::control::Level;
    use mimir_ui::ai_page::AiPageEvent;
    let mut setup = open_two(cx);
    let page = ai_page_of(&mut setup);
    let events = told(&mut setup);
    let wanted = vec![Level::Write, Level::Run];
    page.update(setup.cx, |_, cx| cx.emit(AiPageEvent::LevelsOn(wanted)));
    setup.cx.run_until_parked();
    assert_eq!(lift_asked_all(&mut setup).len(), 2);
    setup.cx.update(|window, _| window.activate_window());
    setup.cx.run_until_parked();
    press(&mut setup, "lift-keep");
    assert!(lift_asked_all(&mut setup).is_empty());
    assert_eq!(decided(&events), []);
    let dropped = (events.borrow().iter())
        .filter(|event| matches!(event, WorkspaceEvent::WideningDropped { .. }))
        .count();
    assert_eq!(dropped, 1, "the gate hears that the ticket is gone");
}

/// Switching all off is a no: passed on at once, without a bar.
#[gpui::test]
fn all_levels_go_off_at_one_click_without_a_bar(cx: &mut TestAppContext) {
    use mimir_ui::ai_page::AiPageEvent;
    let mut setup = open_two(cx);
    let page = ai_page_of(&mut setup);
    let events = told(&mut setup);
    page.update(setup.cx, |_, cx| cx.emit(AiPageEvent::LevelsOff));
    setup.cx.run_until_parked();
    assert!(lift_asked_all(&mut setup).is_empty());
    assert_eq!(
        decided(&events),
        [WorkspaceEvent::Ai(AiPageEvent::LevelsOff)]
    );
}

/// With one level left the bar is that of its switch: the same words and a
/// ticket for one thing. Fails if it speaks of "these levels".
#[gpui::test]
fn the_last_level_that_is_off_is_asked_about_as_by_its_switch(cx: &mut TestAppContext) {
    use mimir_proto::control::Level;
    use mimir_ui::ai_page::AiPageEvent;
    let mut setup = open_two(cx);
    let page = ai_page_of(&mut setup);
    let events = told(&mut setup);
    // Level 2 is on as the window knows the state.
    let wanted = vec![Level::Navigate, Level::Run];
    page.update(setup.cx, |_, cx| cx.emit(AiPageEvent::LevelsOn(wanted)));
    setup.cx.run_until_parked();
    let what = Widening::LevelOn(Level::Run);
    assert_eq!(lift_asked_all(&mut setup), std::slice::from_ref(&what));
    let is_one = |event: &WorkspaceEvent| matches!(event, WorkspaceEvent::WideningAsked { .. });
    assert!(events.borrow().iter().any(is_one));
    confirm_lift(&mut setup);
    assert_eq!(
        decided(&events),
        [
            confirmed_by_click(what),
            WorkspaceEvent::Ai(AiPageEvent::LevelToggled(Level::Run, true)),
        ]
    );
}

/// Finding L4 of the review of w-all: a page older than the window's state
/// asked for levels that are on, and nothing at all happened. Fails if the
/// window keeps still, asks, or passes anything on.
#[gpui::test]
fn a_page_that_asks_for_levels_that_are_on_is_told_so(cx: &mut TestAppContext) {
    use mimir_proto::control::{Level, Levels};
    use mimir_ui::ai_page::{AiPageEvent, AiState};
    let mut setup = open_two(cx);
    let page = ai_page_of(&mut setup);
    let known = page.read_with(setup.cx, |page, _| page.state().clone());
    let older = AiState {
        levels: Levels {
            navigate: false,
            ..known.levels
        },
        ..known.clone()
    };
    page.update(setup.cx, |page, cx| page.set_state(older, cx));
    let events = told(&mut setup);
    let wanted = vec![Level::Navigate];
    page.update(setup.cx, |_, cx| cx.emit(AiPageEvent::LevelsOn(wanted)));
    setup.cx.run_until_parked();

    assert!(lift_asked_all(&mut setup).is_empty());
    assert_eq!(*events.borrow(), []);
    assert_eq!(
        notice_of(&mut setup),
        Some(mimir_ui::text("notice.levels_on_already", "en"))
    );
    let shows = page.read_with(setup.cx, |page, _| page.state().clone());
    assert_eq!(shows, known, "the page has the state of the window");
}

/// Puts the bar for all four levels before the user, in a window of this size
/// and with the largest text.
fn ask_for_all_four(setup: &mut Setup, width: f32, height: f32) {
    use mimir_proto::control::{Level, Levels};
    use mimir_ui::ai_page::{AiPageEvent, AiState};
    let levels = Levels {
        read: false,
        navigate: false,
        write: false,
        run: false,
    };
    let state = AiState {
        levels,
        ..AiState::default()
    };
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_ai_state(state, 1, cx)
    });
    let page = ai_page_of(setup);
    set_text_size_of(setup, 20);
    setup.cx.simulate_resize(size(px(width), px(height)));
    setup.cx.run_until_parked();
    let wanted = Level::ALL.to_vec();
    page.update(setup.cx, |_, cx| cx.emit(AiPageEvent::LevelsOn(wanted)));
    setup.cx.run_until_parked();
    assert_eq!(lift_asked_all(setup).len(), 4);
}

/// Turns the wheel over the text of the bar until its end.
fn read_to_the_end(setup: &mut Setup) {
    let text = setup.cx.debug_bounds("lift-text").expect("a text");
    setup.cx.simulate_event(gpui::ScrollEvent {
        position: text.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-100_000.))),
        ..Default::default()
    });
    setup.cx.run_until_parked();
}

/// Finding M1 of the review of w-all: in a low window with a large text the
/// line of level 4 was cut off below, and "all on" counted. Fails if the yes
/// is offered before the last line was in view, if the bar is higher than its
/// share of the window, or if the time before the end was seen counts as rest.
#[gpui::test]
fn no_yes_to_levels_before_the_end_of_the_bar_was_seen(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    ask_for_all_four(&mut setup, 480., 320.);
    let events = told(&mut setup);
    let_the_bar_rest(&mut setup);
    let bar = setup.cx.debug_bounds("lift").expect("the bar");
    assert!(bar.size.height <= px(320. * mimir_ui::workspace::QUESTION_SHARE));
    assert!(setup.cx.debug_bounds("lift-confirm").is_none());
    let offered = |setup: &mut Setup| {
        setup
            .workspace
            .read_with(setup.cx, |workspace, _| workspace.lift_is_offered())
    };
    assert!(!offered(&mut setup));
    // The no is there all the time, inside the bar.
    let keep = setup.cx.debug_bounds("lift-keep").expect("the no");
    assert!(keep.top() >= bar.top() && keep.bottom() <= bar.bottom());

    read_to_the_end(&mut setup);
    assert!(offered(&mut setup));
    press(&mut setup, "lift-confirm");
    assert_eq!(lift_asked_all(&mut setup).len(), 4, "it rests from then on");
    assert_eq!(decided(&events), []);
    let_the_bar_rest(&mut setup);
    press(&mut setup, "lift-confirm");
    assert!(lift_asked_all(&mut setup).is_empty());
    assert_eq!(decided(&events).len(), 2, "confirmed, and passed on");
}

/// Seen in the built program at 640 wide with the largest text: without the yes
/// the answers were lower, so the end of the text was in view for one frame,
/// and the yes that came with it pushed two lines out of sight. Fails if at any
/// height of the window a yes is offered to a text whose end does not show.
#[gpui::test]
fn the_yes_never_pushes_the_end_of_the_text_out_of_sight(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let (mut offered, mut hidden) = (0, 0);
    // Wide enough for both answers beside the words, and too narrow for that.
    let widths = [480., 640., 700.];
    for (width, height) in widths
        .into_iter()
        .flat_map(|width| (240..1600).step_by(20).map(move |height| (width, height)))
    {
        ask_for_all_four(&mut setup, width, height as f32);
        let text = setup.cx.debug_bounds("lift-text").expect("a text");
        let whole = setup.cx.debug_bounds("lift-text-whole").expect("lines");
        let shows = whole.bottom() <= text.bottom() + px(1.);
        let yes = setup.cx.debug_bounds("lift-confirm").is_some();
        assert_eq!(yes, shows, "{width} {height}: {whole:?} in {text:?}");
        if yes {
            offered += 1;
        } else {
            hidden += 1;
        }
        press(&mut setup, "lift-keep");
        assert!(lift_asked_all(&mut setup).is_empty());
    }
    assert!(offered > 0 && hidden > 0, "{offered} and {hidden}");
}

/// The words in the place of the yes stand over those that keep their room.
/// Fails if they need more than there is.
#[test]
fn the_words_before_the_yes_fit_the_room_of_those_after_it() {
    for locale in ["de", "en"] {
        let long = |key| mimir_ui::text(key, locale).chars().count();
        assert!(long("lift.read_to_end") < long("lift.by_click"), "{locale}");
    }
}

/// The same guard stands before a single thing: there is one bar. Fails if a
/// text of its own is offered a yes while its end is out of sight.
#[gpui::test]
fn no_yes_to_a_single_thing_before_its_end_was_seen(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    set_text_size_of(&mut setup, 20);
    setup.cx.simulate_resize(size(px(400.), px(240.)));
    setup.cx.run_until_parked();
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    let_the_bar_rest(&mut setup);
    assert!(lift_asked(&mut setup).is_some());
    assert!(setup.cx.debug_bounds("lift-confirm").is_none());
    assert_eq!(isolated(&mut setup), [2]);
}

/// As with one switch (the owner's report of 30 December 2026): if one of the
/// levels waits for the vault, the window does not ask for any of them and
/// says what helps. Fails if a yes is asked for that can only come to nothing.
#[gpui::test]
fn all_levels_are_not_asked_about_while_one_of_them_waits_for_the_vault(cx: &mut TestAppContext) {
    use mimir_core::access::{LevelsWait, VoidReason};
    use mimir_proto::control::{Level, Levels};
    use mimir_ui::ai_page::AiPageEvent;
    let mut setup = open_two(cx);
    let wait = LevelsWait {
        levels: Levels {
            read: false,
            navigate: false,
            write: false,
            run: true,
        },
        why: VoidReason::VaultLocked,
    };
    let state = |levels_wait| mimir_ui::ai_page::AiState {
        levels_wait,
        ..Default::default()
    };
    let set = |setup: &mut Setup, state| {
        setup.workspace.update(setup.cx, |workspace, cx| {
            workspace.set_ai_state(state, 1, cx)
        });
        setup.cx.run_until_parked();
    };
    set(&mut setup, state(Some(wait)));
    let page = ai_page_of(&mut setup);
    let events = told(&mut setup);
    let ask = |setup: &mut Setup| {
        let wanted = vec![Level::Write, Level::Run];
        page.update(setup.cx, |_, cx| cx.emit(AiPageEvent::LevelsOn(wanted)));
        setup.cx.run_until_parked();
    };
    ask(&mut setup);
    assert!(lift_asked_all(&mut setup).is_empty());
    assert_eq!(decided(&events), []);
    let said = notice_of(&mut setup).expect("the window says why");
    assert!(
        said.contains(&mimir_ui::text("void.vault_locked", "en")),
        "{said}"
    );
    // With the vault open the same click asks for both.
    set(&mut setup, state(None));
    ask(&mut setup);
    assert_eq!(lift_asked_all(&mut setup).len(), 2);
}
