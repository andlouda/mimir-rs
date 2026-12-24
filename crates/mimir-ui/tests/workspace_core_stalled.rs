//! What the window does when the core hangs (`Event::CoreStalled`;
//! `docs/SPEC.md`, "Ein Kern, der hängt"): it says so for good and holds
//! nothing of the vault.
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

/// Finding R2 of the audit of robustness: a core that stood still left the
/// window without a word. Fails if the handler of `Event::CoreStalled` does
/// not set the standing notice, and if `Workspace::notice` does not show it
/// before an ordinary notice.
#[gpui::test]
fn a_window_whose_core_hangs_says_so_and_cannot_have_it_clicked_away(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    setup.event(Event::CoreStalled {});

    let said = notice_of(&mut setup).expect("the window says it");
    assert_eq!(said, mimir_ui::text("notice.core_stalled", "en"));
    // Clicking the notice away leaves it: nothing else says that the vault
    // stays locked until the restart.
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.dismiss_notice(cx);
    });
    let said = notice_of(&mut setup).expect("the window still says it");
    assert_eq!(said, mimir_ui::text("notice.core_stalled", "en"));
    // Something ordinary that goes wrong afterwards does not stand in
    // front of it.
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.show_notice("something else".to_owned(), cx);
    });
    let said = notice_of(&mut setup).expect("the window still says it");
    assert_eq!(said, mimir_ui::text("notice.core_stalled", "en"));
}

/// The window lets go of what the vault gave, also if the word of the lock
/// itself did not come. Fails if the handler of `Event::CoreStalled` does
/// not call `forget_what_the_vault_gave`.
#[gpui::test]
fn a_window_whose_core_hangs_holds_nothing_of_the_vault(cx: &mut TestAppContext) {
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

    setup.event(Event::CoreStalled {});

    assert_eq!(
        holders(&mut setup),
        [("clipboard", false), ("vault", false), ("ssh", false)]
    );
}
