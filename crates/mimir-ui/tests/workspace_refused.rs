//! The workspace: what the core or the gate refuses leaves nothing behind
//! that looks as if it had been done (findings M1, M4, L1, L2 and L3 of the
//! review of 26 December 2026; `docs/SPEC.md`, "Aufheben braucht eine
//! Bestätigung" and "Ein Pane, das von selbst endet").
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

use mimir_core::access::DeveloperMode;

/// A program in pane 1 ends by itself while the user types there: the rest
/// of the line and its Enter land in no pane.
fn ends_by_itself_and_hands_on_nothing(setup: &mut Setup) {
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.event(Event::PaneExited {
        pane: PaneId(1),
        exit: Exit::Code(0),
    });
    setup.event(Event::PaneClosed { pane: PaneId(1) });
    setup.core.take();
    setup.cx.simulate_keystrokes("r e t enter");
    assert!(!typed_into_a_pane(&setup.core.take()));
}

/// Finding M1. Fails if `stays_after_all` leaves the user's mark.
#[gpui::test]
fn a_detach_the_core_refused_is_no_close_of_the_users_later(cx: &mut TestAppContext) {
    let mut setup = open_in_session(cx);
    setup.split_right(2);
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(1)));
    *setup.core.detach_fails.borrow_mut() = Some("not in a session".to_owned());
    let view = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.pane_view(PaneId(1)).expect("the pane").clone()
    });
    view.update(setup.cx, |_, cx| {
        cx.emit(mimir_ui::terminal::TerminalViewEvent::DetachRequested)
    });
    setup.cx.run_until_parked();
    assert!(setup
        .core
        .take()
        .contains(&Request::DetachPane { pane: PaneId(1) }));

    ends_by_itself_and_hands_on_nothing(&mut setup);
}

/// The same for a close, the other way the user lets a pane go. Fails if
/// `close_for_user` does not look at the answer.
#[gpui::test]
fn a_close_the_core_refused_is_no_close_of_the_users_later(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(1)));
    setup.core.shell_waits.set(Some(Some(true)));
    setup.core.close_fails.set(true);
    setup.core.take();
    close_key(&mut setup);
    assert!(setup
        .core
        .take()
        .contains(&Request::ClosePane { pane: PaneId(1) }));

    ends_by_itself_and_hands_on_nothing(&mut setup);
}

/// Finding L3: the user presses close and goes on to another pane before the
/// host has said whether a program runs. The question stands in its pane; the
/// keys stay where the user is. Fails if `put_close_question` activates the
/// pane whatever happened since.
#[gpui::test]
fn the_question_before_closing_does_not_call_the_user_back(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.shell_waits.set(Some(Some(false)));
    let workspace = setup.workspace.clone();
    // The key and the choice of another pane before any answer can come.
    setup.cx.update(|window, cx| {
        window.dispatch_action(Box::new(mimir_ui::workspace::ClosePane), cx);
        cx.defer(move |cx| {
            let sidebar = workspace.read(cx).sidebar().clone();
            sidebar.update(cx, |_, cx| cx.emit(SidebarEvent::PaneChosen(PaneId(1))));
        });
    });
    setup.cx.run_until_parked();

    assert!(close_choice_of(&mut setup, 2).is_some(), "it is asked");
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert!(setup.core.take().iter().all(|request| !matches!(
        request,
        Request::Input { pane, .. } if *pane == PaneId(2)
    )));
}

/// A workspace whose owner has not decided on anything yet: what `open_two`
/// lets go at once waits here.
fn undecided(cx: &mut TestAppContext) -> Setup<'_> {
    cx.update(workspace::init);
    let core = Rc::new(FakeCore::default());
    let client: Rc<dyn CoreClient> = core.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        Workspace::new(
            client,
            FirstPanes::Sessions(vec!["pane-1".to_owned()]),
            window,
            cx,
        )
    });
    cx.run_until_parked();
    let mut setup = Setup {
        core,
        workspace,
        cx,
    };
    setup.announce(1);
    setup
}

/// The number of the last yes the owner is to decide on.
fn wanted(events: &Rc<RefCell<Vec<WorkspaceEvent>>>) -> u64 {
    events
        .borrow()
        .iter()
        .rev()
        .find_map(|event| match event {
            WorkspaceEvent::LiftWanted {
                pane: PaneId(1),
                number,
            } => Some(*number),
            _ => None,
        })
        .expect("the owner is asked")
}

/// Why the gate does not let the pane go, where it does not.
fn the_vault_is_locked() -> mimir_core::access::Void {
    mimir_core::access::VoidReason::VaultLocked.into()
}

fn decide(setup: &mut Setup, number: u64, lifted: bool) {
    let lifted = lifted.then_some(()).ok_or_else(the_vault_is_locked);
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.lift_decided(PaneId(1), number, lifted, cx)
    });
    setup.cx.run_until_parked();
}

fn let_go(events: &Rc<RefCell<Vec<WorkspaceEvent>>>) -> usize {
    events
        .borrow()
        .iter()
        .filter(|event| {
            **event
                == WorkspaceEvent::Isolated {
                    pane: PaneId(1),
                    isolated: false,
                }
        })
        .count()
}

/// Finding M4. Until the gate has let the pane go it is isolated in the
/// window and in what is saved, and nobody is told otherwise; if the gate has
/// not, it stays so and the user is told. Fails if `isolate_by_user` lets go
/// at the yes.
///
/// Finding N1 of the review of 27 December 2026: the core has noted "lifted"
/// by then, and a client was let in on that word. So the pane is isolated
/// once more as every isolation is, with the event on which the owner tells
/// the core, counts the isolation and hears whether it was written. Fails if
/// `lift_decided` leaves out `isolate_by_user`, or takes the yes out of
/// `lifts_waiting` before it.
#[gpui::test]
fn a_lift_the_gate_refuses_leaves_the_pane_isolated_and_saved_so(cx: &mut TestAppContext) {
    let mut setup = undecided(cx);
    let events = told(&mut setup);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    confirm_lift(&mut setup);
    let first = wanted(&events);
    assert_eq!(isolated(&mut setup), [1]);
    assert_eq!(layout_of(&mut setup).isolated, ["pane-1"]);
    assert_eq!(let_go(&events), 0);

    let once_more = |events: &Rc<RefCell<Vec<WorkspaceEvent>>>| {
        let again = WorkspaceEvent::Isolated {
            pane: PaneId(1),
            isolated: true,
        };
        events
            .borrow()
            .iter()
            .filter(|event| **event == again)
            .count()
    };
    let before = once_more(&events);
    decide(&mut setup, first, false);
    assert_eq!(once_more(&events), before + 1, "everybody hears it, once");
    assert_eq!(isolated(&mut setup), [1]);
    assert_eq!(layout_of(&mut setup).isolated, ["pane-1"]);
    assert_eq!(let_go(&events), 0);
    let notice = notice_of(&mut setup).expect("the user is told");
    // (Not the older line that its shell keeps its history.)
    let said = mimir_ui::text("notice.lift_void", "en")
        .replace("%{pane}", "1")
        .replace("%{why}", &mimir_ui::text("void.vault_locked", "en"));
    assert_eq!(notice, said);

    // Confirmed once more: an answer to the first yes decides nothing.
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    confirm_lift(&mut setup);
    decide(&mut setup, first, true);
    assert_eq!(isolated(&mut setup), [1]);
    let second = wanted(&events);
    decide(&mut setup, second, true);
    assert_eq!(isolated(&mut setup), Vec::<u64>::new());
    assert_eq!(layout_of(&mut setup).isolated, Vec::<String>::new());
    assert_eq!(let_go(&events), 1);
}

/// The core could not write the mark of the isolated time: the gate was not
/// asked, the pane is isolated still, everybody hears that word once more,
/// and the user is told why. An answer to an older yes changes nothing.
/// Fails if `lift_not_written` lets the pane go, keeps the word to itself,
/// says nothing, or does not look at the number of the yes.
#[gpui::test]
fn a_lift_the_core_cannot_write_down_leaves_the_pane_isolated(cx: &mut TestAppContext) {
    let mut setup = undecided(cx);
    let events = told(&mut setup);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    confirm_lift(&mut setup);
    let number = wanted(&events);
    let refuse = |setup: &mut Setup, number: u64| {
        setup.workspace.update(setup.cx, |workspace, cx| {
            let code = mimir_proto::ErrorCode::Unavailable;
            workspace.lift_not_written(PaneId(1), number, code, "the disk is full", cx)
        });
        setup.cx.run_until_parked();
    };
    let kept = WorkspaceEvent::Isolated {
        pane: PaneId(1),
        isolated: true,
    };

    refuse(&mut setup, number.wrapping_sub(1));
    assert_ne!(events.borrow().last(), Some(&kept), "an older yes");

    refuse(&mut setup, number);
    assert_eq!(isolated(&mut setup), [1]);
    assert_eq!(layout_of(&mut setup).isolated, ["pane-1"]);
    assert_eq!(let_go(&events), 0);
    assert_eq!(events.borrow().last(), Some(&kept));
    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("was not lifted"), "{notice}");

    // The gate's answer to that yes comes too late to let it go.
    decide(&mut setup, number, true);
    assert_eq!(isolated(&mut setup), [1]);
}

/// Isolated once more while the yes waits: the owner hears it, although the
/// window shows no change, and the yes comes to nothing. Fails if
/// `isolate_by_user` keeps the later word to itself.
#[gpui::test]
fn isolating_while_a_lift_waits_is_told_and_outlasts_it(cx: &mut TestAppContext) {
    let mut setup = undecided(cx);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    let events = told(&mut setup);
    confirm_lift(&mut setup);
    let number = wanted(&events);
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.isolate_pane(PaneId(1), cx)
    });
    setup.cx.run_until_parked();
    assert_eq!(
        events.borrow().last(),
        Some(&WorkspaceEvent::Isolated {
            pane: PaneId(1),
            isolated: true
        })
    );
    decide(&mut setup, number, true);
    assert_eq!(isolated(&mut setup), [1]);
    assert_eq!(let_go(&events), 0);
}

/// Finding L2, and M5 for the switch that keeps the mode on: the bar says
/// what comes with it, in both languages.
#[gpui::test]
fn the_bar_says_that_ssh_comes_with_the_mode_and_that_it_outlives_the_start(
    cx: &mut TestAppContext,
) {
    use mimir_core::access::{DeveloperSwitch, Widening};
    use mimir_ui::ai_page::AiPageEvent;
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    let page = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.ai_page().cloned())
        .expect("the page is shown");
    let press_switch = |setup: &mut Setup, switch, on| {
        page.update(setup.cx, |_, cx| {
            cx.emit(AiPageEvent::DeveloperChanged(switch, on))
        });
        setup.cx.run_until_parked();
        setup
            .workspace
            .read_with(setup.cx, |workspace, _| workspace.lift_says())
            .expect("the bar stands")
    };
    let ssh = mimir_ui::text("lift.developer_with_ssh", "en");
    let without = press_switch(&mut setup, DeveloperSwitch::Mode, true);
    assert!(!without.contains(&ssh), "{without}");
    gate_says(
        &mut setup,
        &[],
        DeveloperMode {
            ssh: true,
            ..DeveloperMode::default()
        },
    );
    let with = press_switch(&mut setup, DeveloperSwitch::Mode, true);
    assert!(with.contains(&ssh), "{with}");

    let _ = press_switch(&mut setup, DeveloperSwitch::OffAtStart, false);
    let asked = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.lift_asked());
    assert_eq!(asked, Some(Widening::DeveloperStays));
}

/// Lines the core's own log could not take are told as their number, in the
/// fixed words of the window and nothing else: also those of before the
/// window was there, and again whenever more are missing. Fails if
/// `say_what_is_not_logged` waits for a change before it looks, tells
/// nothing, or puts anything but the number into its words.
#[gpui::test]
fn lines_the_cores_log_could_not_take_are_told_as_their_number(cx: &mut TestAppContext) {
    let mut setup = undecided(cx);
    let window = setup
        .cx
        .update(|window, _| window.window_handle())
        .downcast::<Workspace>()
        .expect("the window of a workspace");
    let (unwritten, heard) = tokio::sync::watch::channel(2_u64);
    let mut app = setup.cx.to_async();
    mimir_ui::gate_changes::say_what_is_not_logged(heard, window, &mut app);
    let words = mimir_ui::text("notice.core_log_unwritten", "en");
    assert!(words.contains("%{count}"), "{words}");
    let said = |count: u64| Some(words.replace("%{count}", &count.to_string()));

    setup.cx.run_until_parked();
    assert_eq!(notice_of(&mut setup), said(2), "missing since before");
    unwritten.send(5).expect("it listens");
    setup.cx.run_until_parked();
    assert_eq!(notice_of(&mut setup), said(5));
    // Written after all: no news. The next one that is missing is.
    unwritten.send(0).expect("it listens");
    setup.cx.run_until_parked();
    unwritten.send(1).expect("it listens");
    setup.cx.run_until_parked();
    assert_eq!(notice_of(&mut setup), said(1));
}

/// The program calls it, once, with the core's own log: a merge can drop the
/// line, and nothing else would notice. Fails if `main.rs` does not.
#[test]
fn the_program_says_what_the_cores_log_could_not_take() {
    let source = concat!(env!("CARGO_MANIFEST_DIR"), "/src/main.rs");
    let source = std::fs::read_to_string(source).expect("the source is there");
    let calls = source
        .lines()
        .filter(|line| {
            line.trim() == "say_what_is_not_logged(core_log.watch_unwritten(), window, cx);"
        })
        .count();
    assert_eq!(calls, 1);
}
