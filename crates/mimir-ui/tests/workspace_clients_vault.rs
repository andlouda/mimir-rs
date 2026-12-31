//! The workspace: AI clients over the control interface, and the vault.
//! The core here is a stand-in that records requests and answers at once;
//! events are handed to the workspace the way the real core's events are.
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

#[gpui::test]
fn the_sidebar_says_that_clients_are_connected_while_the_page_is_closed(cx: &mut TestAppContext) {
    use mimir_ui::ai_page::{AiState, ClientRow};
    let mut setup = open(cx);
    let label = |setup: &mut Setup| {
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            workspace.sidebar().read(cx).ai_label()
        })
    };
    assert_eq!(label(&mut setup), "AI");

    let connected = AiState {
        enabled: true,
        clients: vec![ClientRow {
            role: "mcp".into(),
            name: "claude-code".into(),
            since: 1_766_160_000_000,
        }],
        ..AiState::default()
    };
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_ai_state(connected, 1_766_160_000_000, cx)
    });

    let shown = label(&mut setup);
    assert!(shown.contains('1') && shown != "AI", "{shown}");
}

#[gpui::test]
fn a_password_typed_for_a_profile_goes_into_the_open_vault(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.vault.set(Some(VaultStatus::Unlocked));
    type_a_profile_with_a_password(&mut setup, "not-a-real-password");

    setup.cx.simulate_keystrokes("enter");
    setup.cx.run_until_parked();

    // The profile is saved first; the secret follows under the id the core
    // gave the profile.
    let asked = setup.core.take();
    let id = match asked.first() {
        Some(Request::SaveProfile { profile }) => {
            assert_eq!(profile.auth, SshAuth::Password);
            setup.core.profiles.borrow()[0].id.clone()
        }
        other => panic!("{other:?}"),
    };
    assert!(
        asked.contains(&Request::StoreSecret {
            profile: id.clone(),
            slot: SecretSlot::Login,
            secret: SecretText::new("not-a-real-password".to_owned()),
        }),
        "{asked:?}"
    );
    // Nothing that is printed of the requests shows the password.
    assert!(!format!("{asked:?}").contains("not-a-real-password"));
    assert_eq!(
        *setup.core.kept.borrow(),
        [KeptSecret {
            profile: id,
            slot: SecretSlot::Login
        }]
    );
    // Nothing went wrong, and nothing says so.
    assert!(!says_a_failure(&mut setup));
}

#[gpui::test]
fn with_the_vault_closed_a_typed_password_is_not_kept_and_the_window_says_so(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    type_a_profile_with_a_password(&mut setup, "not-a-real-password");

    setup.cx.simulate_keystrokes("enter");
    setup.cx.run_until_parked();

    // The profile is saved all the same. (Without a name it is called by
    // its user and host.)
    assert_eq!(
        ssh_rows(&mut setup),
        (SshView::List, vec!["ops@lab.example.org".to_owned()])
    );
    assert_eq!(*setup.core.kept.borrow(), []);
    // The user is told that the password was not kept and what opens the
    // way, instead of believing it was. The notice does not repeat it.
    assert!(says_a_failure(&mut setup));
    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(!notice.contains("not-a-real-password"));
    assert!(notice.contains("vault"), "{notice}");
}

#[gpui::test]
fn a_profile_saved_without_a_typed_secret_asks_the_vault_for_nothing(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.vault.set(Some(VaultStatus::Unlocked));
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-new");
    type_into_ssh_field(&mut setup, "host", "lab.example.org");
    type_into_ssh_field(&mut setup, "user", "ops");
    setup.core.take();

    setup.cx.simulate_keystrokes("enter");
    setup.cx.run_until_parked();

    let asked = setup.core.take();
    assert!(
        !asked
            .iter()
            .any(|request| matches!(request, Request::StoreSecret { .. })),
        "{asked:?}"
    );
    assert_eq!(notice_of(&mut setup), None);
}

/// The form of a host is open, another window makes the host a server, and this
/// window hears of it: the form still says what the host was for. Fails if
/// `Workspace::form_is_older` lets it through, at the first Save or at the
/// second; or if the form does not send what it was opened with, which is all
/// the core has to go by.
#[gpui::test]
fn a_form_that_is_older_than_the_profile_is_not_sent_however_often_it_is_saved(
    cx: &mut TestAppContext,
) {
    use mimir_proto::ssh::SshPurpose;
    let mut setup = open_two(cx);
    // Tall enough for the whole page, the editor included.
    setup.cx.simulate_resize(gpui::size(px(1200.), px(4000.)));
    let host = SshProfile {
        auth: SshAuth::Password,
        purpose: Some(SshPurpose::AgentHost),
        agent_host: true,
        ..build_box()
    };
    setup.core.profiles.borrow_mut().push(host.clone());
    setup.core.kept.borrow_mut().push(KeptSecret {
        profile: host.id.clone(),
        slot: SecretSlot::Login,
    });
    let saves = |asked: Vec<Request>| -> Vec<Request> {
        let is_save = |request: &Request| {
            matches!(
                request,
                Request::SaveProfile { .. } | Request::SaveProfileForm { .. }
            )
        };
        asked.into_iter().filter(is_save).collect()
    };
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-edit-0");

    let server = SshProfile {
        purpose: Some(SshPurpose::Server),
        agent_host: false,
        ..host.clone()
    };
    *setup.core.profiles.borrow_mut() = vec![server.clone()];
    // The window lists the profiles again, and the form stays open.
    press(&mut setup, "ssh-forget");
    press(&mut setup, "ssh-forget-yes");
    setup.core.take();
    for time in ["first", "second"] {
        press(&mut setup, "ssh-save");
        assert_eq!(saves(setup.core.take()), [], "{time}");
        let said = mimir_ui::text("notice.profile_changed_since", "en");
        assert_eq!(notice_of(&mut setup), Some(said), "{time}");
    }
    assert_eq!(*setup.core.profiles.borrow(), [server]);

    // As it was when the form was opened it is sent, with that beside it.
    *setup.core.profiles.borrow_mut() = vec![host.clone()];
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-save");
    let sent = saves(setup.core.take());
    assert!(
        matches!(
            sent.as_slice(),
            [Request::SaveProfileForm { opened, .. }] if **opened == host
        ),
        "{sent:?}"
    );
}

#[gpui::test]
fn a_kept_secret_is_named_at_its_profile_and_forgotten_when_the_user_says_so(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    let profile = SshProfile {
        auth: SshAuth::Password,
        ..build_box()
    };
    setup.core.profiles.borrow_mut().push(profile.clone());
    setup.core.kept.borrow_mut().push(KeptSecret {
        profile: profile.id.clone(),
        slot: SecretSlot::Login,
    });
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    // The list says where secrets are: in the sealed file, not in a
    // keyring of the system.
    assert!(setup.cx.debug_bounds("ssh-secrets-in-file").is_some());
    press(&mut setup, "ssh-edit-0");
    // The page knows from the vault that a secret is kept for the profile.
    assert!(setup.cx.debug_bounds("ssh-forget").is_some());
    setup.core.take();

    press(&mut setup, "ssh-forget");
    assert_eq!(setup.core.take(), [], "the first click only asks");
    press(&mut setup, "ssh-forget-yes");

    let asked = setup.core.take();
    assert_eq!(
        asked.first(),
        Some(&Request::ForgetSecret {
            profile: profile.id.clone(),
            slot: SecretSlot::Login,
        }),
        "{asked:?}"
    );
    assert_eq!(*setup.core.kept.borrow(), []);
    // The vault was asked again, and nothing is left to forget.
    assert!(setup.cx.debug_bounds("ssh-forget").is_none());
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn the_vault_row_of_the_sidebar_shows_how_the_vault_stands_and_what_it_keeps(
    cx: &mut TestAppContext,
) {
    use mimir_ui::settings_page::{Place, PlaceKind, SettingsInfo};
    let mut setup = open_two(cx);
    let panes_began = setup.pane_bounds(1).left();
    let places = vec![Place {
        kind: PlaceKind::Vault,
        path: "/home/someone/.local/share/mimir-rs-vault".into(),
    }];
    setup.workspace.update(setup.cx, |workspace, cx| {
        let info = SettingsInfo {
            places,
            ..SettingsInfo::default()
        };
        workspace.set_settings_info(info, cx)
    });
    setup.core.profiles.borrow_mut().push(build_box());
    // One secret of a profile that is there, one of a profile that is gone.
    *setup.core.kept.borrow_mut() = vec![
        KeptSecret {
            profile: build_box().id,
            slot: SecretSlot::Login,
        },
        KeptSecret {
            profile: "000000000000000000000000000000ff".to_owned(),
            slot: SecretSlot::Jump,
        },
    ];
    assert_eq!(vault_view(&mut setup), None);

    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);

    assert_eq!(
        vault_view(&mut setup),
        Some(VaultView {
            status: Some(VaultStatus::Locked),
            kept: vec![
                KeptRow {
                    profile: build_box().id,
                    name: Some("Build box".to_owned()),
                    slot: SecretSlot::Login,
                    hop: None,
                },
                KeptRow {
                    profile: "000000000000000000000000000000ff".to_owned(),
                    name: None,
                    slot: SecretSlot::Jump,
                    hop: None,
                },
            ],
            // Mimir has no SSH key in this test, so no profile logs in
            // with one.
            ssh_keys: Vec::new(),
            key_users: Vec::new(),
            // The profiles of this machine, for naming what an export holds.
            profiles: vec![KnownProfile {
                id: build_box().id,
                name: "Build box".to_owned(),
            }],
            directory: Some("/home/someone/.local/share/mimir-rs-vault".into()),
            // The core has named the vault and no way into it, and no key
            // was asked: there is none that could open this vault.
            name: VAULT.to_owned(),
            ways: Vec::new(),
            key: None,
            to_confirm: 0,
            shell_settings: Vec::new(),
        })
    );
    // The page stands in the place of the panes; their programs run on
    // behind it.
    let page = setup
        .cx
        .debug_bounds("vault-page")
        .expect("the page was painted");
    assert_eq!(page.left(), panes_began);
    let hidden = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.pane_bounds(PaneId(1)));
    assert_eq!(hidden, None);
    assert_eq!(setup.shape(), "[1 2]");
}

#[gpui::test]
fn the_page_vault_lists_the_ssh_keys_of_mimir_when_it_is_shown_and_when_they_change(
    cx: &mut TestAppContext,
) {
    use mimir_proto::ssh::{SshKeyInfo, SshKeyKind};
    let mut setup = open_two(cx);
    setup.core.ssh_keys.borrow_mut().push(listed_key());

    // Shown: the window asks the core for the keys and hands them over.
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    let laptop = KeptKey {
        name: "Laptop".to_owned(),
        kind: SshKeyKind::VaultKey,
    };
    let view = vault_view(&mut setup).expect("the page is shown");
    assert_eq!(view.ssh_keys, std::slice::from_ref(&laptop));
    // The vault is locked, and the page still says what it keeps.
    assert!(painted(&mut setup, "vault-key-0"));
    assert!(painted(&mut setup, "vault-keys-kept"));
    assert!(!painted(&mut setup, "vault-empty"));

    // A key is made on the hardware key while the page is shown: when
    // `ssh-keygen` has ended, the page hears of it.
    let stick = SshKeyInfo {
        id: "fedcba9876543210fedcba9876543210".to_owned(), // gitleaks:allow (test dummy, not a key)
        name: "Stick".to_owned(),
        kind: SshKeyKind::HardwareKey {
            verify_required: true,
        },
        ..listed_key()
    };
    setup.core.ssh_keys.borrow_mut().push(stick.clone());
    setup.event(Event::SshKeyMade {
        pane: PaneId(77),
        outcome: mimir_proto::SshKeygenOutcome::Made { key: stick },
    });
    setup.cx.run_until_parked();
    let stick = KeptKey {
        name: "Stick".to_owned(),
        kind: SshKeyKind::HardwareKey {
            verify_required: true,
        },
    };
    let view = vault_view(&mut setup).expect("the page is shown");
    assert_eq!(view.ssh_keys, [laptop.clone(), stick.clone()]);
    assert!(painted(&mut setup, "vault-key-1"));

    // A new state of the vault keeps the keys: the view the window hands
    // over is whole.
    type_into_vault_field(&mut setup, "vault-master", MASTER);
    press(&mut setup, "vault-unlock");
    let view = vault_view(&mut setup).expect("the page is shown");
    assert_eq!(view.status, Some(VaultStatus::Unlocked));
    assert_eq!(view.ssh_keys, [laptop, stick]);
}

#[gpui::test]
fn the_page_vault_knows_the_profiles_that_log_in_with_a_key_of_mimir(cx: &mut TestAppContext) {
    use mimir_proto::ssh::SshLogin;
    let mut setup = open_two(cx);
    let key = listed_key();
    setup.core.ssh_keys.borrow_mut().push(key.clone());
    // Two profiles with the key, one without, one with a key that is gone.
    let with_key = |id: &str, name: &str, key: &str| SshProfile {
        id: id.to_owned(),
        name: name.to_owned(),
        login: SshLogin::VaultKey {
            key: key.to_owned(),
            ignore_forward_agent: false,
        },
        ..build_box()
    };
    *setup.core.profiles.borrow_mut() = vec![
        with_key("000000000000000000000000000000b1", "Pi", &key.id),
        build_box(),
        with_key("000000000000000000000000000000b2", "Agent VM", &key.id),
        with_key(
            "000000000000000000000000000000b3",
            "Old",
            "0".repeat(32).as_str(),
        ),
    ];
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.load_profiles(window, cx)
        });
    setup.cx.run_until_parked();
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    let view = vault_view(&mut setup).expect("the page is shown");
    assert_eq!(view.key_users, ["Agent VM", "Pi"]);
}

#[gpui::test]
fn the_key_for_the_vault_opens_it_and_escape_goes_back_to_the_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let active = setup.active();

    setup.cx.simulate_keystrokes("ctrl-shift-k");
    setup.cx.run_until_parked();
    assert!(vault_view(&mut setup).is_some());

    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();
    assert_eq!(vault_view(&mut setup), None);
    assert_eq!(setup.active(), active);
    assert!(setup.cx.debug_bounds("vault-page").is_none());
}

#[gpui::test]
fn setting_the_vault_up_hands_the_master_password_to_the_core_and_to_nobody_else(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.core.vault.set(Some(VaultStatus::NotSetUp));
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    assert_eq!(
        vault_view(&mut setup).and_then(|view| view.status),
        Some(VaultStatus::NotSetUp)
    );
    setup.core.take();

    type_into_vault_field(&mut setup, "vault-master", MASTER);
    type_into_vault_field(&mut setup, "vault-master-again", MASTER);
    press(&mut setup, "vault-set-up");

    let asked = setup.core.take();
    assert_eq!(
        asked.first(),
        Some(&Request::SetUpVault {
            master: SecretText::new(MASTER.to_owned()),
        }),
        "{asked:?}"
    );
    // Once, and what is printed of it shows nothing.
    let set_ups = asked
        .iter()
        .filter(|request| matches!(request, Request::SetUpVault { .. }))
        .count();
    assert_eq!(set_ups, 1);
    assert!(!format!("{asked:?}").contains(MASTER));
    // The page shows the vault as it stands now: open.
    assert_eq!(
        vault_view(&mut setup).and_then(|view| view.status),
        Some(VaultStatus::Unlocked)
    );
    assert_eq!(notice_of(&mut setup), None);
}

/// Finding M6 of the review of 25 December 2026: the core is too busy to say
/// whether the vault may be opened in this run. The window asks again, and
/// until it was told there is no field for the master password.
///
/// Fails if `Workspace::ask_vault_locking` drops an answer that does not say
/// it, or if the page shows the field before.
#[gpui::test]
fn no_master_password_is_asked_for_until_the_core_said_the_vault_may_open(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // Busy at the first question and at the next two.
    setup.core.locking_busy.set(3);
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    setup.cx.run_until_parked();
    for left in [2, 1, 0] {
        assert_eq!(setup.core.locking_busy.get(), left, "asked each second");
        assert!(setup.cx.debug_bounds("vault-master").is_none());
        assert!(setup.cx.debug_bounds("vault-memory-asking").is_some());
        if left > 0 {
            setup
                .cx
                .executor()
                .advance_clock(std::time::Duration::from_secs(1));
            setup.cx.run_until_parked();
        }
    }
    setup
        .cx
        .executor()
        .advance_clock(std::time::Duration::from_secs(1));
    setup.cx.run_until_parked();
    assert!(setup.cx.debug_bounds("vault-master").is_some());
}

/// Findings M6.1 and M6.2 of the review of the fixes of 25 December 2026: the
/// core never answers the question, or it never gets to it because the
/// profiles were not named. The page is not shut for good: it asks again.
///
/// Fails if the clock of `Workspace::keep_asking_vault_locking` starts only
/// with an answer.
#[gpui::test]
fn the_vault_opens_also_after_an_answer_that_never_came(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.locking_hangs.set(true);
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    setup.cx.run_until_parked();
    assert!(setup.cx.debug_bounds("vault-master").is_none());
    setup.core.locking_hangs.set(false);
    setup
        .cx
        .executor()
        .advance_clock(std::time::Duration::from_secs(1));
    setup.cx.run_until_parked();
    assert!(setup.cx.debug_bounds("vault-master").is_some());
}

/// The second half: the profiles are never named.
///
/// Fails if how the vault stands is asked only behind them.
#[gpui::test]
fn the_vault_opens_also_where_the_profiles_are_not_named(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.profiles_busy.set(true);
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    setup.cx.run_until_parked();
    assert!(setup.cx.debug_bounds("vault-master").is_none());
    setup
        .cx
        .executor()
        .advance_clock(std::time::Duration::from_secs(1));
    setup.cx.run_until_parked();
    assert!(setup.cx.debug_bounds("vault-master").is_some());
}

/// The same finding: a start that shut the vault is known before the page
/// is made, and shows its reason without a word of the core.
///
/// Fails if `Workspace::show_vault` does not hand it to the page.
#[gpui::test]
fn a_start_that_shut_the_vault_is_known_to_the_page_at_once(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.locking_busy.set(usize::MAX);
    let workspace = setup.workspace.clone();
    workspace.update(setup.cx, |workspace, _| workspace.set_vault_shut_by_start());
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    setup.cx.run_until_parked();
    assert!(setup.cx.debug_bounds("vault-memory").is_some());
    assert!(setup.cx.debug_bounds("vault-master").is_none());
}

#[gpui::test]
fn the_vault_is_opened_with_its_master_password_and_locked_again(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    setup.core.take();

    // A wrong master password: the page says so at the field, the vault
    // stays locked, and the bar at the bottom has nothing to add.
    type_into_vault_field(&mut setup, "vault-master", "not-the-master-password");
    press(&mut setup, "vault-unlock");
    // After a wrong master password the page reads how long the next
    // one waits (`docs/SPEC.md`, "Selbstsperre des Tresors").
    assert!(matches!(
        setup.core.take()[..],
        [Request::UnlockVault { .. }, Request::VaultLocking {}]
    ));
    assert!(setup.cx.debug_bounds("vault-problem").is_some());
    assert_eq!(
        vault_view(&mut setup).and_then(|view| view.status),
        Some(VaultStatus::Locked)
    );
    assert_eq!(notice_of(&mut setup), None);

    type_into_vault_field(&mut setup, "vault-master", MASTER);
    press(&mut setup, "vault-unlock");
    assert_eq!(
        vault_view(&mut setup).and_then(|view| view.status),
        Some(VaultStatus::Unlocked)
    );
    assert!(setup.cx.debug_bounds("vault-problem").is_none());
    setup.core.take();

    press(&mut setup, "vault-lock");
    assert_eq!(setup.core.take().first(), Some(&Request::LockVault {}));
    assert_eq!(
        vault_view(&mut setup).and_then(|view| view.status),
        Some(VaultStatus::Locked)
    );
}

#[gpui::test]
fn a_secret_is_deleted_on_the_vault_page_after_the_second_step(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.profiles.borrow_mut().push(build_box());
    setup.core.kept.borrow_mut().push(KeptSecret {
        profile: build_box().id,
        slot: SecretSlot::Login,
    });
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    setup.core.take();

    press(&mut setup, "vault-delete-0");
    assert_eq!(setup.core.take(), [], "the first click only asks");
    press(&mut setup, "vault-delete-yes-0");

    assert_eq!(
        setup.core.take().first(),
        Some(&Request::ForgetSecret {
            profile: build_box().id,
            slot: SecretSlot::Login,
        })
    );
    assert_eq!(*setup.core.kept.borrow(), []);
    assert_eq!(vault_view(&mut setup).map(|view| view.kept), Some(vec![]));
    assert!(setup.cx.debug_bounds("vault-row-0").is_none());
}

#[gpui::test]
fn what_was_typed_into_the_vault_page_is_gone_when_the_page_is_left(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    type_into_vault_field(&mut setup, "vault-master", "half-typed");
    let page = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.vault_page().cloned())
        .expect("the page is shown")
        .downgrade();

    // Another page takes its place: the page with what was typed is not
    // kept behind it.
    choose_in_sidebar(&mut setup, SidebarEvent::SettingsRequested);
    assert_eq!(vault_view(&mut setup), None);
    setup.cx.run_until_parked();
    assert!(page.upgrade().is_none(), "the page is still alive");

    // Coming back, it asks the core anew and starts empty.
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    assert_eq!(
        vault_view(&mut setup).and_then(|view| view.status),
        Some(VaultStatus::Locked)
    );
}

#[gpui::test]
fn the_page_vault_is_told_the_ways_into_the_vault_and_what_the_key_says(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.ways.borrow_mut() = vec![master_way(), desk_key()];
    setup.core.key.set(Some(READY));

    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);

    // The name of the vault and its ways come with its state.
    let view = vault_view(&mut setup).expect("the page is shown");
    assert_eq!(view.status, Some(VaultStatus::Locked));
    assert_eq!(view.name, VAULT);
    assert_eq!(view.ways, [master_way(), desk_key()]);
    // A locked vault with a key as a way in: the page asked what the key
    // says, and was told.
    assert_eq!(view.key, Some(READY));
    let asked = setup.core.requests.borrow().clone();
    let times = |wanted: Request| asked.iter().filter(|request| **request == wanted).count();
    assert!(times(Request::VaultWays {}) >= 1, "{asked:?}");
    assert_eq!(times(Request::HardwareKey {}), 1, "{asked:?}");
    // The ways are on the page, with what the key can do.
    assert!(painted(&mut setup, "vault-way-0") && painted(&mut setup, "vault-way-1"));
    assert!(painted(&mut setup, "vault-way-open-1"));

    // The ways are asked for again whenever the page is told how the vault
    // stands: after it was opened, they are those of the open vault.
    setup.core.requests.borrow_mut().clear();
    type_into_vault_field(&mut setup, "vault-master", MASTER);
    press(&mut setup, "vault-unlock");
    assert_eq!(vault_status(&mut setup), Some(VaultStatus::Unlocked));
    let asked = setup.core.requests.borrow().clone();
    assert!(asked.contains(&Request::VaultWays {}), "{asked:?}");
    assert!(painted(&mut setup, "vault-way-remove-1"));
    assert!(painted(&mut setup, "vault-add-key"));
}

#[gpui::test]
fn a_locked_vault_without_a_key_as_a_way_in_has_no_key_asked(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.ways.borrow_mut() = vec![master_way()];
    setup.core.key.set(Some(READY));

    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);

    let view = vault_view(&mut setup).expect("the page is shown");
    assert_eq!(view.ways, [master_way()]);
    // A key could do nothing there: none is asked, and the page knows
    // nothing of one.
    assert_eq!(view.key, None);
    let asked = setup.core.requests.borrow().clone();
    assert!(!asked.contains(&Request::HardwareKey {}), "{asked:?}");
    assert!(painted(&mut setup, "vault-change-password"));
}

#[gpui::test]
fn the_vault_is_opened_with_a_hardware_key_and_what_the_key_said_reaches_the_page(
    cx: &mut TestAppContext,
) {
    let mut setup = open_vault_with(cx, VaultStatus::Locked, vec![master_way(), desk_key()]);
    let unlock = || Request::UnlockVaultWithKey {
        way: DESK.to_owned(),
        pin: typed(PIN),
        confirmed: false,
    };

    // The form asks the key how it stands. Nothing with a PIN goes out.
    press(&mut setup, "vault-way-open-1");
    assert_eq!(setup.core.take(), [Request::HardwareKey {}]);

    // The key says that the PIN is wrong.
    *setup.core.key_answer.borrow_mut() = Some(Response::KeyRefused {
        why: KeyRefusal::WrongPin,
        tries: Some(7),
    });
    type_into_vault_field(&mut setup, "vault-pin", PIN);
    press(&mut setup, "vault-open-with-key");
    // The PIN went out once, and after the key's answer the key was asked
    // how it stands: nothing else, and nothing a second time.
    let asked = setup.core.take();
    assert_eq!(asked, [unlock(), Request::HardwareKey {}]);
    assert!(!format!("{asked:?}").contains(PIN), "{asked:?}");
    assert_eq!(
        vault_problem(&mut setup).as_deref(),
        Some("The key says that this PIN is wrong. Tries left on the key: 7.")
    );
    // The page says it at the key; the bar at the bottom has nothing to
    // add.
    assert_eq!(notice_of(&mut setup), None);
    assert_eq!(vault_status(&mut setup), Some(VaultStatus::Locked));

    // The right PIN and a touch: the vault is open, and the form is gone.
    type_into_vault_field(&mut setup, "vault-pin", PIN);
    press(&mut setup, "vault-open-with-key");
    assert_eq!(setup.core.take().first(), Some(&unlock()));
    assert_eq!(vault_status(&mut setup), Some(VaultStatus::Unlocked));
    assert!(!painted(&mut setup, "vault-form-key-unlock"));
    assert_eq!(vault_problem(&mut setup), None);
}

#[gpui::test]
fn a_hardware_key_is_added_with_a_proof_and_the_new_way_is_listed(cx: &mut TestAppContext) {
    let mut setup = open_vault_with(cx, VaultStatus::Unlocked, vec![master_way()]);

    // The form asks the key how it stands, and nothing else.
    press(&mut setup, "vault-add-key");
    assert_eq!(setup.core.take(), [Request::HardwareKey {}]);

    // A proof that is none: the page says so at its field, and no way is
    // added.
    type_into_vault_field(&mut setup, "vault-key-name", "Desk key");
    type_into_vault_field(&mut setup, "vault-proof-master", "not-the-master-password");
    type_into_vault_field(&mut setup, "vault-pin", PIN);
    press(&mut setup, "vault-add-this-key");
    let asked = setup.core.take();
    // After a wrong master password the page reads how long the next
    // one waits (`docs/SPEC.md`, "Selbstsperre des Tresors").
    assert!(
        matches!(
            asked[..],
            [Request::AddVaultKey { .. }, Request::VaultLocking {}]
        ),
        "{asked:?}"
    );
    assert!(
        !format!("{asked:?}").contains("not-the-master"),
        "{asked:?}"
    );
    assert_eq!(
        vault_problem(&mut setup).as_deref(),
        Some("This is not the master password of the vault. Nothing was changed.")
    );
    assert_eq!(notice_of(&mut setup), None);
    assert_eq!(setup.core.ways.borrow().len(), 1);

    // With the master password the request carries everything the core
    // needs, once.
    type_into_vault_field(&mut setup, "vault-key-name", "Desk key");
    type_into_vault_field(&mut setup, "vault-proof-master", MASTER);
    type_into_vault_field(&mut setup, "vault-pin", PIN);
    press(&mut setup, "vault-add-this-key");
    let asked = setup.core.take();
    assert_eq!(
        asked.first(),
        Some(&Request::AddVaultKey {
            proof: by_master(),
            name: "Desk key".to_owned(),
            pin: typed(PIN),
            confirmed: false,
        }),
        "{asked:?}"
    );
    let added = asked
        .iter()
        .filter(|request| matches!(request, Request::AddVaultKey { .. }))
        .count();
    assert_eq!(added, 1);
    // The page lists the ways as the core names them now, and says what
    // was done.
    let view = vault_view(&mut setup).expect("the page is shown");
    assert_eq!(view.ways.len(), 2);
    assert_eq!(view.ways[1].name, "Desk key");
    assert!(painted(&mut setup, "vault-way-1"));
    assert!(!painted(&mut setup, "vault-form-add-key"));
    assert!(painted(&mut setup, "vault-done"));
    assert_eq!(vault_problem(&mut setup), None);
}

/// Fails if the proof of the first step does not lead to the second, if the
/// second gives another proof than the one from before, or if a way out of
/// it leaves the proof waiting in the core.
#[gpui::test]
fn a_key_is_added_on_the_proof_of_another_in_two_steps(cx: &mut TestAppContext) {
    let mut setup = open_vault_with(cx, VaultStatus::Unlocked, vec![desk_key()]);
    let prove = || Request::ProveForVaultKey {
        way: DESK.to_owned(),
        pin: typed(PIN),
        confirmed: false,
    };

    // The first step, then a way out: the core forgets the proof.
    press(&mut setup, "vault-add-key");
    type_into_vault_field(&mut setup, "vault-proof-pin", PIN);
    setup.core.take();
    press(&mut setup, "vault-prove-key");
    assert_eq!(setup.core.take().first(), Some(&prove()));
    assert!(painted(&mut setup, "vault-form-swap-key"));
    press(&mut setup, "vault-cancel");
    assert_eq!(setup.core.take(), [Request::ForgetVaultProof {}]);

    // Once more, to the end.
    press(&mut setup, "vault-add-key");
    type_into_vault_field(&mut setup, "vault-proof-pin", PIN);
    press(&mut setup, "vault-prove-key");
    type_into_vault_field(&mut setup, "vault-key-name", "Spare key");
    type_into_vault_field(&mut setup, "vault-pin", PIN);
    setup.core.take();
    press(&mut setup, "vault-add-this-key");
    let asked = setup.core.take();
    assert_eq!(
        asked.first(),
        Some(&Request::AddVaultKey {
            proof: VaultProof::Before {},
            name: "Spare key".to_owned(),
            pin: typed(PIN),
            confirmed: false,
        }),
        "{asked:?}"
    );
    // It is done: there is no proof left to forget.
    assert!(!asked.contains(&Request::ForgetVaultProof {}), "{asked:?}");
    let view = vault_view(&mut setup).expect("the page is shown");
    assert_eq!(view.ways.len(), 2);
    assert!(!painted(&mut setup, "vault-form-swap-key"));
}

#[gpui::test]
fn the_page_vault_says_which_touch_the_key_waits_for_when_the_core_says_so(
    cx: &mut TestAppContext,
) {
    let mut setup = open_vault_with(cx, VaultStatus::Unlocked, vec![master_way()]);
    press(&mut setup, "vault-add-key");
    // Nothing is at the key: a word of the core about it changes nothing.
    setup.event(Event::KeyWaits {});
    assert_eq!(vault_touch(&mut setup), None);

    // The key is asked, and nobody touches it yet.
    setup.core.key_hangs.set(true);
    type_into_vault_field(&mut setup, "vault-key-name", "Desk key");
    type_into_vault_field(&mut setup, "vault-proof-master", MASTER);
    type_into_vault_field(&mut setup, "vault-pin", PIN);
    press(&mut setup, "vault-add-this-key");
    assert_eq!(
        vault_touch(&mut setup),
        Some((None, "Touch the key as soon as it blinks.".to_owned()))
    );
    assert!(painted(&mut setup, "vault-touch") && !painted(&mut setup, "vault-touch-count"));

    // The core says each time the key waits for a touch; the page counts.
    // (Three since 25 December 2026: the key is asked once more without
    // the PIN. Before, this test expected "of 2".)
    setup.event(Event::KeyWaits {});
    assert_eq!(
        vault_touch(&mut setup)
            .and_then(|(count, _)| count)
            .as_deref(),
        Some("Touch 1 of 3")
    );
    setup.event(Event::KeyWaits {});
    assert_eq!(
        vault_touch(&mut setup),
        Some((
            Some("Touch 2 of 3".to_owned()),
            "Touch the key once more: it blinks again.".to_owned()
        ))
    );
    assert!(painted(&mut setup, "vault-touch-count"));
    // Nothing of it is for the program in a pane.
    assert!(setup
        .core
        .take()
        .iter()
        .all(|request| !matches!(request, Request::Input { .. })));

    // The page is left: the word of the core goes nowhere and harms
    // nothing.
    setup.cx.simulate_keystrokes("escape");
    setup.event(Event::KeyWaits {});
    assert_eq!(vault_touch(&mut setup), None);
}

#[gpui::test]
fn the_master_password_is_changed_with_the_old_one_and_the_new_one(cx: &mut TestAppContext) {
    // The vault stays locked for this.
    let mut setup = open_vault_with(cx, VaultStatus::Locked, vec![master_way()]);
    let new = "another-master-password";

    press(&mut setup, "vault-change-password");
    assert_eq!(setup.core.take(), [], "the first click only asks");

    // An old one that is wrong is said at its field.
    type_into_vault_field(&mut setup, "vault-old", "not-the-master-password");
    type_into_vault_field(&mut setup, "vault-new", new);
    type_into_vault_field(&mut setup, "vault-new-again", new);
    press(&mut setup, "vault-change");
    let asked = setup.core.take();
    // After a wrong master password the page reads how long the next
    // one waits (`docs/SPEC.md`, "Selbstsperre des Tresors").
    assert!(
        matches!(
            asked[..],
            [
                Request::ChangeMasterPassword { .. },
                Request::VaultLocking {}
            ]
        ),
        "{asked:?}"
    );
    assert!(!format!("{asked:?}").contains(new), "{asked:?}");
    assert_eq!(
        vault_problem(&mut setup).as_deref(),
        Some("This is not the master password of the vault.")
    );
    assert_eq!(notice_of(&mut setup), None);

    type_into_vault_field(&mut setup, "vault-old", MASTER);
    type_into_vault_field(&mut setup, "vault-new", new);
    type_into_vault_field(&mut setup, "vault-new-again", new);
    press(&mut setup, "vault-change");
    assert_eq!(
        setup.core.take().first(),
        Some(&Request::ChangeMasterPassword {
            old: typed(MASTER),
            new: typed(new),
        })
    );
    // The form is gone, the page says what was done, and the vault is as
    // locked as it was.
    assert!(!painted(&mut setup, "vault-form-change"));
    assert!(painted(&mut setup, "vault-done"));
    assert_eq!(vault_status(&mut setup), Some(VaultStatus::Locked));
    assert_eq!(vault_problem(&mut setup), None);
}

#[gpui::test]
fn the_vault_is_deleted_only_with_a_proof_and_its_name(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.profiles.borrow_mut().push(build_box());
    setup.core.kept.borrow_mut().push(KeptSecret {
        profile: build_box().id,
        slot: SecretSlot::Login,
    });
    *setup.core.ways.borrow_mut() = vec![master_way()];
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    setup.core.take();
    let delete = |proof: &str| Request::DeleteVault {
        proof: VaultProof::Master {
            master: typed(proof),
        },
        name: VAULT.to_owned(),
    };

    // The button is at the end of the page: a window that shows all of it.
    setup.cx.simulate_resize(gpui::size(px(1200.), px(4000.)));
    setup.cx.run_until_parked();
    press(&mut setup, "vault-delete-vault");
    assert_eq!(setup.core.take(), [], "the first click only asks");
    assert!(painted(&mut setup, "vault-form-delete"));
    // Without the name there is no action that deletes.
    type_into_vault_field(&mut setup, "vault-proof-master", "not-the-master-password");
    assert!(!painted(&mut setup, "vault-delete-vault-yes"));
    type_into_vault_field(&mut setup, "vault-delete-name-field", VAULT);

    // A proof that is none: nothing is deleted, and the page says so.
    press(&mut setup, "vault-delete-vault-yes");
    // After a wrong master password the page reads how long the next
    // one waits (`docs/SPEC.md`, "Selbstsperre des Tresors").
    assert_eq!(
        setup.core.take(),
        [delete("not-the-master-password"), Request::VaultLocking {}]
    );
    assert_eq!(
        vault_problem(&mut setup).as_deref(),
        Some("This is not the master password of the vault. Nothing was changed.")
    );
    assert_eq!(notice_of(&mut setup), None);
    assert_eq!(vault_status(&mut setup), Some(VaultStatus::Locked));
    assert_eq!(setup.core.kept.borrow().len(), 1);

    // With the proof and the name the core deletes the vault, and the
    // page shows that there is none any more.
    type_into_vault_field(&mut setup, "vault-proof-master", MASTER);
    type_into_vault_field(&mut setup, "vault-delete-name-field", VAULT);
    press(&mut setup, "vault-delete-vault-yes");
    assert_eq!(setup.core.take().first(), Some(&delete(MASTER)));
    assert_eq!(vault_status(&mut setup), Some(VaultStatus::NotSetUp));
    assert_eq!(vault_view(&mut setup).map(|view| view.kept), Some(vec![]));
    assert_eq!(*setup.core.kept.borrow(), []);
    assert!(painted(&mut setup, "vault-done"));
    assert!(!painted(&mut setup, "vault-form-delete"));
}

/// "Kein Terminal-Inhalt in einer Datei oder Meldung" (`docs/SPEC.md`,
/// "Offenlegung"): what a pane shows reaches a client through `read_pane`
/// and through no other answer of the window, a refusal included.
#[gpui::test]
fn no_answer_to_a_client_but_read_pane_carries_what_a_pane_shows(cx: &mut TestAppContext) {
    const SHOWN: &str = "MIMIR-SHOWN-6c0f1e2d";
    let mut setup = open_two(cx);
    setup.event(Event::Output {
        pane: PaneId(1),
        bytes: format!("{SHOWN}\r\n").into_bytes(),
    });
    assert_eq!(setup.row(1, 0), SHOWN);
    // What the core reads of the pane for `read_pane`.
    *setup.core.content.borrow_mut() = SHOWN.to_owned();

    let read = carry(
        &mut setup,
        Tool::ReadPane {
            pane: 1,
            what: ReadWhat::Screen,
            lines: None,
            since: None,
        },
    );
    assert!(carried_text(&read).contains(SHOWN), "{read:?}");

    let listed = serde_json::to_string(&panes_for_the_gate(&mut setup)).unwrap();
    assert!(!listed.contains(SHOWN), "{listed}");
    for tool in [
        Tool::ReadAgent { pane: 1 },
        Tool::ReadInbox {},
        Tool::ListFolders {},
        Tool::ListProfiles {},
        Tool::ReadRecord {
            pane: 1,
            limit: None,
        },
        Tool::FocusPane { pane: 1 },
    ] {
        let name = format!("{tool:?}");
        let answer = carry(&mut setup, tool);
        let text = carried_text(&answer);
        assert!(!text.contains(SHOWN), "{name}: {text}");
    }
}

#[gpui::test]
fn the_gate_is_told_every_pane_and_what_a_client_may_know_of_it(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some("vim notes.txt".into()),
    });
    setup.cx.dispatch_action(MinimizePane);

    let panes = panes_for_the_gate(&mut setup);

    let host = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.sidebar().read(cx).overview().hosts[0]
            .host
            .clone()
    });
    assert_eq!(panes.len(), 3);
    assert_eq!(
        panes[0],
        PaneInfo {
            pane: 1,
            title: "vim notes.txt".into(),
            host: host.clone(),
            active: false,
            minimized: false,
            zoomed: false,
            name: None,
            agent: None,
            tmux: false,
            folder: None,
            simple_commands_unasked: false,
        }
    );
    assert!(panes[1].active, "pane 2 got the keyboard when 3 went");
    assert!(panes[2].minimized && !panes[2].active);
    assert_eq!(panes[2].pane, 3);
}

#[gpui::test]
fn the_window_arranges_panes_for_a_client(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);

    assert_eq!(
        carry(&mut setup, Tool::FocusPane { pane: 1 }),
        Ok(Carried::Changed(Change::Focused { pane: 1 }))
    );
    // Pointed at, not given the keyboard: pane 3 stays the user's
    // (`workspace_users_place.rs`).
    assert_eq!(setup.active(), Some(PaneId(3)));

    assert_eq!(
        carry(&mut setup, Tool::MinimizePane { pane: 2 }),
        Ok(Carried::Changed(Change::Minimized { pane: 2 }))
    );
    assert_eq!(setup.shape(), "[1 3]");
    // Doing it twice is no failure: the pane is as asked, and the window
    // says that nothing changed.
    assert_eq!(
        carry(&mut setup, Tool::MinimizePane { pane: 2 }),
        Ok(Carried::Changed(Change::Nothing {}))
    );

    // Pointing at a minimised pane brings it back.
    assert_eq!(
        carry(&mut setup, Tool::FocusPane { pane: 2 }),
        Ok(Carried::Changed(Change::Focused { pane: 2 }))
    );
    assert_eq!(setup.shape(), "[1 2 3]");
    assert_eq!(setup.active(), Some(PaneId(3)));

    assert_eq!(
        carry(&mut setup, Tool::MinimizePane { pane: 3 }),
        Ok(Carried::Changed(Change::Minimized { pane: 3 }))
    );
    assert_eq!(
        carry(&mut setup, Tool::RestorePane { pane: 3 }),
        Ok(Carried::Changed(Change::Restored { pane: 3 }))
    );
    assert_eq!(setup.shape(), "[1 2 3]");

    assert_eq!(
        carry(&mut setup, Tool::ZoomPane { pane: 1 }),
        Ok(Carried::Changed(Change::Zoomed { pane: 1, on: true }))
    );
    let zoomed = panes_for_the_gate(&mut setup);
    assert!(zoomed[0].zoomed && !zoomed[1].zoomed);
    assert_eq!(
        carry(&mut setup, Tool::ZoomPane { pane: 1 }),
        Ok(Carried::Changed(Change::Zoomed { pane: 1, on: false }))
    );
    assert!(!panes_for_the_gate(&mut setup)[0].zoomed);
    // Nothing of this reached a program.
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn a_pane_opened_for_a_client_is_reported_with_its_number(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    let tool = Tool::OpenPane {
        beside: Some(1),
        side: Some(Side::Below),
        name: None,
    };

    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.run_until_parked();
    setup.announce(3);

    assert_eq!(
        answer.try_recv().expect("answered"),
        Ok(Carried::Opened { pane: 3 })
    );
    assert_eq!(setup.shape(), "[{1 3} 2]");
    let asked = setup.core.take();
    assert!(
        matches!(asked.as_slice(), [Request::OpenPane { .. }]),
        "{asked:?}"
    );
}

#[gpui::test]
fn a_pane_opened_for_a_client_with_a_name_carries_it_before_the_client_hears_of_it(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    let tool = Tool::OpenPane {
        beside: Some(1),
        side: None,
        name: Some("logs".to_owned()),
    };

    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.run_until_parked();
    setup.announce(3);
    setup.cx.run_until_parked();

    assert_eq!(
        answer.try_recv().expect("answered"),
        Ok(Carried::Opened { pane: 3 })
    );
    assert_eq!(name_of(&mut setup, 3).as_deref(), Some("logs"));
    let told = panes_for_the_gate(&mut setup);
    let new = told.iter().find(|info| info.pane == 3).expect("listed");
    assert_eq!(new.name.as_deref(), Some("logs"));
    // The panes there were keep what they had.
    assert_eq!(name_of(&mut setup, 1), None);
}

#[gpui::test]
fn a_pane_is_named_for_a_client_and_an_empty_name_takes_it_away(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    assert_eq!(
        carry(
            &mut setup,
            Tool::NamePane {
                pane: 1,
                name: "build".into()
            }
        ),
        Ok(Carried::Changed(Change::Named { pane: 1 }))
    );
    assert_eq!(name_of(&mut setup, 1).as_deref(), Some("build"));
    let heading = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.pane_heading(PaneId(1)));
    assert!(heading.expect("a heading").contains("build"));
    let notice = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.notice().map(str::to_owned)
    });
    assert!(notice.expect("the user sees it").contains('1'));

    assert_eq!(
        carry(
            &mut setup,
            Tool::NamePane {
                pane: 1,
                name: String::new()
            }
        ),
        Ok(Carried::Changed(Change::Unnamed { pane: 1 }))
    );
    assert_eq!(name_of(&mut setup, 1), None);

    // A name the gate would not have let through is refused here too.
    let wrong = carry(
        &mut setup,
        Tool::NamePane {
            pane: 1,
            name: "a\u{200b}b".into(),
        },
    );
    assert!(
        matches!(&wrong, Err(refusal) if refusal.code == RefusalCode::Invalid),
        "{wrong:?}"
    );
    assert_eq!(name_of(&mut setup, 1), None);
    assert_eq!(setup.core.take(), [], "nothing reached a program");
}

/// Finding C9 of the council: a pane a client opened took its room from the
/// isolated pane with the keyboard, and stood beside it.
#[gpui::test]
fn a_pane_a_client_opens_does_not_stand_beside_the_isolated_one(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // Pane 2 has the keyboard; the user isolates it.
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [2]);

    let answer = carry(
        &mut setup,
        Tool::OpenPane {
            beside: None,
            side: None,
            name: None,
        },
    );
    let Ok(Carried::Opened { pane }) = answer else {
        panic!("not opened: {answer:?}");
    };
    setup.announce(pane);
    assert_eq!(setup.shape(), format!("[1 {pane} 2]"));
}

#[gpui::test]
fn a_pane_that_cannot_be_opened_for_a_client_is_an_answer(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.opening_fails.set(true);

    let answer = carry(
        &mut setup,
        Tool::OpenPane {
            beside: None,
            side: None,
            name: None,
        },
    );

    assert!(
        matches!(&answer, Err(refusal) if refusal.code == RefusalCode::Busy),
        "{answer:?}"
    );
}

#[gpui::test]
fn what_a_pane_shows_is_read_from_the_core_for_a_client(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.content.borrow_mut() = "$ ls\nCargo.toml".to_owned();

    let screen = carry(
        &mut setup,
        Tool::ReadPane {
            pane: 1,
            what: ReadWhat::Screen,
            lines: None,
            since: None,
        },
    );
    let all = carry(
        &mut setup,
        Tool::ReadPane {
            pane: 1,
            what: ReadWhat::Scrollback,
            lines: None,
            since: None,
        },
    );

    let content = Ok(Carried::Content {
        pane: 1,
        text: "$ ls\nCargo.toml".to_owned(),
        complete: true,
        marker: None,
        blanked: 0,
    });
    assert_eq!(screen, content);
    assert_eq!(all, content);
    assert_eq!(
        setup.core.take(),
        [
            Request::ReadPane {
                pane: PaneId(1),
                scope: ReadScope::Screen,
                lines: None,
                since: None,
            },
            Request::ReadPane {
                pane: PaneId(1),
                scope: ReadScope::All,
                lines: None,
                since: None,
            },
        ]
    );
    // A pane in which no command has finished has no last output to give.
    let last = carry(
        &mut setup,
        Tool::ReadPane {
            pane: 1,
            what: ReadWhat::LastOutput,
            lines: None,
            since: None,
        },
    );
    assert!(
        matches!(&last, Err(refusal) if refusal.code == RefusalCode::Busy),
        "{last:?}"
    );
}

#[gpui::test]
fn text_of_a_client_goes_in_without_enter_and_enter_is_its_own_step(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    let written = carry(
        &mut setup,
        Tool::WriteText {
            pane: 1,
            text: "cargo test".into(),
        },
    );
    assert_eq!(
        written,
        Ok(Carried::Changed(Change::TextWritten {
            pane: 1,
            bytes: 10,
            enter: false
        }))
    );
    assert_eq!(
        setup.core.take(),
        [Request::Paste {
            pane: PaneId(1),
            text: "cargo test".into(),
            confirmed: true,
        }]
    );
    // The window says that a client wrote, and where: never what.
    let notice = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.notice().map(str::to_owned)
    });
    let notice = notice.expect("the user sees it");
    assert!(
        notice.contains('1') && !notice.contains("cargo test"),
        "{notice}"
    );

    assert_eq!(
        carry(&mut setup, Tool::SendEnter { pane: 1 }),
        Ok(Carried::Changed(Change::Entered { pane: 1 }))
    );
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(1),
            bytes: b"\r".to_vec(),
        }]
    );

    // Text with keys in it (the gate has asked the user for it) is sent as
    // the keys it is.
    let keys = carry(
        &mut setup,
        Tool::WriteText {
            pane: 2,
            text: "q\u{3}".into(),
        },
    );
    assert_eq!(
        keys,
        Ok(Carried::Changed(Change::TextWritten {
            pane: 2,
            bytes: 2,
            enter: false
        }))
    );
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(2),
            bytes: b"q\x03".to_vec(),
        }]
    );

    // An Enter in it is told: a client that hears "without Enter" sends one
    // more, and that is an answer to whatever asks next.
    for text in ["y\r", "ls\n"] {
        let sent = carry(
            &mut setup,
            Tool::WriteText {
                pane: 2,
                text: text.into(),
            },
        );
        let bytes = u64::try_from(text.len()).unwrap();
        assert_eq!(
            sent,
            Ok(Carried::Changed(Change::TextWritten {
                pane: 2,
                bytes,
                enter: true
            }))
        );
    }
}

#[gpui::test]
fn a_key_of_a_client_sends_what_the_same_key_typed_sends(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let pane = setup.active().expect("a pane has the keyboard");

    for (key, typed) in [
        (NamedKey::Up, "up"),
        (NamedKey::Down, "down"),
        (NamedKey::Left, "left"),
        (NamedKey::Right, "right"),
        (NamedKey::Home, "home"),
        (NamedKey::End, "end"),
        (NamedKey::PageUp, "pageup"),
        (NamedKey::PageDown, "pagedown"),
        (NamedKey::Tab, "tab"),
        (NamedKey::ShiftTab, "shift-tab"),
        (NamedKey::Backspace, "backspace"),
        (NamedKey::Delete, "delete"),
        (NamedKey::Escape, "escape"),
        (NamedKey::CtrlC, "ctrl-c"),
        (NamedKey::CtrlD, "ctrl-d"),
    ] {
        let sent = bytes_of_key(&mut setup, pane, key);
        let typed = bytes_of_typed(&mut setup, pane, typed);
        assert_eq!(sent, typed, "{key:?}");
    }

    // The bytes themselves, for the keys the dialogs of a program need.
    assert_eq!(bytes_of_key(&mut setup, pane, NamedKey::Down), b"\x1b[B");
    assert_eq!(
        bytes_of_key(&mut setup, pane, NamedKey::ShiftTab),
        b"\x1b[Z"
    );
    assert_eq!(bytes_of_key(&mut setup, pane, NamedKey::CtrlC), b"\x03");
    assert_eq!(bytes_of_key(&mut setup, pane, NamedKey::Backspace), b"\x7f");
}

#[gpui::test]
fn a_key_of_a_client_follows_the_mode_the_terminal_is_in(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let pane = setup.active().expect("a pane has the keyboard");

    assert_eq!(bytes_of_key(&mut setup, pane, NamedKey::Down), b"\x1b[B");

    // The program asks for the other form of the cursor keys.
    setup.event(Event::Output {
        pane,
        bytes: b"\x1b[?1h".to_vec(),
    });
    assert_eq!(bytes_of_key(&mut setup, pane, NamedKey::Down), b"\x1bOB");
    let typed = bytes_of_typed(&mut setup, pane, "down");
    assert_eq!(typed, b"\x1bOB");
    // Keys that the mode does not change stay as they are.
    assert_eq!(
        bytes_of_key(&mut setup, pane, NamedKey::ShiftTab),
        b"\x1b[Z"
    );
    assert_eq!(
        bytes_of_key(&mut setup, pane, NamedKey::PageDown),
        b"\x1b[6~"
    );

    // And back.
    setup.event(Event::Output {
        pane,
        bytes: b"\x1b[?1l".to_vec(),
    });
    assert_eq!(bytes_of_key(&mut setup, pane, NamedKey::Down), b"\x1b[B");
}

#[gpui::test]
fn the_window_says_that_a_client_sent_a_key_and_which(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    carry(
        &mut setup,
        Tool::SendKey {
            pane: 1,
            key: NamedKey::PageUp,
        },
    )
    .expect("carried out");

    let notice = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.notice().map(str::to_owned)
    });
    let notice = notice.expect("the user sees it");
    assert!(
        notice.contains('1') && notice.contains("page_up"),
        "{notice}"
    );
}

#[gpui::test]
fn a_pane_is_closed_for_a_client_by_the_core(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    assert_eq!(
        carry(&mut setup, Tool::ClosePane { pane: 1 }),
        Ok(Carried::Changed(Change::Closed { pane: 1 }))
    );

    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(1) }]);
}

#[gpui::test]
fn a_call_of_the_highest_level_is_asked_in_the_window_and_waits_for_the_user(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);

    let mut verdict = ask_the_user(&mut setup, 1, Tool::SendEnter { pane: 1 });

    // The question says who wants what where, and nothing is decided yet.
    let asked = question(&mut setup).expect("the window asks");
    assert!(asked.contains("claude-code"), "{asked}");
    assert!(asked.contains("Enter"), "{asked}");
    assert!(asked.contains('1'), "{asked}");
    assert!(setup.cx.debug_bounds("ai-question").is_some());
    assert_eq!(answered(&mut verdict), None);
    assert_eq!(setup.core.take(), [], "nothing was sent to a program");

    let_the_question_be_read(&mut setup);
    press(&mut setup, "ai-question-allow");

    assert_eq!(answered(&mut verdict), Some(true));
    assert_eq!(question(&mut setup), None);
    assert!(setup.cx.debug_bounds("ai-question").is_none());
    // The window only answers; carrying out is the gate's next step.
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn keys_a_client_wants_to_send_are_shown_as_what_they_are(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let tool = Tool::WriteText {
        pane: 1,
        text: "rm -rf build\n\u{3}\u{1b}[A".into(),
    };

    let _verdict = ask_the_user(&mut setup, 1, tool);

    let asked = question(&mut setup).expect("the window asks");
    // The words are there to be read, and every key in them is named: no
    // line break and no escape sequence reaches the screen as itself.
    assert!(asked.contains("rm -rf build"), "{asked:?}");
    assert!(asked.contains("⏎"), "{asked:?}");
    assert!(asked.contains("^C"), "{asked:?}");
    assert!(asked.contains("^["), "{asked:?}");
    assert!(!asked.chars().any(char::is_control), "{asked:?}");
}

#[gpui::test]
fn a_client_that_connects_gets_the_pane_and_the_user_sees_that_it_did(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    let tool = Tool::ConnectProfile {
        profile: build_box().id,
        name: None,
    };

    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.run_until_parked();

    // The pane is asked for as if the user had chosen the profile ...
    assert_eq!(
        setup.core.take(),
        [Request::OpenSshPane {
            profile: build_box().id,
            session: None,
            columns: 80,
            rows: 24,
            for_client: true,
            isolated: false,
        }]
    );
    setup.announce(3);
    // ... and the client is told its number.
    assert_eq!(
        answer.try_recv().expect("answered"),
        Ok(Carried::Opened { pane: 3 })
    );
    // The window says that a client did this, and where.
    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("Build box"), "{notice}");
    assert!(!says_a_failure(&mut setup));
}

#[gpui::test]
fn a_client_cannot_connect_to_a_profile_that_is_not_there(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);

    let carried = carry(
        &mut setup,
        Tool::ConnectProfile {
            profile: "000000000000000000000000000000ff".to_owned(),
            name: None,
        },
    );

    assert_eq!(
        carried.map_err(|refusal| refusal.code),
        Err(RefusalCode::Invalid)
    );
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn a_pane_a_client_opens_on_a_host_with_a_name_carries_it_before_the_client_hears_of_it(
    cx: &mut TestAppContext,
) {
    let mut setup = with_two_profiles(cx);
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    let tool = Tool::ConnectProfile {
        profile: build_box().id,
        name: Some("prod-db".to_owned()),
    };

    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.run_until_parked();
    // The pane is asked for as without a name: the name is the window's.
    assert_eq!(
        setup.core.take(),
        [Request::OpenSshPane {
            profile: build_box().id,
            session: None,
            columns: 80,
            rows: 24,
            for_client: true,
            isolated: false,
        }]
    );
    setup.announce(3);
    setup.cx.run_until_parked();

    assert_eq!(
        answer.try_recv().expect("answered"),
        Ok(Carried::Opened { pane: 3 })
    );
    assert_eq!(name_of(&mut setup, 3).as_deref(), Some("prod-db"));
    let told = panes_for_the_gate(&mut setup);
    let new = told.iter().find(|info| info.pane == 3).expect("listed");
    assert_eq!(new.name.as_deref(), Some("prod-db"));
    // The panes there were keep what they had.
    assert_eq!(name_of(&mut setup, 1), None);
}

#[gpui::test]
fn a_client_is_told_the_sessions_without_a_pane_and_no_other(cx: &mut TestAppContext) {
    let mut setup = with_a_session_without_a_pane(cx);

    let carried = carry(
        &mut setup,
        Tool::ListHostSessions {
            profile: build_box().id,
        },
    );

    // The one a pane shows is that pane's: it is reached as a pane, if at
    // all, and not listed here.
    assert_eq!(
        carried,
        Ok(Carried::HostSessions {
            connected: true,
            sessions: vec![WITHOUT_PANE.to_owned()],
        })
    );
    // A profile that is not there has no sessions to speak of.
    let nobody = carry(
        &mut setup,
        Tool::ListHostSessions {
            profile: "000000000000000000000000000000ff".to_owned(),
        },
    );
    assert_eq!(
        nobody.map_err(|refusal| refusal.code),
        Err(RefusalCode::Invalid)
    );
}

#[gpui::test]
fn a_client_opens_a_pane_for_a_session_without_one_and_the_user_sees_it(cx: &mut TestAppContext) {
    let mut setup = with_a_session_without_a_pane(cx);
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    let tool = Tool::OpenHostSession {
        profile: build_box().id,
        session: WITHOUT_PANE.to_owned(),
        name: None,
    };

    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.run_until_parked();

    assert_eq!(
        setup.core.take(),
        [Request::OpenSshPane {
            profile: build_box().id,
            session: Some(WITHOUT_PANE.to_owned()),
            columns: 80,
            rows: 24,
            for_client: true,
            isolated: false,
        }]
    );
    setup.announce(4);
    assert_eq!(
        answer.try_recv().expect("answered"),
        Ok(Carried::Opened { pane: 4 })
    );
    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains(WITHOUT_PANE), "{notice}");
    assert!(!says_a_failure(&mut setup));
}

#[gpui::test]
fn a_pane_a_client_opens_for_a_session_with_a_name_carries_it(cx: &mut TestAppContext) {
    let mut setup = with_a_session_without_a_pane(cx);
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    let tool = Tool::OpenHostSession {
        profile: build_box().id,
        session: WITHOUT_PANE.to_owned(),
        name: Some("nightly".to_owned()),
    };

    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.run_until_parked();
    assert_eq!(
        setup.core.take(),
        [Request::OpenSshPane {
            profile: build_box().id,
            session: Some(WITHOUT_PANE.to_owned()),
            columns: 80,
            rows: 24,
            for_client: true,
            isolated: false,
        }]
    );
    setup.announce(4);
    setup.cx.run_until_parked();

    assert_eq!(
        answer.try_recv().expect("answered"),
        Ok(Carried::Opened { pane: 4 })
    );
    assert_eq!(name_of(&mut setup, 4).as_deref(), Some("nightly"));
}

#[gpui::test]
fn a_client_ends_a_session_without_a_pane_and_the_user_sees_it(cx: &mut TestAppContext) {
    let mut setup = with_a_session_without_a_pane(cx);

    let carried = carry(
        &mut setup,
        Tool::EndHostSession {
            profile: build_box().id,
            session: WITHOUT_PANE.to_owned(),
        },
    );

    assert_eq!(carried, Ok(Carried::Changed(Change::SessionEnded {})));
    assert_eq!(
        setup.core.take(),
        [Request::EndHostSession {
            profile: build_box().id,
            session: WITHOUT_PANE.to_owned(),
        }]
    );
    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains(WITHOUT_PANE), "{notice}");
}

#[gpui::test]
fn a_client_cannot_reach_the_session_of_a_pane_through_the_tools_for_sessions(
    cx: &mut TestAppContext,
) {
    let mut setup = with_a_session_without_a_pane(cx);
    // The pane that shows the session is isolated: no client is to reach
    // it, and so not its session either. (The same holds for a pane that
    // is not isolated: it is reached as a pane, with the rules of panes.)
    setup.cx.dispatch_action(ToggleIsolation);
    setup.core.take();

    for end in [false, true] {
        let (profile, session) = (build_box().id, SESSION_ON_HOST.to_owned());
        let tool = if end {
            Tool::EndHostSession { profile, session }
        } else {
            Tool::OpenHostSession {
                profile,
                session,
                name: None,
            }
        };
        let carried = carry(&mut setup, tool);
        assert_eq!(
            carried.map_err(|refusal| refusal.code),
            Err(RefusalCode::Invalid),
            "end: {end}"
        );
    }
    // Nothing was asked of the core: the session of the pane runs on.
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn the_sidebar_shows_the_tool_an_agent_runs_and_its_duration_moves_with_the_clock(
    cx: &mut TestAppContext,
) {
    use mimir_proto::RunningTool;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    let wall_ms = || {
        let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        u64::try_from(since_epoch.as_millis()).unwrap()
    };
    let running = |pane: u64, state: AgentState, call: &RunningTool| PaneAgent {
        running: Some(call.clone()),
        ..pane_agent(pane, AgentKind::ClaudeCode, state)
    };
    let mut setup = open_three(cx);
    // The call was written twelve and a half seconds ago, by the clock of
    // its host.
    let bash = RunningTool {
        name: "Bash".to_owned(),
        since_ms: Some(wall_ms() - 12_500),
    };
    *setup.core.states.borrow_mut() = vec![
        running(1, AgentState::Working, &bash),
        // It waits: a call the core named all the same is not shown.
        running(2, AgentState::Waiting, &bash),
        // It works, and no tool runs.
        pane_agent(3, AgentKind::ClaudeCode, AgentState::Working),
    ];
    a_round(&mut setup);
    let bash_for = |seconds: u64| Some(("Bash".to_owned(), Some(seconds)));
    assert_eq!(tool_in_sidebar(&mut setup, 1), bash_for(12));
    assert_eq!(tool_in_sidebar(&mut setup, 2), None);
    assert_eq!(tool_in_sidebar(&mut setup, 3), None);

    // A minute passes and the core names the same call: the duration has
    // moved by the clock of the window.
    setup
        .cx
        .executor()
        .advance_clock(std::time::Duration::from_secs(60));
    setup.cx.run_until_parked();
    assert_eq!(tool_in_sidebar(&mut setup, 1), bash_for(72));
    // A second more, with no answer of the core in between.
    setup
        .cx
        .executor()
        .advance_clock(std::time::Duration::from_secs(1));
    setup.cx.run_until_parked();
    assert_eq!(tool_in_sidebar(&mut setup, 1), bash_for(73));
    assert_eq!(
        mimir_ui::sidebar::format_duration(Duration::from_secs(73)),
        "1 min 13 s"
    );

    // The next call has no time that can be read: its name alone.
    let edit = RunningTool {
        name: "Edit".to_owned(),
        since_ms: None,
    };
    *setup.core.states.borrow_mut() = vec![running(1, AgentState::Working, &edit)];
    a_round(&mut setup);
    assert_eq!(
        tool_in_sidebar(&mut setup, 1),
        Some(("Edit".to_owned(), None))
    );

    // The agent is done: nothing runs.
    *setup.core.states.borrow_mut() = vec![running(1, AgentState::Done, &edit)];
    a_round(&mut setup);
    assert_eq!(tool_in_sidebar(&mut setup, 1), None);

    // An isolated pane shows it as any other: the sidebar is the user's own
    // view, and the name of a tool says no more than the state.
    setup.cx.dispatch_action(ToggleIsolation);
    let shut_off = isolated(&mut setup)[0];
    *setup.core.states.borrow_mut() = vec![running(shut_off, AgentState::Working, &bash)];
    a_round(&mut setup);
    assert_eq!(
        tool_in_sidebar(&mut setup, shut_off).map(|(name, _)| name),
        Some("Bash".to_owned())
    );
}

#[gpui::test]
fn a_client_is_told_which_agent_runs_in_a_pane_and_where_it_works(cx: &mut TestAppContext) {
    // Panes 1 and 2; the agent runs in pane 1, the keyboard is in pane 2.
    let mut setup = open_two(cx);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(100, "The fix is in."));

    let carried = carry(&mut setup, Tool::ReadAgent { pane: 1 });

    assert_eq!(
        carried,
        Ok(Carried::Agent {
            pane: 1,
            known: true,
            agent: Some(AgentInfo {
                kind: AgentKind::ClaudeCode,
                directory: Some("/home/u/proj".to_owned()),
            }),
        })
    );
    // The core was asked about that pane and no other.
    assert_eq!(
        setup.core.take(),
        [Request::Agent {
            pane: PaneId(1),
            known: None,
        }]
    );
}

#[gpui::test]
fn a_question_of_a_client_about_an_agent_leaves_the_agent_panel_as_it_is(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(100, "The fix is in."));
    // The panel shows the session, and from now on it asks only for what
    // is new.
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    let shown = panel_content(&mut setup).expect("the panel shows the agent");
    setup.core.take();

    let agent = told_agent(&mut setup, 1);

    // The client's question is one of its own, beside the panel's.
    assert_eq!(agent.kind, AgentKind::ClaudeCode);
    assert_eq!(agent_questions(&setup.core.take()), [(1, None)]);
    // The panel shows what it showed and asks on as before: a client
    // reads beside it, not through it.
    assert_eq!(panel_content(&mut setup), Some(shown));
    a_while(&mut setup);
    assert_eq!(agent_questions(&setup.core.take()), [(1, Some(100))]);
}

#[gpui::test]
fn nothing_out_of_the_session_of_an_agent_reaches_a_client(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    // What the core reports for the agent panel: Claude Code in a
    // directory, with a session in which the user typed, the agent called
    // a tool and answered, and now waits for the user.
    setup.core.agents.borrow_mut().insert(
        1,
        AgentReport {
            kind: AgentKind::ClaudeCode,
            directory: Some("/home/u/proj".to_owned()),
            session: Some(AgentSession {
                stamp: AgentStamp {
                    file: SESSION_FILE.to_owned(),
                    size: 4711,
                    modified_ms: 4712,
                },
                state: AgentState::Waiting,
                turns: vec![
                    AgentTurn {
                        from_user: true,
                        time_ms: Some(4713),
                        parts: vec![AgentPart::Text {
                            text: Said::new(TYPED_TO_THE_AGENT.to_owned()),
                        }],
                    },
                    AgentTurn {
                        from_user: false,
                        time_ms: Some(4714),
                        parts: vec![
                            AgentPart::Tool {
                                name: TOOL_OF_THE_AGENT.to_owned(),
                                on: Said::new(TARGET_OF_THE_TOOL.to_owned()),
                            },
                            AgentPart::Text {
                                text: Said::new(ANSWERED_BY_THE_AGENT.to_owned()),
                            },
                        ],
                    },
                ],
                damaged: 4715,
            }),
        },
    );

    // 1. The answer of the tool, as the window gives it to the gate: which
    // agent it is and where it works, and no third thing.
    let carried = carry(&mut setup, Tool::ReadAgent { pane: 1 });
    assert_eq!(
        carried,
        Ok(Carried::Agent {
            pane: 1,
            known: true,
            agent: Some(AgentInfo {
                kind: AgentKind::ClaudeCode,
                directory: Some("/home/u/proj".to_owned()),
            }),
        })
    );
    nothing_of_the_session("the answer of the tool", &format!("{carried:?}"));

    // The rest of the way: the gate with its log, in front of what the
    // window said, and `mimir mcp` in front of the gate.
    let log = Arc::new(Entries::default());
    let window = Arc::new(WindowSaid {
        panes: panes_for_the_gate(&mut setup),
        carried,
    });
    let gate = Arc::new(Gate::with_clock(window, log.clone(), || 1_000));
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels::default(),
    });
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("a runtime for the gate");
    let runtime = Rc::new(runtime);
    let lines = Rc::new(RefCell::new(Vec::new()));
    let call = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": "read_agent",
            "arguments": {"pane": 1},
            "_meta": {
                "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientCapabilities": {},
            },
        },
    });
    let mut input = call.to_string().into_bytes();
    input.push(b'\n');
    let mut output = Vec::new();
    serve(std::io::Cursor::new(input), &mut output, || {
        Ok(ToTheGate {
            gate: gate.clone(),
            runtime: runtime.clone(),
            client: None,
            lines: lines.clone(),
        })
    })
    .expect("the adapter ends when its input ends");

    // 2. The message on the wire: exactly this line.
    assert_eq!(
        *lines.borrow(),
        [concat!(
            r#"{"type":"agent","id":1,"pane":1,"known":true,"#,
            r#""agent":{"kind":"claude_code","directory":"/home/u/proj"}}"#
        )]
    );
    nothing_of_the_session("the message on the wire", &lines.borrow().join("\n"));

    // 3. What `mimir mcp` hands to the agent that called: the same two
    // things, as structure and as text.
    let result = String::from_utf8(output).expect("the output is text");
    let answer: serde_json::Value = serde_json::from_str(&result).expect("one answer");
    assert_eq!(answer["result"]["isError"], false, "{result}");
    assert_eq!(
        answer["result"]["structuredContent"]["agent"],
        serde_json::json!({"kind": "claude_code", "directory": "/home/u/proj"})
    );
    nothing_of_the_session("the result of mimir mcp", &result);

    // 4. The audit log: the tool, the pane and what became of the call.
    let entries = log.0.lock().unwrap().clone();
    let recorded: Vec<_> = entries
        .iter()
        .filter(|entry| entry.tool == "read_agent")
        .map(|entry| {
            (
                entry.level,
                entry.pane,
                entry.profile.clone(),
                entry.outcome,
            )
        })
        .collect();
    assert_eq!(
        recorded,
        [
            (Some(1), Some(1), None, AuditOutcome::Allowed),
            (Some(1), Some(1), None, AuditOutcome::Done),
        ]
    );
    nothing_of_the_session("the audit log", &format!("{entries:?}"));
}

#[gpui::test]
fn a_client_is_told_who_waits_in_the_order_of_the_inbox_and_nothing_more(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    // Waiting proven by the hooks of panes on this machine: only such a
    // waiting is told to a client (owner's decision D11).
    *setup.core.states.borrow_mut() = vec![hooked(waiting_in(3, Some("/home/u/a")))];
    a_round(&mut setup);
    *setup.core.states.borrow_mut() = vec![
        hooked(waiting_in(1, Some("/home/u/b"))),
        hooked(waiting_in(3, Some("/home/u/a"))),
        pane_agent(2, AgentKind::OpenCode, AgentState::Working),
    ];
    a_round(&mut setup);
    let host = this_machine(&mut setup);
    setup.core.take();

    let answer = carry(&mut setup, Tool::ReadInbox {});

    // Pane 3 has waited longer than pane 1. The agent that works is not
    // in it.
    assert_eq!(
        answer,
        Ok(Carried::Inbox(vec![
            WaitingInfo {
                pane: 3,
                agent: AgentKind::ClaudeCode,
                host: host.clone(),
            },
            WaitingInfo {
                pane: 1,
                agent: AgentKind::ClaudeCode,
                host,
            },
        ]))
    );
    // Reading who waits shows nothing and asks the core nothing.
    assert!(!inbox_shown(&mut setup));
    assert_eq!(setup.core.take(), []);
}

/// A waiting that no hooks prove is told to no client, whether there are
/// isolated panes or not (owner's decision D11 with finding G11): told
/// only where an isolated agent could not be behind it, its absence would
/// say where one works.
#[gpui::test]
fn a_waiting_not_proven_by_hooks_is_told_to_no_client_with_or_without_isolated_panes(
    cx: &mut TestAppContext,
) {
    let mut setup = open_three(cx);
    // Without an isolated pane: a waiting read from session files is told
    // to nobody, wherever its agent works; one proven by hooks is told.
    *setup.core.states.borrow_mut() = vec![
        waiting_in(1, None),
        waiting_in(2, Some("/home/u/other")),
        hooked(waiting_in(3, Some("/home/u/my-proj"))),
    ];
    a_round(&mut setup);
    assert_eq!(isolated(&mut setup), Vec::<u64>::new());
    assert_eq!(waiting_for_a_client(&mut setup), [3]);

    // Pane 3 has the keyboard; the user isolates it. Its agent works where
    // Claude Code keeps the sessions of pane 1 as well ("my.proj" and
    // "my-proj" share a place): the answer for panes 1 and 2 is the same
    // as before, so it tells nothing of where the isolated agent works.
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [3]);
    *setup.core.states.borrow_mut() = vec![
        waiting_in(1, Some("/home/u/my.proj")),
        waiting_in(2, Some("/home/u/other")),
        working_in(3, Some("/home/u/my-proj")),
    ];
    a_round(&mut setup);
    assert_eq!(waiting_for_a_client(&mut setup), Vec::<u64>::new());

    // Proven by hooks: told, wherever the agent works and whatever works
    // in the isolated pane.
    *setup.core.states.borrow_mut() = vec![
        hooked(waiting_in(1, Some("/home/u/my.proj"))),
        hooked(waiting_in(2, None)),
        hooked(working_in(3, Some("/home/u/my-proj"))),
    ];
    a_round(&mut setup);
    assert_eq!(waiting_for_a_client(&mut setup), [1, 2]);

    // An isolated pane that waits is not told itself.
    *setup.core.states.borrow_mut() = vec![
        hooked(waiting_in(1, Some("/home/u/a"))),
        hooked(waiting_in(3, Some("/home/u/b"))),
    ];
    a_round(&mut setup);
    assert_eq!(waiting_for_a_client(&mut setup), [1]);
    // The user still sees everyone in the inbox.
    let listed = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.inbox().read(cx).entries().len()
    });
    assert_eq!(listed, 2);
}

#[gpui::test]
fn hooks_of_a_pane_on_an_ssh_host_do_not_prove_its_state_to_a_client(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // Pane 2 has the keyboard; the user isolates it, then opens pane 3 on
    // a host.
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [2]);
    connect_to_build_box(&mut setup);
    *setup.core.states.borrow_mut() = vec![
        PaneAgent {
            from_hooks: true,
            ..waiting_in(1, None)
        },
        working_in(2, Some("/home/u/a")),
        PaneAgent {
            from_hooks: true,
            ..waiting_in(3, None)
        },
    ];
    a_round(&mut setup);

    let told = agents_for_the_gate(&mut setup);
    let states: Vec<(u64, Option<AgentState>)> = told
        .iter()
        .map(|(pane, agent)| (*pane, told_state(agent)))
        .collect();

    // Hooks from the host could come from any process there: they count
    // as a session file, and a directory that is not known could be the
    // isolated agent's. The hooks of pane 1, on this machine, are proven.
    assert!(
        states.contains(&(1, Some(AgentState::Waiting))),
        "{states:?}"
    );
    assert!(
        states.contains(&(3, Some(AgentState::Unknown))),
        "{states:?}"
    );
    assert!(states.contains(&(2, None)), "{states:?}");
    assert_eq!(waiting_for_a_client(&mut setup), [1]);
}

#[gpui::test]
fn the_inbox_is_shown_for_a_client_and_the_keyboard_stays_where_it_is(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.states.borrow_mut() = vec![waiting_in(1, Some("/home/u/a"))];
    a_round(&mut setup);

    assert_eq!(
        carry(&mut setup, Tool::ShowInbox {}),
        Ok(Carried::Changed(Change::InboxShown {}))
    );

    assert!(inbox_shown(&mut setup));
    assert!(setup.cx.debug_bounds("inbox").is_some());
    assert!(!inbox_has_keyboard(&mut setup));
    // The pane that had the keyboard has it still.
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert!(setup.core.take().contains(&input(2, b"x")));

    // Again: nothing changes.
    assert_eq!(
        carry(&mut setup, Tool::ShowInbox {}),
        Ok(Carried::Changed(Change::Nothing {}))
    );
    assert!(inbox_shown(&mut setup));
    assert!(!inbox_has_keyboard(&mut setup));
    setup.core.take();
    setup.cx.simulate_keystrokes("y");
    assert!(setup.core.take().contains(&input(2, b"y")));
}

#[gpui::test]
fn the_inbox_shown_for_a_client_leaves_a_page_where_it_is(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.simulate_keystrokes("ctrl-,");
    assert!(settings_shown(&mut setup));

    assert_eq!(
        carry(&mut setup, Tool::ShowInbox {}),
        Ok(Carried::Changed(Change::InboxShown {}))
    );

    // The page stays, with the keyboard; the inbox waits behind it.
    assert!(settings_shown(&mut setup));
    assert!(setup.cx.debug_bounds("inbox").is_none());
    assert!(!inbox_has_keyboard(&mut setup));

    setup.cx.simulate_keystrokes("escape");
    assert!(!settings_shown(&mut setup));
    assert!(setup.cx.debug_bounds("inbox").is_some());
    assert!(!inbox_has_keyboard(&mut setup));
}

#[gpui::test]
fn hiding_the_agent_panel_for_a_client_leaves_the_keyboard_with_nobody(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    // Nothing is out: nothing changes.
    assert_eq!(
        carry(&mut setup, Tool::HideAgentPanel {}),
        Ok(Carried::Changed(Change::Nothing {}))
    );
    assert!(!panel_shown(&mut setup));

    bring_panel_out(&mut setup);
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    assert!(panel_has_keyboard(&mut setup));

    assert_eq!(
        carry(&mut setup, Tool::HideAgentPanel {}),
        Ok(Carried::Changed(Change::AgentPanelHidden {}))
    );

    assert!(!panel_shown(&mut setup));
    assert!(!panel_has_keyboard(&mut setup));
    // What the user was typing for the panel reaches no pane: the client
    // took the panel away, and does not choose who types next
    // (`workspace_users_place.rs`).
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert!(!typed_into_a_pane(&setup.core.take()));

    // The inbox in the place of the panel goes the same way.
    assert_eq!(
        carry(&mut setup, Tool::ShowInbox {}),
        Ok(Carried::Changed(Change::InboxShown {}))
    );
    assert!(inbox_shown(&mut setup));
    assert_eq!(
        carry(&mut setup, Tool::HideAgentPanel {}),
        Ok(Carried::Changed(Change::AgentPanelHidden {}))
    );
    assert!(!inbox_shown(&mut setup));
    assert!(!panel_shown(&mut setup));
    assert!(setup.cx.debug_bounds("inbox").is_none());
}

#[gpui::test]
fn a_pane_closed_by_a_client_is_not_asked_about_in_the_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.shell_waits.set(Some(Some(false)));

    // The user has confirmed it at the gate already.
    assert_eq!(
        carry(&mut setup, Tool::ClosePane { pane: 1 }),
        Ok(Carried::Changed(Change::Closed { pane: 1 }))
    );

    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(1) }]);
    assert_eq!(close_choice_of(&mut setup, 1), None);
}

#[gpui::test]
fn a_client_lets_a_pane_in_a_session_go_and_no_other(cx: &mut TestAppContext) {
    let mut setup = open_in_session(cx);
    setup.split_right(2);

    assert_eq!(
        carry(&mut setup, Tool::DetachPane { pane: 1 }),
        Ok(Carried::Changed(Change::Detached { pane: 1 }))
    );
    assert_eq!(setup.core.take(), [Request::DetachPane { pane: PaneId(1) }]);
    // The user sees that a client did this.
    let note = notice_of(&mut setup).expect("the user is told");
    assert!(note.contains('1'), "{note}");

    // Pane 2 is in a session too, but isolated: refused like a pane that
    // is not there, and nothing is sent.
    setup.cx.dispatch_action(ToggleIsolation);
    let isolated = carry(&mut setup, Tool::DetachPane { pane: 2 });
    let missing = carry(&mut setup, Tool::DetachPane { pane: 404 });
    assert!(refused_as_unknown(&isolated), "{isolated:?}");
    assert_eq!(isolated, missing);
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn a_client_cannot_let_go_a_pane_without_a_session(cx: &mut TestAppContext) {
    let mut setup = open(cx);

    let answer = carry(&mut setup, Tool::DetachPane { pane: 1 });

    assert!(
        matches!(&answer, Err(refusal) if refusal.code == RefusalCode::Invalid),
        "{answer:?}"
    );
    assert_eq!(setup.core.take(), []);
    assert_eq!(setup.shape(), "1");
}

#[gpui::test]
fn a_client_lists_no_isolated_pane_in_a_folder_and_cannot_move_one(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_folders(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    setup.split_right(2);
    let folder = setup.workspace.update(setup.cx, |workspace, cx| {
        let folder = workspace
            .create_folder("mimir", Some(PaneId(1)), cx)
            .expect("made");
        workspace.put_in_folder(PaneId(2), Some(folder.clone()), cx);
        folder
    });
    // Pane 2 has the keyboard: it is isolated.
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [2]);

    match carry(&mut setup, Tool::ListFolders {}) {
        Ok(Carried::Folders(folders)) => {
            assert_eq!(folders.len(), 1);
            assert_eq!(folders[0].folder, folder);
            assert_eq!(folders[0].name, "mimir");
            assert_eq!(folders[0].panes, [1]);
        }
        other => panic!("{other:?}"),
    }
    // Moving the isolated pane is refused as for a pane that is not there.
    let isolated_one = carry(
        &mut setup,
        Tool::MoveToFolder {
            pane: 2,
            folder: None,
        },
    );
    let missing = carry(
        &mut setup,
        Tool::MoveToFolder {
            pane: 404,
            folder: None,
        },
    );
    assert!(refused_as_unknown(&isolated_one));
    assert_eq!(isolated_one, missing);
    // It is still in its folder.
    let still = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.pane_folder(PaneId(2)).map(str::to_owned)
    });
    assert_eq!(still, Some(folder.clone()));

    // A pane a client may reach goes out and in; removing the folder by a
    // client closes nothing.
    assert_eq!(
        carry(
            &mut setup,
            Tool::MoveToFolder {
                pane: 1,
                folder: None
            }
        ),
        Ok(Carried::Changed(Change::TakenOutOfFolder { pane: 1 }))
    );
    setup.core.take();
    // The folder still holds the isolated pane: not a client's to remove
    // (finding L7 of the audit of 24 December 2026; until then it was
    // removed, `workspace_isolated_sideways.rs`). A folder with only a
    // pane the client may reach is.
    let held = carry(
        &mut setup,
        Tool::RemoveFolder {
            folder: folder.clone(),
        },
    );
    assert!(held.is_err(), "{held:?}");
    let folder = setup.workspace.update(setup.cx, |workspace, cx| {
        workspace
            .create_folder("free", Some(PaneId(1)), cx)
            .expect("made")
    });
    let removed = carry(
        &mut setup,
        Tool::RemoveFolder {
            folder: folder.clone(),
        },
    );
    assert_eq!(
        removed,
        Ok(Carried::Changed(Change::FolderRemoved { folder }))
    );
    assert_eq!(setup.shape(), "[1 2]");
    assert!(!setup
        .core
        .take()
        .iter()
        .any(|request| matches!(request, Request::ClosePane { .. })));
    // A folder made by a client returns its id; an empty name makes none.
    match carry(&mut setup, Tool::CreateFolder { name: "ops".into() }) {
        Ok(Carried::FolderCreated { folder }) => {
            assert_eq!(folder_id(&mut setup, "ops"), folder)
        }
        other => panic!("{other:?}"),
    }
    assert!(carry(
        &mut setup,
        Tool::CreateFolder {
            name: String::new()
        }
    )
    .is_err());
}

#[gpui::test]
fn the_overview_is_shown_for_a_client_and_the_keyboard_stays_where_it_is(cx: &mut TestAppContext) {
    use mimir_ui::overview_page::OverviewView;
    let mut setup = open_two(cx);
    *setup.core.states.borrow_mut() = vec![waiting_in(1, Some("/home/u/a"))];
    a_round(&mut setup);

    assert_eq!(
        carry(&mut setup, Tool::ShowTerminalOverview {}),
        Ok(Carried::Changed(Change::TerminalOverviewShown {}))
    );

    // The page is there, in the view asked for, with a row for each pane;
    // the keyboard is not in it, and the pane that had it is the active
    // one still.
    assert_eq!(overview_view(&mut setup), Some(OverviewView::Terminals));
    assert!(setup.cx.debug_bounds("overview-page").is_some());
    assert!(setup.cx.debug_bounds("overview-row-1").is_some());
    assert!(setup.cx.debug_bounds("overview-row-2").is_some());
    assert!(!overview_has_keyboard(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(2)));

    // The other tool changes the view, and nothing else.
    assert_eq!(
        carry(&mut setup, Tool::ShowAgentOverview {}),
        Ok(Carried::Changed(Change::AgentOverviewShown {}))
    );
    assert_eq!(overview_view(&mut setup), Some(OverviewView::Agents));
    assert!(!overview_has_keyboard(&mut setup));
    let agents = overview_page(&mut setup)
        .expect("shown")
        .read_with(setup.cx, |page, _| page.rows().agents.len());
    assert_eq!(agents, 1);

    // Escape takes the user back to the panes, as from any page.
    setup.cx.simulate_keystrokes("escape");
    assert!(overview_page(&mut setup).is_none());
    assert_eq!(setup.active(), Some(PaneId(2)));
}

#[gpui::test]
fn the_overview_shown_for_a_client_leaves_a_page_where_it_is(cx: &mut TestAppContext) {
    use mimir_ui::overview_page::OverviewView;
    let mut setup = open_two(cx);
    setup.cx.simulate_keystrokes("ctrl-,");
    assert!(settings_shown(&mut setup));

    assert_eq!(
        carry(&mut setup, Tool::ShowAgentOverview {}),
        Ok(Carried::Changed(Change::AgentOverviewShown {}))
    );

    // The page stays, with the keyboard; the overview waits behind it.
    assert!(settings_shown(&mut setup));
    assert!(overview_page(&mut setup).is_none());

    setup.cx.simulate_keystrokes("escape");
    assert!(!settings_shown(&mut setup));
    assert_eq!(overview_view(&mut setup), Some(OverviewView::Agents));
    assert!(!overview_has_keyboard(&mut setup));
}

#[gpui::test]
fn an_isolated_pane_can_be_dragged_into_a_folder_and_no_client_sees_it_there(
    cx: &mut TestAppContext,
) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_folders(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    setup.split_right(2);
    let folder = setup
        .workspace
        .update(setup.cx, |workspace, cx| {
            workspace.create_folder("mimir", Some(PaneId(1)), cx)
        })
        .expect("made");
    // Pane 2 has the keyboard: it is isolated.
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [2]);
    setup.cx.run_until_parked();

    let from = pane_line(&mut setup, 2).center();
    let to = folder_line(&mut setup, &folder).center();
    drag_row(&mut setup, from, to);
    let home = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.pane_folder(PaneId(2)).map(str::to_owned)
    });
    assert_eq!(home, Some(folder.clone()));

    match carry(&mut setup, Tool::ListFolders {}) {
        Ok(Carried::Folders(folders)) => {
            assert_eq!(folders.len(), 1);
            assert_eq!(folders[0].panes, [1]);
        }
        other => panic!("{other:?}"),
    }
}

#[gpui::test]
fn a_session_that_has_a_name_keeps_it_when_a_client_opens_it_under_another(
    cx: &mut TestAppContext,
) {
    // Giving a session that the user named another name would be a
    // renaming, and that is asked on its own (name_pane).
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Plain, directory.path());
    setup.announce(1);
    setup.split_right(2);
    build_box_with_a_session_without_a_pane(&mut setup);
    let key = mimir_ui::pane_names::SessionKey::host(build_box().id, WITHOUT_PANE);
    pane_names_in(directory.path())
        .put(&key, "nightly")
        .expect("the name is kept");
    let tool = Tool::OpenHostSession {
        profile: build_box().id,
        session: WITHOUT_PANE.to_owned(),
        name: Some("prod".to_owned()),
    };

    let _verdict = ask_the_user(&mut setup, 7, tool.clone());
    let asked = question(&mut setup).expect("the window asks");
    assert!(asked.contains("“nightly”"), "{asked}");
    assert!(asked.contains("“prod”"), "{asked}");
    assert!(asked.contains("keeps that name"), "{asked}");
    let_the_question_be_read(&mut setup);
    setup.cx.dispatch_action(mimir_ui::workspace::RefuseAi);
    setup.cx.run_until_parked();

    let (reply, mut answer) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.run_until_parked();
    setup.core.take();
    setup.announce(4);
    setup.cx.run_until_parked();

    assert_eq!(
        answer.try_recv().expect("answered"),
        Ok(Carried::Opened { pane: 4 })
    );
    assert_eq!(name_of(&mut setup, 4).as_deref(), Some("nightly"));
    assert_eq!(
        kept_name(directory.path(), &key).as_deref(),
        Some("nightly")
    );
}

#[gpui::test]
fn a_client_reaches_the_sessions_of_a_host_without_a_pane_while_it_is_connected(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    build_box_without_a_pane(&mut setup);

    let listed = carry(
        &mut setup,
        Tool::ListHostSessions {
            profile: build_box().id,
        },
    );
    assert_eq!(
        listed,
        Ok(Carried::HostSessions {
            connected: true,
            sessions: vec![SESSION_ON_HOST.to_owned(), WITHOUT_PANE.to_owned()],
        })
    );

    let ended = carry(
        &mut setup,
        Tool::EndHostSession {
            profile: build_box().id,
            session: SESSION_ON_HOST.to_owned(),
        },
    );
    assert_eq!(ended, Ok(Carried::Changed(Change::SessionEnded {})));
    assert_eq!(
        setup.core.take(),
        [Request::EndHostSession {
            profile: build_box().id,
            session: SESSION_ON_HOST.to_owned(),
        }]
    );

    let (reply, mut answer) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(
                Ask::CarryOut(
                    Tool::OpenHostSession {
                        profile: build_box().id,
                        session: WITHOUT_PANE.to_owned(),
                        name: None,
                    },
                    reply,
                ),
                window,
                cx,
            )
        });
    setup.cx.run_until_parked();
    assert_eq!(
        setup.core.take(),
        [Request::OpenSshPane {
            profile: build_box().id,
            session: Some(WITHOUT_PANE.to_owned()),
            columns: 80,
            rows: 24,
            for_client: true,
            isolated: false,
        }]
    );
    setup.announce(4);
    assert_eq!(
        answer.try_recv().expect("answered"),
        Ok(Carried::Opened { pane: 4 })
    );
    let said = notice_of(&mut setup).expect("the user is told");
    assert!(said.contains("Build box"), "{said}");

    // Without the connection a client hears that nothing is known.
    setup.core.host_gone.set(true);
    let listed = carry(
        &mut setup,
        Tool::ListHostSessions {
            profile: build_box().id,
        },
    );
    assert_eq!(
        listed,
        Ok(Carried::HostSessions {
            connected: false,
            sessions: Vec::new(),
        })
    );
}

#[gpui::test]
fn a_session_whose_pane_was_isolated_stays_hidden_from_clients_after_the_pane_goes(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    build_box_with_a_session_without_a_pane(&mut setup);
    // Pane 3 shows SESSION_ON_HOST and has the keyboard: the user isolates
    // it, and then it goes while its session runs on.
    setup.cx.dispatch_action(ToggleIsolation);
    setup.event(Event::PaneClosed { pane: PaneId(3) });
    setup.core.take();

    // The user sees it under the host.
    let listed = without_pane(&mut setup);
    let host = listed
        .iter()
        .find(|(host, _)| host == "Build box")
        .expect("the host is still listed");
    assert!(host.1.contains(&SESSION_ON_HOST.to_owned()));

    // No client hears of it or reaches it.
    let carried = carry(
        &mut setup,
        Tool::ListHostSessions {
            profile: build_box().id,
        },
    );
    assert_eq!(
        carried,
        Ok(Carried::HostSessions {
            connected: true,
            sessions: vec![WITHOUT_PANE.to_owned()],
        })
    );
    for end in [false, true] {
        let (profile, session) = (build_box().id, SESSION_ON_HOST.to_owned());
        let tool = if end {
            Tool::EndHostSession { profile, session }
        } else {
            Tool::OpenHostSession {
                profile,
                session,
                name: None,
            }
        };
        let carried = carry(&mut setup, tool);
        assert_eq!(
            carried.map_err(|refusal| refusal.code),
            Err(RefusalCode::Invalid),
        );
    }
    assert_eq!(setup.core.take(), []);

    // The next run keeps it from clients as well.
    let layout = setup
        .workspace
        .read_with(setup.cx, |workspace, cx| workspace.layout_snapshot(cx));
    assert!(layout.isolated.contains(&SESSION_ON_HOST.to_owned()));

    // A pane the user opens for it is isolated from the start.
    choose_in_sidebar(
        &mut setup,
        SidebarEvent::SessionOpenRequested {
            profile: build_box().id,
            session: SESSION_ON_HOST.to_owned(),
        },
    );
    setup.announce(4);
    let isolated = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.isolated_panes());
    assert!(isolated.contains(&PaneId(4)), "{isolated:?}");
}

#[gpui::test]
fn no_client_learns_the_groups_not_even_from_the_order_of_the_panes(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    one_more_on_build_box(&mut setup, 4);
    one_more_on_build_box(&mut setup, 5);
    let before = panes_for_the_gate(&mut setup);
    assert_eq!(gate_order(&mut setup), [1, 2, 3, 4, 5]);

    *setup.core.branches.borrow_mut() = vec![
        in_git(1, "main", None, Some("~/mimir-rs")),
        in_git(3, "main", None, Some("/srv/app")),
        in_git(4, "fix/login", Some("hotfix"), Some("/srv/app-hotfix")),
        in_git(5, "feature/x", None, Some("/srv/app")),
    ];
    a_branch_round(&mut setup);

    // The sidebar shows the groups; list_panes is told what it was told
    // before, in the same order, and nothing of a directory.
    assert_eq!(digits(&mut setup)[0], (2, Some(1)));
    let after = panes_for_the_gate(&mut setup);
    assert_eq!(after, before);
    let told = format!("{after:?}");
    for directory in ["mimir-rs", "/srv/app", "hotfix"] {
        assert!(!told.contains(directory), "{directory}: {told}");
    }
}

#[gpui::test]
fn an_isolated_pane_stands_in_its_group_for_the_user_and_is_told_to_no_client(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    one_more_on_build_box(&mut setup, 4);
    // Pane 4 has the keyboard: it is isolated.
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [4]);
    one_more_on_build_box(&mut setup, 5);
    *setup.core.branches.borrow_mut() = vec![
        in_git(3, "main", None, Some("/srv/app")),
        in_git(4, "fix/login", Some("hotfix"), Some("/srv/app-hotfix")),
        in_git(5, "feature/x", None, Some("/srv/app")),
    ];
    a_branch_round(&mut setup);

    assert_eq!(
        groups_on(&mut setup, &build_box().label()),
        [
            ("/srv/app".to_owned(), vec![3, 5]),
            ("/srv/app-hotfix".to_owned(), vec![4]),
        ]
    );
    let tags = sidebar_tags_of(&mut setup, 4);
    assert!(tags.iter().any(|tag| tag == ISOLATED_TAG), "{tags:?}");
    // The gate hears of no directory: not of the isolated pane's, not of
    // the others'.
    let told = format!("{:?}", panes_for_the_gate(&mut setup));
    assert!(!told.contains("/srv/app"), "{told}");
}

#[gpui::test]
fn a_client_reaches_no_host_of_a_server_through_the_window(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.profiles.borrow_mut().push(mail_server());
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.load_profiles(window, cx)
        });
    setup.cx.run_until_parked();
    setup.core.take();

    for tool in [
        Tool::ConnectProfile {
            profile: mail_server().id,
            name: None,
        },
        Tool::ListHostSessions {
            profile: mail_server().id,
        },
        Tool::OpenHostSession {
            profile: mail_server().id,
            session: SESSION_ON_HOST.to_owned(),
            name: None,
        },
        Tool::EndHostSession {
            profile: mail_server().id,
            session: SESSION_ON_HOST.to_owned(),
        },
        // No port is forwarded to a server for a client, nor ended.
        Tool::AddForward {
            profile: mail_server().id,
            local_port: 3000,
            remote_host: None,
            remote_port: 3000,
        },
        Tool::RemoveForward {
            profile: mail_server().id,
            local_port: 3000,
        },
    ] {
        let carried = carry(&mut setup, tool.clone());
        assert_eq!(
            carried.map_err(|refusal| refusal.code),
            Err(RefusalCode::Barred),
            "{tool:?}"
        );
        assert_eq!(setup.core.take(), [], "{tool:?}");
    }
}

// A login with a stored secret that waits for the vault (`docs/SPEC.md`,
// "Gespeichertes Passwort oder Passphrase", "Tresor zu").

#[gpui::test]
fn a_login_that_waits_for_the_vault_is_said_in_the_window_until_it_waits_no_longer(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    assert_eq!(notice_of(&mut setup), None);

    setup.event(Event::LoginWantsVault {
        pane: PaneId(3),
        waits: true,
    });

    // The window says which pane waits, on which host, and where the vault
    // is opened; it is no failure, and nothing goes to a program.
    let said = notice_of(&mut setup).expect("the user is told");
    assert!(said.contains("pane 3"), "{said}");
    assert!(
        said.contains("10.0.0.5") || said.contains("Build box"),
        "{said}"
    );
    assert!(said.contains("Vault"), "{said}");
    let failure = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.notice_is_failure());
    assert!(!failure);
    // The page does not open by itself: the keyboard stays where it was.
    let vault_open = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.vault_page().is_some());
    assert!(!vault_open);
    assert!(setup
        .core
        .take()
        .iter()
        .all(|request| !matches!(request, Request::Input { .. })));

    // The login has what it waited for, or gave up: the line goes.
    setup.event(Event::LoginWantsVault {
        pane: PaneId(3),
        waits: false,
    });
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn a_word_about_the_vault_for_a_pane_that_is_not_there_changes_nothing(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.event(Event::LoginWantsVault {
        pane: PaneId(9),
        waits: true,
    });
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn a_client_is_told_the_forwards_the_core_lists(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);
    setup.core.forwards.borrow_mut().push(dev_server());

    let carried = carry(&mut setup, Tool::ListForwards {});

    assert_eq!(carried, Ok(Carried::Forwards(vec![dev_server()])));
}

#[gpui::test]
fn a_client_forwards_a_port_to_localhost_of_the_host_and_the_user_sees_it(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);

    let carried = carry(&mut setup, add_forward(8080, 5173));

    assert_eq!(carried, Ok(Carried::Done));
    // Without a host named, the forward leads to localhost of the host.
    assert_eq!(
        setup.core.take(),
        [Request::AddForward {
            forward: PortForward {
                profile: build_box().id,
                local_port: 8080,
                remote_host: "localhost".to_owned(),
                remote_port: 5173,
            }
        }]
    );
    // The window says that a client did this, where it listens and where
    // it leads.
    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("127.0.0.1:8080"), "{notice}");
    assert!(notice.contains("Build box"), "{notice}");
    assert!(!says_a_failure(&mut setup));

    let ended = carry(
        &mut setup,
        Tool::RemoveForward {
            profile: build_box().id,
            local_port: 8080,
        },
    );
    assert_eq!(ended, Ok(Carried::Done));
    assert_eq!(
        setup.core.take(),
        [Request::RemoveForward {
            profile: build_box().id,
            local_port: 8080,
        }]
    );
}

#[gpui::test]
fn a_client_cannot_forward_for_a_profile_that_is_not_there(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);

    let carried = carry(
        &mut setup,
        Tool::AddForward {
            profile: "000000000000000000000000000000ff".to_owned(),
            local_port: 8080,
            remote_host: None,
            remote_port: 5173,
        },
    );

    assert_eq!(
        carried.map_err(|refusal| refusal.code),
        Err(RefusalCode::Invalid)
    );
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn a_client_is_not_told_of_the_forwards_of_a_server(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup
        .core
        .profiles
        .borrow_mut()
        .extend([mail_server(), staging()]);
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.load_profiles(window, cx)
        });
    setup.cx.run_until_parked();
    let to_staging = PortForward {
        profile: staging().id,
        local_port: 3001,
        ..dev_server()
    };
    // `dev_server` names the id of the mail server here.
    setup
        .core
        .forwards
        .borrow_mut()
        .extend([dev_server(), to_staging.clone()]);

    let carried = carry(&mut setup, Tool::ListForwards {});

    assert_eq!(carried, Ok(Carried::Forwards(vec![to_staging])));
}

#[gpui::test]
fn a_client_shows_and_hides_the_sidebar_as_its_key_does(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    assert!(sidebar_shown_now(&mut setup));

    assert_eq!(
        carry(&mut setup, Tool::HideSidebar {}),
        Ok(Carried::Changed(Change::SidebarHidden {}))
    );
    assert!(!sidebar_shown_now(&mut setup));
    // Hidden already: nothing changed.
    assert_eq!(
        carry(&mut setup, Tool::HideSidebar {}),
        Ok(Carried::Changed(Change::Nothing {}))
    );
    assert_eq!(
        carry(&mut setup, Tool::ShowSidebar {}),
        Ok(Carried::Changed(Change::SidebarShown {}))
    );
    assert!(sidebar_shown_now(&mut setup));
    // The key and the tool are one way: the key hides it again.
    setup.cx.dispatch_action(ToggleSidebar);
    assert!(!sidebar_shown_now(&mut setup));
    // The keyboard stayed in the pane that had it.
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert!(setup.core.take().contains(&input(2, b"x")));
}

#[gpui::test]
fn a_page_is_shown_for_a_client_without_the_keyboard(cx: &mut TestAppContext) {
    use mimir_proto::control::Page;
    let mut setup = open_two(cx);
    for page in Page::ALL {
        assert!(!page_shown(&mut setup, page));

        assert_eq!(
            carry(&mut setup, Tool::ShowPage { page }),
            Ok(Carried::Changed(Change::PageShown { page }))
        );

        // The page is there, as its shortcut brings it, but the keyboard
        // is not in it: a client does not give it away.
        assert!(page_shown(&mut setup, page), "{page:?}");
        assert!(!page_has_keyboard(&mut setup, page), "{page:?}");
        assert_eq!(setup.active(), Some(PaneId(2)));
        // Shown already: nothing changed.
        assert_eq!(
            carry(&mut setup, Tool::ShowPage { page }),
            Ok(Carried::Changed(Change::Nothing {}))
        );
        // Escape takes the user back to the panes, as from any page.
        setup.cx.simulate_keystrokes("escape");
        assert!(!page_shown(&mut setup, page), "{page:?}");
        assert_eq!(setup.active(), Some(PaneId(2)));
    }
}

#[gpui::test]
fn a_page_a_client_asks_for_comes_when_the_user_leaves_the_open_one(cx: &mut TestAppContext) {
    use mimir_proto::control::Page;
    let mut setup = open_two(cx);
    setup.cx.simulate_keystrokes("ctrl-,");
    assert!(settings_shown(&mut setup));

    assert_eq!(
        carry(&mut setup, Tool::ShowPage { page: Page::Log }),
        Ok(Carried::Changed(Change::PageShown { page: Page::Log }))
    );

    // The page of the user stays, with the keyboard; the log waits.
    assert!(settings_shown(&mut setup));
    assert!(!audit_shown(&mut setup));
    assert!(page_has_keyboard(&mut setup, Page::Settings));

    setup.cx.simulate_keystrokes("escape");
    assert!(!settings_shown(&mut setup));
    assert!(audit_shown(&mut setup));
    assert!(!page_has_keyboard(&mut setup, Page::Log));

    // A page asked for while another is open does not come once the user
    // has chosen a pane.
    setup.cx.simulate_keystrokes("escape");
    setup.cx.simulate_keystrokes("ctrl-,");
    assert_eq!(
        carry(&mut setup, Tool::ShowPage { page: Page::Ssh }),
        Ok(Carried::Changed(Change::PageShown { page: Page::Ssh }))
    );
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(1)));
    assert!(!settings_shown(&mut setup));
    assert!(!ssh_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(1)));
}

#[gpui::test]
fn a_client_folds_the_groups_of_the_sidebar_as_the_keys_do(cx: &mut TestAppContext) {
    use mimir_ui::sidebar::Target;
    let mut setup = panes_in_two_worktrees(cx);
    let hosts: Vec<String> = groups_of(&mut setup)
        .into_iter()
        .map(|(host, _)| host)
        .collect();
    let (here, build_box) = (hosts[0].clone(), hosts[1].clone());

    // The Git directory pane 3 stands in, by the pane.
    let app = Target::Directory {
        host: build_box.clone(),
        path: "/srv/app".to_owned(),
    };
    assert_eq!(
        carry(&mut setup, fold(None, None, Some(3), true)),
        Ok(Carried::Changed(Change::GroupFolded { folded: true }))
    );
    assert!(group_folded(&mut setup, &app));
    // Folded already: nothing changed.
    assert_eq!(
        carry(&mut setup, fold(None, None, Some(5), true)),
        Ok(Carried::Changed(Change::Nothing {}))
    );
    assert_eq!(
        carry(&mut setup, fold(None, None, Some(3), false)),
        Ok(Carried::Changed(Change::GroupFolded { folded: false }))
    );
    assert!(!group_folded(&mut setup, &app));

    // A host by its name, as list_panes gives it; this machine as well.
    for host in [&build_box, &here] {
        assert_eq!(
            carry(&mut setup, fold(None, Some(host.as_str()), None, true)),
            Ok(Carried::Changed(Change::GroupFolded { folded: true }))
        );
        assert!(group_folded(&mut setup, &Target::Host(host.clone())));
    }

    // A folder by its id.
    let folder = setup
        .workspace
        .update_in(setup.cx, |workspace, _, cx| {
            workspace.create_folder("ops", None, cx)
        })
        .expect("a folder is made");
    assert_eq!(
        carry(&mut setup, fold(Some(folder.as_str()), None, None, true)),
        Ok(Carried::Changed(Change::GroupFolded { folded: true }))
    );
    assert!(group_folded(&mut setup, &Target::Folder(folder)));

    // What is no group of the sidebar is none for a client either: a pane
    // in no Git directory, a host nothing stands on, a folder not there.
    for wrong in [
        fold(None, None, Some(2), true),
        fold(None, Some("nowhere"), None, true),
        fold(Some("0123456789abcdef0123456789abcdef"), None, None, true),
    ] {
        let answer = carry(&mut setup, wrong.clone());
        assert_eq!(
            answer.map_err(|refusal| refusal.code),
            Err(RefusalCode::Invalid),
            "{wrong:?}"
        );
    }
}

#[gpui::test]
fn a_group_only_isolated_panes_make_is_folded_for_no_client(cx: &mut TestAppContext) {
    use mimir_ui::sidebar::Target;
    let mut setup = panes_in_two_worktrees(cx);
    let build_box = groups_of(&mut setup)[1].0.clone();
    // Every pane on the build box is isolated.
    for pane in [3, 4, 5] {
        isolate(&mut setup, pane);
    }

    let on_the_host = carry(&mut setup, fold(None, Some(build_box.as_str()), None, true));
    let nowhere = carry(&mut setup, fold(None, Some("nowhere"), None, true));
    // The directory of an isolated pane, by that pane: as a pane that is
    // not there.
    let by_pane = carry(&mut setup, fold(None, None, Some(3), true));

    // The same answer as for a host that is not there, word for word.
    assert_eq!(on_the_host, nowhere);
    assert!(on_the_host.is_err());
    assert!(refused_as_unknown(&by_pane));
    // Nothing of the sidebar changed.
    assert!(!group_folded(&mut setup, &Target::Host(build_box.clone())));
    assert!(!group_folded(
        &mut setup,
        &Target::Directory {
            host: build_box,
            path: "/srv/app".to_owned(),
        }
    ));
}

#[gpui::test]
fn a_client_moves_a_border_as_a_drag_does(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    assert_eq!(setup.shares(), [vec![0.5, 0.5]]);

    assert_eq!(
        carry(
            &mut setup,
            Tool::ResizeSplit {
                pane: 1,
                side: Side::Right,
                percent: 20,
            }
        ),
        Ok(Carried::Changed(Change::SplitResized { pane: 1 }))
    );
    let shares = setup.shares();
    assert!(
        same_share(shares[0][0], 0.7) && same_share(shares[0][1], 0.3),
        "{shares:?}"
    );

    // Every pane keeps its least share, as under the pointer.
    carry(
        &mut setup,
        Tool::ResizeSplit {
            pane: 1,
            side: Side::Right,
            percent: 90,
        },
    )
    .expect("the border moves as far as it may");
    let shares = setup.shares();
    assert!(shares[0][1] >= 0.05 - 1e-4, "{shares:?}");

    // No border below pane 1, none right of pane 2: refused, and nothing
    // moved.
    let before = setup.shares();
    for (pane, side) in [(1, Side::Below), (2, Side::Right)] {
        let answer = carry(
            &mut setup,
            Tool::ResizeSplit {
                pane,
                side,
                percent: 10,
            },
        );
        assert_eq!(
            answer.map_err(|refusal| refusal.code),
            Err(RefusalCode::Invalid)
        );
    }
    assert_eq!(setup.shares(), before);

    // An isolated pane is not there for a client.
    isolate(&mut setup, 1);
    let answer = carry(
        &mut setup,
        Tool::ResizeSplit {
            pane: 1,
            side: Side::Right,
            percent: -10,
        },
    );
    assert!(refused_as_unknown(&answer), "{answer:?}");
    assert_eq!(setup.shares(), before);
}

#[gpui::test]
fn a_client_moves_a_pane_as_a_drag_of_its_header_does(cx: &mut TestAppContext) {
    use mimir_proto::control::PaneSide;
    let mut setup = open_three(cx);
    assert_eq!(setup.shape(), "[1 2 3]");

    assert_eq!(
        carry(
            &mut setup,
            Tool::MovePane {
                pane: 3,
                beside: 1,
                side: PaneSide::Left,
            }
        ),
        Ok(Carried::Changed(Change::PaneMoved { pane: 3 }))
    );
    assert_eq!(setup.shape(), "[3 1 2]");
    // The keyboard stays where it was.
    assert_eq!(setup.active(), Some(PaneId(3)));
    carry(
        &mut setup,
        Tool::MovePane {
            pane: 1,
            beside: 2,
            side: PaneSide::Below,
        },
    )
    .expect("moved");
    assert_eq!(setup.shape(), "[3 {2 1}]");
    // Nothing was closed or ended on the way.
    assert!(!setup
        .core
        .take()
        .iter()
        .any(|request| matches!(request, Request::ClosePane { .. })));

    // Beside an isolated pane: as beside one that is not there.
    isolate(&mut setup, 2);
    let isolated_beside = carry(
        &mut setup,
        Tool::MovePane {
            pane: 3,
            beside: 2,
            side: PaneSide::Left,
        },
    );
    let missing_beside = carry(
        &mut setup,
        Tool::MovePane {
            pane: 3,
            beside: 404,
            side: PaneSide::Left,
        },
    );
    assert!(refused_as_unknown(&isolated_beside));
    assert_eq!(isolated_beside, missing_beside);
    assert_eq!(setup.shape(), "[3 {2 1}]");

    // A minimised pane stands nowhere to be put beside.
    carry(&mut setup, Tool::MinimizePane { pane: 1 }).expect("minimised");
    let answer = carry(
        &mut setup,
        Tool::MovePane {
            pane: 3,
            beside: 1,
            side: PaneSide::Right,
        },
    );
    assert_eq!(
        answer.map_err(|refusal| refusal.code),
        Err(RefusalCode::Invalid)
    );
}

#[gpui::test]
fn a_client_sets_the_widths_of_the_sidebar_and_the_agent_panel_within_their_limits(
    cx: &mut TestAppContext,
) {
    use mimir_proto::control::WindowPart;
    /// The width the window says the part got.
    fn width_of(setup: &mut Setup, part: WindowPart, width: u32) -> u32 {
        match carry(setup, Tool::SetWidth { part, width }) {
            Ok(Carried::Changed(Change::WidthSet { part: told, width })) => {
                assert_eq!(told, part);
                width
            }
            other => panic!("{other:?}"),
        }
    }
    fn sidebar_now(setup: &mut Setup) -> f32 {
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            workspace.sidebar().read(cx).width()
        })
    }
    let mut setup = open_two(cx);
    let window = setup
        .cx
        .update(|window, _| f32::from(window.viewport_size().width));

    // The sidebar as wide as asked, where that fits.
    assert_eq!(width_of(&mut setup, WindowPart::Sidebar, 300), 300);
    assert!((sidebar_now(&mut setup) - 300.).abs() < 0.5);
    // No narrower than it shows something, no wider than half of what it
    // shares with the panes.
    let least = width_of(&mut setup, WindowPart::Sidebar, 1);
    assert_eq!(least, mimir_ui::sidebar::least_width().round() as u32);
    let most = width_of(&mut setup, WindowPart::Sidebar, 4000);
    assert!(most < 4000 && (most as f32) <= window / 2. + 1., "{most}");
    assert!((sidebar_now(&mut setup) - most as f32).abs() < 0.5);

    // The agent panel by the same rule as its edge under the pointer.
    for wanted in [400, 1, 4000] {
        let got = width_of(&mut setup, WindowPart::AgentPanel, wanted);
        let held = workspace::held_agent_width(wanted as f32, window);
        assert_eq!(got, held.round() as u32, "{wanted}");
    }
}

#[gpui::test]
fn a_client_lists_opens_and_ends_the_sessions_of_this_machine(cx: &mut TestAppContext) {
    use mimir_proto::control::THIS_MACHINE;
    let mut setup = open_with_a_local_session(cx);
    let local = || THIS_MACHINE.to_owned();

    // pane-1 has its pane: it is reached as a pane, not here.
    assert_eq!(
        carry(&mut setup, Tool::ListHostSessions { profile: local() }),
        Ok(Carried::HostSessions {
            connected: true,
            sessions: vec!["pane-2".to_owned()],
        })
    );

    // Ending one asks the core, and the user sees that a client did.
    setup.core.take();
    assert_eq!(
        carry(
            &mut setup,
            Tool::EndHostSession {
                profile: local(),
                session: "pane-2".to_owned(),
            }
        ),
        Ok(Carried::Changed(Change::SessionEnded {}))
    );
    assert!(setup.core.take().contains(&Request::EndSession {
        session: "pane-2".to_owned(),
    }));
    let note = notice_of(&mut setup).expect("the user is told");
    assert!(note.contains("pane-2"), "{note}");

    // Opening one gives it a pane, as choosing it in the sidebar does.
    *setup.core.here.borrow_mut() = vec!["pane-1".to_owned(), "pane-3".to_owned()];
    carry(&mut setup, Tool::ListHostSessions { profile: local() }).expect("listed");
    setup.core.take();
    let opened = carry(
        &mut setup,
        Tool::OpenHostSession {
            profile: local(),
            session: "pane-3".to_owned(),
            name: None,
        },
    );
    assert!(matches!(opened, Ok(Carried::Opened { .. })), "{opened:?}");
    assert!(setup.core.take().contains(&Request::OpenPane {
        command: None,
        directory: None,
        session: Some("pane-3".to_owned()),
        columns: 80,
        rows: 24,
    }));

    // A session the core did not list, and the session a pane shows, are
    // none to open or end: nothing is asked of the core.
    for session in ["pane-9", "pane-1"] {
        for tool in [
            Tool::OpenHostSession {
                profile: local(),
                session: session.to_owned(),
                name: None,
            },
            Tool::EndHostSession {
                profile: local(),
                session: session.to_owned(),
            },
        ] {
            let answer = carry(&mut setup, tool.clone());
            assert_eq!(
                answer.map_err(|refusal| refusal.code),
                Err(RefusalCode::Invalid),
                "{tool:?}"
            );
        }
    }
    assert!(!setup.core.take().iter().any(|request| matches!(
        request,
        Request::OpenPane { .. } | Request::EndSession { .. }
    )));
}

#[gpui::test]
fn a_session_of_this_machine_whose_pane_was_isolated_is_kept_from_clients(cx: &mut TestAppContext) {
    use mimir_proto::control::THIS_MACHINE;
    let mut setup = open_with_a_local_session(cx);
    // The user isolates pane 1, which shows pane-1, and it goes; its
    // session runs on without it.
    isolate(&mut setup, 1);
    setup.event(Event::PaneClosed { pane: PaneId(1) });

    let listed = carry(
        &mut setup,
        Tool::ListHostSessions {
            profile: THIS_MACHINE.to_owned(),
        },
    );
    assert_eq!(
        listed,
        Ok(Carried::HostSessions {
            connected: true,
            sessions: vec!["pane-2".to_owned()],
        })
    );
    // Opening or ending it is refused as for a session that is not there.
    setup.core.take();
    let end = |session: &str| Tool::EndHostSession {
        profile: THIS_MACHINE.to_owned(),
        session: session.to_owned(),
    };
    let isolated = carry(&mut setup, end("pane-1"));
    let missing = carry(&mut setup, end("pane-9"));
    assert!(isolated.is_err());
    assert_eq!(isolated, missing);
    let open = carry(
        &mut setup,
        Tool::OpenHostSession {
            profile: THIS_MACHINE.to_owned(),
            session: "pane-1".to_owned(),
            name: None,
        },
    );
    assert!(open.is_err());
    assert!(!setup.core.take().iter().any(|request| matches!(
        request,
        Request::OpenPane { .. } | Request::EndSession { .. }
    )));
}

/// The page "Verlauf" of a pane says the pane as the sidebar says it: its
/// digit and its name there, never the internal number alone.
#[gpui::test]
fn the_record_of_a_pane_is_named_as_the_sidebar_names_it(cx: &mut TestAppContext) {
    use mimir_ui::record_page::RecordFor;
    let setup = open_two(cx);
    // The rows of the sidebar, as it shows them.
    let rows: Vec<mimir_ui::sidebar::AgentRow> =
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            let overview = workspace.sidebar().read(cx).overview();
            overview
                .hosts
                .iter()
                .flat_map(|host| &host.directories)
                .flat_map(|directory| &directory.rows)
                .chain(overview.folders.iter().flat_map(|folder| &folder.rows))
                .cloned()
                .collect()
        });
    assert!(rows.len() >= 2, "{rows:?}");
    for row in rows {
        let of = setup
            .workspace
            .read_with(setup.cx, |workspace, _| workspace.pane_record_for(row.pane));
        let RecordFor::Pane { name, digit, .. } = of else {
            panic!("a pane")
        };
        assert_eq!(name, row.label, "{row:?}");
        assert_eq!(digit, row.digit, "{row:?}");
        assert!(!name.is_empty(), "{row:?}");
    }
}

#[gpui::test]
fn the_context_menu_of_a_pane_shows_the_record_of_that_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.take();
    let at = setup.grid(1).center();
    setup
        .cx
        .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    setup
        .cx
        .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    let entry = painted_at(&mut setup, "menu-record").expect("the entry");
    setup.cx.simulate_click(entry.center(), Modifiers::none());
    setup.cx.run_until_parked();

    assert_eq!(record_page_of(&mut setup), Some(pane_record(1)));
    assert!(record_asked_for(&setup.core.take(), 1));
}

#[gpui::test]
fn a_hardware_key_that_refuses_its_pin_is_said_and_made_without_it_only_when_asked(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-new");
    press(&mut setup, "ssh-way-hardware-key");
    type_into_ssh_field(&mut setup, "key-name", "Stick");
    setup.core.take();
    press(&mut setup, "ssh-make-hardware-key");
    let asked = setup.core.take();
    let Some(Request::MakeHardwareSshKey {
        name,
        verify_required: true,
        ..
    }) = asked.first()
    else {
        panic!("the PIN on every use first: {asked:?}");
    };
    assert_eq!(name, "Stick");
    // The fake core opened a pane for ssh-keygen; it refused the PIN.
    let pane = PaneId(setup.core.panes_opened.get());
    setup.event(Event::SshKeyMade {
        pane,
        outcome: mimir_proto::SshKeygenOutcome::VerifyRequiredUnsupported,
    });
    setup.cx.run_until_parked();
    assert_eq!(
        setup.workspace.read_with(setup.cx, |workspace, _| workspace
            .keygen_retry()
            .map(str::to_owned)),
        Some("Stick".to_owned())
    );
    assert!(painted_at(&mut setup, "keygen-retry").is_some());
    // Nothing more happens without the user.
    assert_eq!(setup.core.take(), []);

    let without = painted_at(&mut setup, "keygen-without-pin").expect("the offer");
    setup.cx.simulate_click(without.center(), Modifiers::none());
    setup.cx.run_until_parked();
    let asked = setup.core.take();
    assert!(
        matches!(
            asked.first(),
            Some(Request::MakeHardwareSshKey {
                verify_required: false,
                ..
            })
        ),
        "{asked:?}"
    );
}

#[gpui::test]
fn a_key_made_on_the_hardware_key_from_the_page_ssh_leads_back_to_its_profile(
    cx: &mut TestAppContext,
) {
    // In both orders in which the core may tell the end.
    for made_first in [true, false] {
        let mut setup = open_two(cx);
        let pane = make_stick_from_the_page(&mut setup);
        let made = Event::SshKeyMade {
            pane: PaneId(pane),
            outcome: mimir_proto::SshKeygenOutcome::Made {
                key: mimir_proto::ssh::SshKeyInfo {
                    name: "Stick".to_owned(),
                    ..listed_key()
                },
            },
        };
        if made_first {
            setup.event(made.clone());
        }
        setup.event(Event::PaneExited {
            pane: PaneId(pane),
            exit: Exit::Code(0),
        });
        assert!(setup
            .core
            .take()
            .contains(&Request::ClosePane { pane: PaneId(pane) }));
        setup.event(Event::PaneClosed { pane: PaneId(pane) });
        if !made_first {
            setup.event(made);
        }
        setup.cx.run_until_parked();

        // The page SSH, with the profile as the user left it.
        assert!(ssh_shown(&mut setup), "made first: {made_first}");
        assert!(
            painted_at(&mut setup, "ssh-field-key-name").is_some(),
            "the editor is kept, made first: {made_first}"
        );
        let said = notice_of(&mut setup).expect("the user is told");
        assert!(said.contains("Stick"), "{said}");
    }
}

#[gpui::test]
fn ctrl_shift_h_shows_the_record_of_the_active_pane_from_anywhere_and_escape_leaves_it(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.core.take();

    // From the pane that has the keyboard.
    setup.cx.simulate_keystrokes("ctrl-shift-h");
    setup.cx.run_until_parked();
    assert_eq!(record_page_of(&mut setup), Some(pane_record(2)));
    let asked = setup.core.take();
    assert!(record_asked_for(&asked, 2));
    // The key is the window's: nothing of it reaches the program.
    assert!(!asked
        .iter()
        .any(|request| matches!(request, Request::Input { .. })));

    // Escape leaves the page; the pane is back.
    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();
    assert_eq!(record_page_of(&mut setup), None);

    // From another page: the record takes its place.
    setup.cx.dispatch_action(OpenSettings);
    setup.cx.run_until_parked();
    assert!(settings_shown(&mut setup));
    setup.cx.simulate_keystrokes("ctrl-shift-h");
    setup.cx.run_until_parked();
    assert!(!settings_shown(&mut setup));
    assert_eq!(record_page_of(&mut setup), Some(pane_record(2)));
    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();

    // An isolated pane too: isolation is about clients, not about what the
    // user sees in the window.
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    assert_eq!(isolated(&mut setup), [2]);
    setup.core.take();
    setup.cx.simulate_keystrokes("ctrl-shift-h");
    setup.cx.run_until_parked();
    assert_eq!(record_page_of(&mut setup), Some(pane_record(2)));
    assert!(record_asked_for(&setup.core.take(), 2));
}

#[gpui::test]
fn where_the_shell_of_a_session_of_this_machine_works_is_kept_and_told_to_no_client(
    cx: &mut TestAppContext,
) {
    let mut setup = open_with_sessions(cx, &["pane-1"], false);
    setup.announce(1);
    *setup.core.directories.borrow_mut() = vec![
        mimir_proto::SessionDirectory {
            pane: PaneId(1),
            session: "pane-1".to_owned(),
            directory: "/srv/work".to_owned(),
        },
        // Not the session pane 1 shows.
        mimir_proto::SessionDirectory {
            pane: PaneId(1),
            session: "pane-9".to_owned(),
            directory: "/srv/other".to_owned(),
        },
    ];

    wait(&mut setup, std::time::Duration::from_secs(11));

    let known = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.session_directory("pane-1").map(str::to_owned)
    });
    assert_eq!(known.as_deref(), Some("/srv/work"));
    assert_eq!(
        layout_of(&mut setup).directories,
        std::collections::BTreeMap::from([("pane-1".to_owned(), "/srv/work".to_owned())])
    );
    // A directory that is no absolute path is not taken; the one known
    // stays.
    *setup.core.directories.borrow_mut() = vec![mimir_proto::SessionDirectory {
        pane: PaneId(1),
        session: "pane-1".to_owned(),
        directory: "relative".to_owned(),
    }];
    wait(&mut setup, std::time::Duration::from_secs(11));
    assert_eq!(
        layout_of(&mut setup)
            .directories
            .get("pane-1")
            .map(String::as_str),
        Some("/srv/work")
    );
    // No client is told where it works.
    let listed = carry(&mut setup, Tool::ListPanes {});
    assert!(!format!("{listed:?}").contains("/srv/work"), "{listed:?}");
}

// Seals over rights entries (`docs/SPEC.md`, "Siegel über Einträge, die
// Rechte geben oder etwas verbergen").

/// A pane a seal keeps back until the vault is open carries a mark of its
/// own, in the header and in the sidebar: not "isolated", which is the
/// user's own, and in a dashed hairline. Opening the vault (the gate says
/// so in the next state) takes the mark away at once, and the pane was
/// never isolated as the user's isolation, so nothing of that is written.
#[gpui::test]
fn a_pane_a_seal_keeps_back_is_marked_apart_from_the_users_isolation(cx: &mut TestAppContext) {
    use mimir_core::seal::SealState;
    use mimir_ui::tags::TagLook;
    let mut setup = open_two(cx);
    let locked = mimir_ui::ai_page::AiState {
        seals: Some(SealState::Locked),
        withheld_panes: [2].into_iter().collect(),
        ..access_on()
    };
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(locked, 1_766_160_000_000, cx)
    });
    setup.cx.run_until_parked();

    let withheld = "vault shut".to_owned();
    let isolated_word = ISOLATED_TAG.to_owned();
    let header = header_tags_of(&mut setup, 2);
    assert!(
        header
            .iter()
            .any(|(text, look)| *text == withheld && *look == TagLook::Withheld),
        "{header:?}"
    );
    assert!(
        !header.iter().any(|(text, _)| *text == isolated_word),
        "{header:?}"
    );
    assert!(!header_tags_of(&mut setup, 1)
        .iter()
        .any(|(text, _)| *text == withheld));
    let sidebar = sidebar_tags_of(&mut setup, 2);
    assert!(sidebar.contains(&withheld), "{sidebar:?}");
    assert_eq!(
        isolated(&mut setup),
        Vec::<u64>::new(),
        "no isolation of the user's"
    );

    // The vault opened: the gate says the pane is free.
    let open = mimir_ui::ai_page::AiState {
        seals: Some(SealState::Open {
            rollback_checked: true,
        }),
        ..access_on()
    };
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(open, 1_766_160_001_000, cx)
    });
    setup.cx.run_until_parked();
    assert!(!header_tags_of(&mut setup, 2)
        .iter()
        .any(|(text, _)| *text == withheld));
    assert!(!sidebar_tags_of(&mut setup, 2).contains(&withheld));
}

/// While the vault is locked no rule can be kept with its seal: the
/// question does not offer "always".
#[gpui::test]
fn while_the_vault_is_locked_the_question_offers_no_always(cx: &mut TestAppContext) {
    use mimir_core::access::{Check, Offer};
    use mimir_core::seal::SealState;
    let mut setup = open_two(cx);
    let locked = mimir_ui::ai_page::AiState {
        seals: Some(SealState::Locked),
        ..access_on()
    };
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(locked, 1_766_160_000_000, cx)
    });
    let check = Check {
        words: command_words("git status"),
        ..Check::default()
    };
    let _verdict = ask_with_check(
        &mut setup,
        1,
        Tool::RunCommand {
            pane: 1,
            command: "git status -s".into(),
        },
        check,
        Offer::Command,
    );
    assert!(question(&mut setup).is_some(), "the window asks");
    assert!(setup.cx.debug_bounds("ai-question-pane").is_some());
    assert!(setup.cx.debug_bounds("ai-question-always").is_none());
}

/// Finding M9 of the third review: the page "Verlauf" kept the entries of
/// a record sealed with the vault after the vault was locked, and what
/// "Copy the list" put on the clipboard stayed there. Now a lock empties
/// the page at once (it reads again, and the core says the record is
/// locked), and the clipboard if it still holds what was copied from the
/// sealed record.
#[gpui::test]
fn a_lock_of_the_vault_empties_the_record_page_and_what_it_put_on_the_clipboard(
    cx: &mut TestAppContext,
) {
    use mimir_ui::record_page::{RecordSeal, RecordState};
    let mut setup = open_two(cx);
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.show_record_for_test(Some(PaneId(1)), None, window, cx)
        });
    setup.cx.run_until_parked();
    let page = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.record_page().cloned())
        .expect("the page Verlauf");
    // What the core gave while the vault was open: a record sealed with it.
    page.update(setup.cx, |page, cx| {
        let mut state = RecordState::empty(page.state().of.clone());
        state.entries = vec![mimir_proto::RecordEntry {
            time: 1_000,
            pane: 1,
            event: "PostToolUse".to_owned(),
            tool: Some("Bash".to_owned()),
            subject: Some("cat notes.txt".to_owned()),
            ok: Some(true),
            ..mimir_proto::RecordEntry::default()
        }];
        state.seal = RecordSeal {
            vault: true,
            sealing: true,
            ..RecordSeal::default()
        };
        page.set_state(state, cx);
    });
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            assert!(workspace.press_on_record_for_test("copy", window, cx));
        });
    setup.cx.run_until_parked();
    let copied = setup.cx.read_from_clipboard().and_then(|item| item.text());
    assert!(
        copied.as_deref().is_some_and(|text| !text.is_empty()),
        "{copied:?}"
    );

    setup.event(Event::VaultLocked {
        why: mimir_proto::VaultLockReason::Idle,
    });
    let state = page.read_with(setup.cx, |page, _| page.state().clone());
    assert!(
        state.entries.is_empty(),
        "the entries stayed after the lock"
    );
    assert!(page.read_with(setup.cx, |page, _| page.copy_text().is_empty()));
    // An emptied clipboard reads as no text at all in GPUI's test platform.
    let left = setup.cx.read_from_clipboard().and_then(|item| item.text());
    assert!(
        left.as_deref().is_none_or(str::is_empty),
        "the copied record stayed: {left:?}"
    );

    // Something the user copied since is left alone at the next lock.
    setup
        .cx
        .write_to_clipboard(ClipboardItem::new_string("mine".to_owned()));
    setup.event(Event::VaultLocked {
        why: mimir_proto::VaultLockReason::Idle,
    });
    let left = setup.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(left.as_deref(), Some("mine"));
}

/// The class of finding M9: every holder of the one list
/// (`Workspace::vault_holders`) is empty after a lock, whatever page is
/// shown, and the user is told that what they had typed is gone. The state
/// of the vault does not change here for the page "Vault" (it was locked
/// before): on the old code only a change of that state emptied its fields,
/// and nothing ever emptied a password typed on the page "SSH".
#[gpui::test]
fn a_lock_of_the_vault_empties_every_holder_of_its_content(cx: &mut TestAppContext) {
    use mimir_ui::record_page::RecordState;
    let mut setup = open_two(cx);
    *setup.core.ways.borrow_mut() = vec![master_way()];
    let holders = |setup: &mut Setup| {
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            workspace.vault_holders_for_test(cx)
        })
    };
    assert_eq!(holders(&mut setup), [("clipboard", false)]);

    // The list of a sealed record, copied; what was searched for in it.
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.show_record_for_test(Some(PaneId(1)), None, window, cx)
        });
    setup.cx.run_until_parked();
    let page = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.record_page().cloned())
        .expect("the page Verlauf");
    page.update(setup.cx, |page, cx| {
        let mut state = RecordState::empty(page.state().of.clone());
        state.entries = vec![mimir_proto::RecordEntry {
            time: 1_000,
            pane: 1,
            event: "PostToolUse".to_owned(),
            tool: Some("Bash".to_owned()),
            subject: Some("cat notes.txt".to_owned()),
            ok: Some(true),
            ..mimir_proto::RecordEntry::default()
        }];
        page.set_state(state, cx);
    });
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            assert!(workspace.press_on_record_for_test("copy", window, cx));
        });
    setup.cx.run_until_parked();
    assert_eq!(holders(&mut setup), [("clipboard", true), ("record", true)]);
    // A password for a profile, typed and not saved; the page is left.
    type_a_profile_with_a_password(&mut setup, "not-a-real-password");
    // The master password, typed as the proof in a form of the vault.
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    // Tall enough for the whole page: a click needs its place in the window.
    setup.cx.simulate_resize(size(px(1200.), px(4000.)));
    press(&mut setup, "vault-delete-vault");
    type_into_vault_field(&mut setup, "vault-proof-master", MASTER);
    assert_eq!(
        holders(&mut setup),
        [("clipboard", true), ("vault", true), ("ssh", true)]
    );

    setup.event(Event::VaultLocked {
        why: mimir_proto::VaultLockReason::Idle,
    });

    assert_eq!(
        holders(&mut setup),
        [("clipboard", false), ("vault", false), ("ssh", false)]
    );
    let said = notice_of(&mut setup).expect("the user is told");
    for key in ["notice.vault_locked_idle", "notice.typed_secrets_emptied"] {
        assert!(said.contains(&mimir_ui::text(key, "en")), "{said}");
    }
    // The rest of the editor stays.
    let host = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let page = workspace.ssh_page().expect("the page SSH").read(cx);
        page.field_text(SshField::Host, cx)
    });
    assert_eq!(host, "lab.example.org");

    // Nothing typed, nothing said of it; and a vault that locked itself
    // because its key does not fit any more says that.
    setup.event(Event::VaultLocked {
        why: mimir_proto::VaultLockReason::KeyReplaced,
    });
    assert_eq!(
        notice_of(&mut setup),
        Some(mimir_ui::text("notice.vault_locked_key_replaced", "en"))
    );
}

/// M5: a held session without a pane is kept from clients while its entry
/// does not carry its seal, and reaches them the moment it does.
///
/// On the old code a held session without a pane stayed kept from clients
/// for the whole run while there was a vault, its seal or not.
#[gpui::test]
fn a_held_session_without_a_pane_reaches_clients_once_its_entry_carries_its_seal(
    cx: &mut TestAppContext,
) {
    let mut setup = with_a_session_without_a_pane(cx);
    setup.workspace.update(setup.cx, |workspace, _| {
        workspace.hold_sessions(
            [(WITHOUT_PANE.to_owned(), HELD_ENTRY.to_owned())]
                .into_iter()
                .collect(),
        )
    });
    let list = Tool::ListHostSessions {
        profile: build_box().id,
    };

    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(the_vault_open(&[]), 1_766_160_000_000, cx)
    });
    assert_eq!(
        carry(&mut setup, list.clone()),
        Ok(Carried::HostSessions {
            connected: true,
            sessions: Vec::new(),
        })
    );

    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(the_vault_open(&[HELD_ENTRY]), 1_766_160_001_000, cx)
    });
    assert_eq!(
        carry(&mut setup, list),
        Ok(Carried::HostSessions {
            connected: true,
            sessions: vec![WITHOUT_PANE.to_owned()],
        })
    );
}

/// M6: a session a seal keeps isolated while its entry is gone is kept
/// from clients, and a pane that shows it is isolated; while the seals
/// were not read in this run, no session without a pane reaches clients.
///
/// On the old code a session without an entry and without a mark of the
/// layout counted as reachable: deleting the entry lifted its isolation.
#[gpui::test]
fn a_session_its_seal_keeps_isolated_is_kept_from_clients_and_its_pane_isolated(
    cx: &mut TestAppContext,
) {
    use mimir_core::access::IsolatedBySeal;
    let mut setup = with_a_session_without_a_pane(cx);
    let list = Tool::ListHostSessions {
        profile: build_box().id,
    };
    let none = Ok(Carried::HostSessions {
        connected: true,
        sessions: Vec::new(),
    });

    // Nothing kept by a seal: the session reaches clients. Without this
    // the checks below could pass for any other reason.
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(the_vault_open(&[]), 1_766_159_999_000, cx)
    });
    assert_eq!(
        carry(&mut setup, list.clone()),
        Ok(Carried::HostSessions {
            connected: true,
            sessions: vec![WITHOUT_PANE.to_owned()],
        })
    );

    let sealed = mimir_ui::ai_page::AiState {
        isolated_by_seal: IsolatedBySeal::Known([WITHOUT_PANE.to_owned()].into_iter().collect()),
        ..the_vault_open(&[])
    };
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(sealed, 1_766_160_000_000, cx)
    });
    assert_eq!(carry(&mut setup, list.clone()), none);

    // Locked since the start: which session a seal keeps cannot be told.
    let unknown = mimir_ui::ai_page::AiState {
        seals: Some(mimir_core::seal::SealState::Locked),
        isolated_by_seal: IsolatedBySeal::Unknown,
        ..access_on()
    };
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(unknown, 1_766_160_001_000, cx)
    });
    assert_eq!(carry(&mut setup, list), none);

    // The vault opens: a pane the user opens for it is isolated.
    let sealed = mimir_ui::ai_page::AiState {
        isolated_by_seal: IsolatedBySeal::Known([WITHOUT_PANE.to_owned()].into_iter().collect()),
        ..the_vault_open(&[])
    };
    setup.workspace.update_in(setup.cx, |workspace, _, cx| {
        workspace.set_ai_state(sealed, 1_766_160_002_000, cx)
    });
    choose_in_sidebar(
        &mut setup,
        SidebarEvent::SessionOpenRequested {
            profile: build_box().id,
            session: WITHOUT_PANE.to_owned(),
        },
    );
    setup.announce(4);
    assert!(isolated(&mut setup).contains(&4));
}

/// What the window answers the gate about the alternate screen of a pane.
fn alternate(setup: &mut Setup, pane: u64) -> Option<bool> {
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(
                Ask::AlternateScreen {
                    pane,
                    answer: reply,
                },
                window,
                cx,
            )
        });
    setup.cx.run_until_parked();
    answer.try_recv().expect("answered")
}

/// Finding N8 of the fourth review: pasted text is no proof for a program
/// on the alternate screen, so the gate asks the window whether a pane's
/// program is there, as the terminal of the pane saw it. An isolated pane
/// is told nothing.
#[gpui::test]
fn the_window_says_whether_the_program_of_a_pane_is_on_the_alternate_screen(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.event(Event::Output {
        pane: PaneId(1),
        bytes: b"\x1b[?1049h".to_vec(),
    });
    assert_eq!(alternate(&mut setup, 1), Some(true));
    assert_eq!(alternate(&mut setup, 2), Some(false));
    assert_eq!(alternate(&mut setup, 9), None);
    setup.event(Event::Output {
        pane: PaneId(1),
        bytes: b"\x1b[?1049l".to_vec(),
    });
    assert_eq!(alternate(&mut setup, 1), Some(false));

    // Pane 2 has the keyboard; the user isolates it.
    setup.cx.dispatch_action(ToggleIsolation);
    let active = setup.active().unwrap().0;
    setup.event(Event::Output {
        pane: PaneId(active),
        bytes: b"\x1b[?1049h".to_vec(),
    });
    assert_eq!(alternate(&mut setup, active), None);
}

/// Field test of 30 December 2026: `read_pane` with `last_output` right after
/// `run_command` said that no command had finished. The window took note of the
/// Enter of the user alone. Fails if a client's Enter begins no output.
#[gpui::test]
fn the_output_of_a_command_a_client_ran_is_the_last_output(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let pane = PaneId(1);
    setup.event(Event::Output {
        pane,
        bytes: b"$ ".to_vec(),
    });
    let ran = carry(
        &mut setup,
        Tool::RunCommand {
            pane: 1,
            command: "echo one".into(),
        },
    );
    assert!(ran.is_ok(), "{ran:?}");
    setup.event(Event::Output {
        pane,
        bytes: b"echo one\r\none\r\n$ ".to_vec(),
    });
    let last = carry(
        &mut setup,
        Tool::ReadPane {
            pane: 1,
            what: ReadWhat::LastOutput,
            lines: None,
            since: None,
        },
    );
    let Ok(Carried::Content { text, complete, .. }) = last else {
        panic!("{last:?}");
    };
    assert_eq!((text.as_str(), complete), ("one", true));
}

/// Fails if a pane the core says runs in a box has no tag that says so, or if
/// one without a box has it.
#[gpui::test]
fn a_pane_in_a_box_says_so_in_its_header(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.simulate_resize(size(px(1600.), px(700.)));
    redraw(&mut setup);
    assert!(painted_at(&mut setup, "pane-tag-1-0").is_none());
    setup.event(Event::PaneRuns {
        runs: mimir_proto::PaneRunsIn::boxed(PaneId(1)),
    });
    redraw(&mut setup);
    assert!(painted_at(&mut setup, "pane-tag-1-0").is_some());
    assert!(painted_at(&mut setup, "pane-tag-2-0").is_none());
    // The words behind it say what is different there.
    let about = mimir_ui::tags::hover_words(&mimir_ui::tags::box_tag()).expect("words");
    assert!(about.contains("sudo") && about.contains("localhost"));
}
