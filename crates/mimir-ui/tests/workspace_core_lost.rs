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
