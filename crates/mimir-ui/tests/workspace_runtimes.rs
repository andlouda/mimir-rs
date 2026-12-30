//! What panes run in, as the window asks for it (`docs/SPEC.md`, "Laufzeit
//! eines Panes"): whose word opens a pane without a box.
//!
//! The fake core and the helpers are shared with the other `workspace_*.rs`
//! programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

use mimir_proto::{PaneRuntime, WhyNoBox};
use mimir_ui::settings_page::SettingsPageEvent;

/// A client opens a pane.
fn client_opens(
    setup: &mut Setup,
) -> tokio::sync::oneshot::Receiver<Result<Carried, mimir_core::access::Refusal>> {
    let (reply, answer) = tokio::sync::oneshot::channel();
    let tool = Tool::OpenPane {
        beside: Some(1),
        side: None,
        name: None,
    };
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.run_until_parked();
    answer
}

/// The user does this on the page Settings.
fn on_the_page(setup: &mut Setup, event: SettingsPageEvent) {
    setup.cx.dispatch_action(OpenSettings);
    let page = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.settings_page().cloned())
        .expect("the page");
    page.update(setup.cx, |_, cx| cx.emit(event));
    setup.cx.run_until_parked();
}

/// Fails if a pane a client opens is asked for as it is set, or without a
/// box: `by_client` in `request_for_pane`.
#[gpui::test]
fn a_pane_a_client_opens_is_asked_for_in_a_box_whatever_is_set(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    on_the_page(
        &mut setup,
        SettingsPageEvent::PaneRuntimeChosen(PaneRuntime::Plain),
    );
    setup.core.opened_in.borrow_mut().clear();
    client_opens(&mut setup);
    assert_eq!(*setup.core.opened_in.borrow(), [PaneRuntime::Box]);
}

/// Fails if a client's pane opens after a refusal that is not the machine's
/// own, or if one is refused on a machine that makes no box for anybody.
#[gpui::test]
fn a_clients_pane_opens_without_a_box_only_where_the_machine_makes_none(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.no_box.set(Some(WhyNoBox::Unknown));
    let mut answer = client_opens(&mut setup);
    assert!(answer.try_recv().expect("answered").is_err());
    let opened = |setup: &Setup| {
        let requests = setup.core.requests.borrow();
        let opens = |one: &&Request| matches!(one, Request::OpenPane { .. });
        requests.iter().filter(opens).count()
    };
    let before = opened(&setup);
    assert!(notice_of(&mut setup).is_some(), "the user is told");

    setup.core.no_box.set(Some(WhyNoBox::Policy));
    client_opens(&mut setup);
    assert_eq!(opened(&setup), before + 1);
}

/// Finding N6. Fails if a link on the way to Mimir's directories opens a pane
/// without a box, or if the user is not told which link it is.
#[gpui::test]
fn a_link_on_the_way_opens_nothing_and_is_named(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.no_box.set(Some(WhyNoBox::LinkOnTheWay));
    let mut answer = client_opens(&mut setup);
    assert!(answer.try_recv().expect("answered").is_err());
    let said = notice_of(&mut setup).expect("a notice");
    assert!(said.contains("/home/u/planted"), "{said}");
}

/// Fails if the click opens a pane in anything but what it says, or if it
/// changes what the next pane gets.
#[gpui::test]
fn one_pane_without_a_box_is_the_users_click_and_no_other_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    on_the_page(&mut setup, SettingsPageEvent::PaneWithoutBoxRequested);
    assert_eq!(*setup.core.opened_in.borrow(), [PaneRuntime::Plain]);
    // The next one of the user's own is asked for as it is set.
    setup.cx.dispatch_action(SplitRight);
    setup.cx.run_until_parked();
    assert_eq!(*setup.core.opened_in.borrow(), [PaneRuntime::Plain]);
}

/// Fails if the choice for new panes does not reach the core.
#[gpui::test]
fn the_choice_for_new_panes_reaches_the_core(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let runtime = PaneRuntime::Plain;
    on_the_page(&mut setup, SettingsPageEvent::PaneRuntimeChosen(runtime));
    let requests = setup.core.requests.borrow();
    assert!(requests.contains(&Request::SetPaneRuntime { runtime }));
}

/// A pane that comes back after a restart of the machine, and one that goes back
/// to a session it had lost. Fails if either stays away without a word because
/// its box could not be made.
#[gpui::test]
fn a_pane_that_cannot_come_back_for_want_of_a_box_is_not_silent(cx: &mut TestAppContext) {
    let mut setup = open_after_restart(cx, &[], layout_before_the_restart(), |core| {
        core.no_box.set(Some(WhyNoBox::TooSlow));
    });
    let reason = mimir_ui::runtime_view::not_opened(WhyNoBox::TooSlow, None);
    assert_eq!(notice_of(&mut setup), Some(reason));
}

#[gpui::test]
fn a_session_that_cannot_be_taken_up_for_want_of_a_box_is_not_silent(cx: &mut TestAppContext) {
    let mut setup = open_with_sessions(cx, &["pane-1"], false);
    setup.announce(1);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.event(Event::PaneExited {
        pane: PaneId(1),
        exit: Exit::Lost,
    });
    setup.core.no_box.set(Some(WhyNoBox::TooSlow));
    setup.cx.simulate_keystrokes("enter");
    setup.cx.run_until_parked();
    let said = notice_of(&mut setup).expect("a notice");
    let reason = mimir_ui::runtime_view::not_opened(WhyNoBox::TooSlow, None);
    assert_eq!(said, reason);
}
