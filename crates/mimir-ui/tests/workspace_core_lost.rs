//! What the window does when the core has failed or refuses what was typed:
//! nothing of the vault stays, and nobody else finishes a half line.
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

/// Finding R1 of the seventh review: the window kept what the vault gave,
/// for good, once the core had failed. Fails if the handler of
/// `Event::CoreFailed` does not call `forget_what_the_vault_gave`.
#[gpui::test]
fn a_window_whose_core_has_failed_holds_nothing_of_the_vault(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.ways.borrow_mut() = vec![master_way()];
    type_a_profile_with_a_password(&mut setup, "not-a-real-password");
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    // Tall enough for the whole page: a click needs its place in the window.
    setup.cx.simulate_resize(size(px(1200.), px(4000.)));
    press(&mut setup, "vault-delete-vault");
    type_into_vault_field(&mut setup, "vault-proof-master", MASTER);
    let holders = |setup: &mut Setup| {
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            workspace.vault_holders_for_test(cx)
        })
    };
    assert_eq!(
        holders(&mut setup),
        [("clipboard", false), ("vault", true), ("ssh", true)]
    );

    // Without the word of the lock before it: the window relies on none.
    setup.event(Event::CoreFailed {});

    assert_eq!(
        holders(&mut setup),
        [("clipboard", false), ("vault", false), ("ssh", false)]
    );
    let said = notice_of(&mut setup).expect("the window says it");
    assert_eq!(said, mimir_ui::text("notice.core_failed", "en"));
}

/// Finding R10 of the seventh review: the beginning of a line of the user's
/// had arrived, its rest was refused, and a client's Enter ran it. Fails
/// without the arm for a held pane in `carry_out`, and if the mark goes by
/// anything but something the user typed that arrived.
#[gpui::test]
fn nothing_of_a_client_goes_into_a_pane_that_lost_the_end_of_the_users_line(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.core.input_refused.set(true);
    setup.cx.simulate_keystrokes("o");
    setup.cx.run_until_parked();
    // The way is free again, and still nobody but the user ends that line.
    setup.core.input_refused.set(false);
    setup.core.take();

    let tools = |pane: u64| {
        [
            Tool::SendEnter { pane },
            Tool::SendKey {
                pane,
                key: NamedKey::PageUp,
            },
            Tool::RunCommand {
                pane,
                command: "ls".into(),
            },
            Tool::WriteText {
                pane,
                text: "ld".into(),
            },
        ]
    };
    for tool in tools(2) {
        let answer = carry(&mut setup, tool);
        assert_eq!(answer.map_err(|told| told.code), Err(RefusalCode::Busy));
    }
    assert_eq!(setup.core.take(), [], "nothing went to the core");
    // The other pane is not held.
    for tool in tools(1) {
        carry(&mut setup, tool).expect("carried out");
    }
    setup.core.take();

    setup.cx.simulate_keystrokes("c");
    setup.cx.run_until_parked();
    carry(&mut setup, Tool::SendEnter { pane: 2 }).expect("the user went on");
}
