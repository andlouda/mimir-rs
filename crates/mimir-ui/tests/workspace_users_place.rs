//! The workspace: no call of an AI client moves the keyboard, closes the
//! page the user has open or makes another pane the user's own
//! (`docs/SPEC.md`, "Ein Client nimmt dem Nutzer nie die Tastatur"; finding
//! H1 of the audit of the control interface, 24 December 2026).
//!
//! The rule is kept in one place, `Workspace::for_client` with
//! `Workspace::keyboard_stays_for_client` (`workspace/users_place.rs`).
//! Each test says which line of it to take out to see the test fail.
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

use mimir_proto::control::{Page, PaneSide, ReferenceKind, WaitUntil, WindowPart};

/// One call of every tool there is, by its name on the wire. A tool that is
/// added has no call here, and the walk below says so: no tool is left out
/// of the rule by being forgotten. Every call names pane 1, never the pane
/// the user types in.
fn sample(name: &str) -> Tool {
    let profile = build_box().id;
    let folder = "0123456789abcdef0123456789abcdef".to_owned();
    match name {
        "list_panes" => Tool::ListPanes {},
        "read_pane" => Tool::ReadPane {
            pane: 1,
            what: ReadWhat::Screen,
            lines: None,
            since: None,
        },
        "focus_pane" => Tool::FocusPane { pane: 1 },
        "open_pane" => Tool::OpenPane {
            beside: Some(1),
            side: None,
            name: None,
        },
        "minimize_pane" => Tool::MinimizePane { pane: 1 },
        "restore_pane" => Tool::RestorePane { pane: 1 },
        "zoom_pane" => Tool::ZoomPane { pane: 1 },
        "write_text" => Tool::WriteText {
            pane: 1,
            text: "x".to_owned(),
        },
        "send_enter" => Tool::SendEnter { pane: 1 },
        "close_pane" => Tool::ClosePane { pane: 1 },
        "list_profiles" => Tool::ListProfiles {},
        "connect_profile" => Tool::ConnectProfile {
            profile,
            name: None,
        },
        "list_host_sessions" => Tool::ListHostSessions { profile },
        "open_host_session" => Tool::OpenHostSession {
            profile,
            session: "pane-7".to_owned(),
            name: None,
        },
        "end_host_session" => Tool::EndHostSession {
            profile,
            session: "pane-7".to_owned(),
        },
        "read_agent" => Tool::ReadAgent { pane: 1 },
        "send_key" => Tool::SendKey {
            pane: 1,
            key: NamedKey::Down,
        },
        "open_reference" => Tool::OpenReference {
            pane: 1,
            kind: ReferenceKind::Issue,
            number: 7,
        },
        "open_link" => Tool::OpenLink {
            url: "https://example.org/".to_owned(),
        },
        "run_command" => Tool::RunCommand {
            pane: 1,
            command: "true".to_owned(),
        },
        "read_inbox" => Tool::ReadInbox {},
        "show_inbox" => Tool::ShowInbox {},
        "show_agent_panel" => Tool::ShowAgentPanel { pane: 1 },
        "hide_agent_panel" => Tool::HideAgentPanel {},
        "detach_pane" => Tool::DetachPane { pane: 1 },
        "set_text_size" => Tool::SetTextSize { size: 16 },
        "name_pane" => Tool::NamePane {
            pane: 1,
            name: "build".to_owned(),
        },
        "list_folders" => Tool::ListFolders {},
        "create_folder" => Tool::CreateFolder {
            name: "work".to_owned(),
        },
        "move_to_folder" => Tool::MoveToFolder {
            pane: 1,
            folder: None,
        },
        "remove_folder" => Tool::RemoveFolder { folder },
        "rename_folder" => Tool::RenameFolder {
            folder,
            name: "other".to_owned(),
        },
        "move_folder" => Tool::MoveFolder { folder, up: true },
        "show_terminal_overview" => Tool::ShowTerminalOverview {},
        "show_agent_overview" => Tool::ShowAgentOverview {},
        "wait_for" => Tool::WaitFor {
            pane: 1,
            until: Some(WaitUntil::Change),
            timeout_ms: 1,
        },
        "current_access" => Tool::CurrentAccess {},
        "read_record" => Tool::ReadRecord {
            pane: 1,
            limit: None,
        },
        "list_forwards" => Tool::ListForwards {},
        "add_forward" => Tool::AddForward {
            profile,
            local_port: 8080,
            remote_host: None,
            remote_port: 80,
        },
        "remove_forward" => Tool::RemoveForward {
            profile,
            local_port: 8080,
        },
        "show_sidebar" => Tool::ShowSidebar {},
        "hide_sidebar" => Tool::HideSidebar {},
        "show_page" => Tool::ShowPage { page: Page::Log },
        "fold_group" => Tool::FoldGroup {
            folder: None,
            host: None,
            pane: Some(1),
            folded: true,
        },
        "resize_split" => Tool::ResizeSplit {
            pane: 1,
            side: Side::Right,
            percent: 5,
        },
        "set_width" => Tool::SetWidth {
            part: WindowPart::Sidebar,
            width: 200,
        },
        "move_pane" => Tool::MovePane {
            pane: 1,
            beside: 2,
            side: PaneSide::Below,
        },
        "list_pane_rights" => Tool::ListPaneRights {},
        other => panic!(
            "the tool {other} has no call in this walk: add one, so that the rule \
             \"a client never takes the keyboard\" is tried for it"
        ),
    }
}

/// What has the keyboard in the window right now.
fn focused(setup: &mut Setup) -> Option<gpui::FocusHandle> {
    setup.cx.update(|window, cx| window.focused(cx))
}

/// Lets the window carry out a tool whatever becomes of its answer: some
/// answer only when the core has announced a pane.
fn call(setup: &mut Setup, tool: Tool) {
    let (reply, _answer) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.run_until_parked();
}

/// The panes that got input among these requests.
fn panes_typed_into(requests: &[Request]) -> Vec<u64> {
    requests
        .iter()
        .filter_map(|request| match request {
            Request::Input { pane, .. } => Some(pane.0),
            _ => None,
        })
        .collect()
}

fn pointed(setup: &mut Setup) -> Option<PaneId> {
    setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.pointed_pane())
}

fn vault_typed(setup: &mut Setup) -> Option<usize> {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .vault_page()
            .map(|page| page.read(cx).typed(cx)[0])
    })
}

/// The walk over every tool while the user types into a field of the page
/// "Vault": the page stays, what was typed stays, and the very same element
/// has the keyboard after each call. Fails for the tools that gave a pane
/// the keyboard (`focus_pane`, `open_pane`, `restore_pane`, `zoom_pane`,
/// `show_agent_panel`, and `minimize_pane`/`detach_pane` through the
/// neighbour) if the check `keyboard_stays_for_client` is taken out of
/// `Workspace::activate`: `activate` closes the page and focuses the pane.
#[gpui::test]
fn no_tool_of_a_client_closes_the_page_the_user_types_in_or_takes_the_keyboard(
    cx: &mut TestAppContext,
) {
    let mut setup = open_vault_with(cx, VaultStatus::Locked, vec![master_way()]);
    // Nothing of the walk reaches the system's browser.
    let _links = links_opened(&mut setup);
    type_into_vault_field(&mut setup, "vault-master", "not-a-real");
    let before = focused(&mut setup).expect("the field has the keyboard");
    let active = setup.active();
    let mut typed = "not-a-real".len();

    for name in Tool::NAMES {
        let tool = sample(name);
        assert_eq!(tool.name(), name, "the call for {name} is of another tool");
        call(&mut setup, tool);
        // A pane the core opened for the call is announced, as the core
        // does: the last number it gave.
        let opened = setup.core.panes_opened.get();
        if opened > 2 {
            setup.announce(opened);
        }

        assert!(
            vault_view(&mut setup).is_some(),
            "{name} closed the page Vault"
        );
        assert_eq!(
            vault_typed(&mut setup),
            Some(typed),
            "{name} dropped what was typed"
        );
        assert_eq!(
            focused(&mut setup),
            Some(before.clone()),
            "{name} moved the keyboard"
        );
        assert_eq!(
            setup.active(),
            active,
            "{name} made another pane the user's"
        );
        // The next key is the user's, and goes where the user was.
        setup.core.take();
        setup.cx.simulate_input("x");
        setup.cx.run_until_parked();
        typed += 1;
        assert_eq!(
            panes_typed_into(&setup.core.take()),
            Vec::<u64>::new(),
            "{name}: a key for the page reached a pane"
        );
        assert_eq!(vault_typed(&mut setup), Some(typed), "after {name}");
    }
}

/// The same walk while the user types into pane 3: after every call the
/// keys reach pane 3 or, where the client took that pane out of sight,
/// nobody; never another pane. Fails like the walk above, and for
/// `open_pane` if `Workspace::add_pane` calls `activate` again in the place
/// of `new_pane_arrived`.
#[gpui::test]
fn no_tool_of_a_client_brings_the_users_keys_into_another_pane(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);
    setup.split_right(3);
    // Nothing of the walk reaches the system's browser.
    let _links = links_opened(&mut setup);

    for name in Tool::NAMES {
        // The user is in pane 3, by their own choice.
        choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(3)));
        assert_eq!(setup.active(), Some(PaneId(3)), "before {name}");
        let before = focused(&mut setup).expect("pane 3 has the keyboard");

        call(&mut setup, sample(name));
        let opened = setup.core.panes_opened.get();
        let there = setup.workspace.read_with(setup.cx, |workspace, _| {
            workspace.pane_view(PaneId(opened)).is_some()
        });
        if !there {
            setup.announce(opened);
        }

        let now = focused(&mut setup);
        setup.core.take();
        setup.cx.simulate_input("x");
        setup.cx.run_until_parked();
        let reached = panes_typed_into(&setup.core.take());
        assert!(
            reached.iter().all(|pane| *pane == 3),
            "{name}: the user's key reached {reached:?}"
        );
        if now != Some(before) {
            // The keyboard is with nobody: the client covered pane 3.
            assert_eq!(reached, Vec::<u64>::new(), "{name}");
        }
        assert!(
            matches!(setup.active(), Some(PaneId(3)) | None),
            "{name} made pane {:?} the user's",
            setup.active()
        );
    }
}

/// Scenario A of the finding. Fails without the check in
/// `Workspace::activate` (`focus_pane` then gives pane 1 the keyboard).
#[gpui::test]
fn focus_pane_marks_the_pane_and_the_keyboard_stays_with_the_user(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let unmarked = sidebar_tags_of(&mut setup, 1);

    assert_eq!(
        carry(&mut setup, Tool::FocusPane { pane: 1 }),
        Ok(Carried::Changed(Change::Focused { pane: 1 }))
    );

    // The user is told, and the pane is marked.
    let note = notice_of(&mut setup).expect("the user is told");
    assert!(note.contains('1'), "{note}");
    assert_eq!(pointed(&mut setup), Some(PaneId(1)));
    let marked = sidebar_tags_of(&mut setup, 1);
    assert_eq!(marked.len(), unmarked.len() + 1, "{marked:?}");
    // What the user types blind goes where they were.
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.core.take();
    setup.cx.simulate_keystrokes("s e c r e t enter");
    let reached = panes_typed_into(&setup.core.take());
    assert!(
        !reached.is_empty() && reached.iter().all(|pane| *pane == 2),
        "{reached:?}"
    );

    // The user's own choice gives the pane the keyboard, and the mark goes.
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(1)));
    assert_eq!(setup.active(), Some(PaneId(1)));
    assert_eq!(pointed(&mut setup), None);
    assert_eq!(sidebar_tags_of(&mut setup, 1), unmarked);
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert_eq!(panes_typed_into(&setup.core.take()), [1]);
}

/// A pane a client opens is marked and does not get the keyboard, whether
/// the core announces it after its answer or before. Fails if
/// `Workspace::add_pane` calls `activate` in the place of
/// `new_pane_arrived`.
#[gpui::test]
fn a_pane_a_client_opens_does_not_get_the_keyboard(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let open = || Tool::OpenPane {
        beside: None,
        side: None,
        name: None,
    };

    // Announced after the answer.
    assert_eq!(carry(&mut setup, open()), Ok(Carried::Opened { pane: 3 }));
    setup.announce(3);
    assert_eq!(setup.active(), Some(PaneId(2)));
    assert_eq!(pointed(&mut setup), Some(PaneId(3)));
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert_eq!(panes_typed_into(&setup.core.take()), [2]);

    // Announced before the answer is read: nobody knows yet whose pane it
    // is, and a client's is on its way.
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(open(), reply), window, cx);
            workspace.handle_event(
                Event::PaneOpened {
                    pane: PaneId(4),
                    columns: 80,
                    rows: 24,
                },
                window,
                cx,
            );
        });
    setup.cx.run_until_parked();
    assert_eq!(
        answer.try_recv().expect("answered"),
        Ok(Carried::Opened { pane: 4 })
    );
    assert_eq!(setup.active(), Some(PaneId(2)));
    assert_eq!(pointed(&mut setup), Some(PaneId(4)));
    setup.core.take();
    setup.cx.simulate_keystrokes("y");
    assert_eq!(panes_typed_into(&setup.core.take()), [2]);

    // The user's own new pane gets the keyboard as ever.
    setup.split_right(5);
    assert_eq!(setup.active(), Some(PaneId(5)));
}

/// The pane the user types in is minimised by a client: the keyboard goes
/// to nobody, not to the neighbour, and the user is told. Fails without
/// the check in `Workspace::activate` (`minimize` hands the keyboard to the
/// heir).
#[gpui::test]
fn a_client_that_minimises_the_users_pane_gives_nobody_the_keyboard(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    assert_eq!(
        carry(&mut setup, Tool::MinimizePane { pane: 2 }),
        Ok(Carried::Changed(Change::Minimized { pane: 2 }))
    );

    assert_eq!(setup.active(), None);
    setup.core.take();
    setup.cx.simulate_keystrokes("x enter");
    assert!(!typed_into_a_pane(&setup.core.take()));
    let note = notice_of(&mut setup).expect("the user is told");
    assert!(note.contains("Alt"), "{note}");
    // The user's key for a pane takes them there.
    setup.cx.simulate_keystrokes("alt-1");
    assert_eq!(setup.active(), Some(PaneId(1)));
}

/// The same for a pane a client detaches: when the core closes it, no
/// neighbour gets the keyboard. Fails if `Workspace::remove_pane` loses
/// its arms for `by_client`.
#[gpui::test]
fn a_client_that_detaches_the_users_pane_gives_nobody_the_keyboard(cx: &mut TestAppContext) {
    let mut setup = open_in_session(cx);
    setup.split_right(2);
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(1)));
    assert_eq!(setup.active(), Some(PaneId(1)));

    assert_eq!(
        carry(&mut setup, Tool::DetachPane { pane: 1 }),
        Ok(Carried::Changed(Change::Detached { pane: 1 }))
    );
    setup.event(Event::PaneClosed { pane: PaneId(1) });

    assert_eq!(setup.active(), None);
    setup.core.take();
    setup.cx.simulate_keystrokes("x enter");
    assert!(!typed_into_a_pane(&setup.core.take()));

    // A pane the user lets go themselves hands the keyboard on as ever.
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(2)));
    setup.split_right(3);
    setup.event(Event::PaneClosed { pane: PaneId(3) });
    assert_eq!(setup.active(), Some(PaneId(2)));
}

/// A client that zooms another pane covers the one the user types in: the
/// keyboard goes to nobody. Fails without the check in
/// `Workspace::activate` (`toggle_zoom` gives the zoomed pane the
/// keyboard).
#[gpui::test]
fn a_client_that_zooms_another_pane_does_not_get_the_users_keys_there(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    assert_eq!(
        carry(&mut setup, Tool::ZoomPane { pane: 1 }),
        Ok(Carried::Changed(Change::Zoomed { pane: 1, on: true }))
    );

    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert!(!typed_into_a_pane(&setup.core.take()));
}

/// The user is in the overview with the keyboard: a client does not change
/// its view under their next key. Fails if `show_overview_for_client` sets
/// the view without asking where the keyboard is.
#[gpui::test]
fn a_client_does_not_change_the_view_of_the_overview_the_user_is_in(cx: &mut TestAppContext) {
    use mimir_ui::overview_page::OverviewView;
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::OverviewRequested);
    assert!(overview_has_keyboard(&mut setup));
    let view = overview_view(&mut setup).expect("shown");
    let other = if view == OverviewView::Agents {
        Tool::ShowTerminalOverview {}
    } else {
        Tool::ShowAgentOverview {}
    };

    carry(&mut setup, other).expect("answered");

    assert_eq!(overview_view(&mut setup), Some(view));
    assert!(overview_has_keyboard(&mut setup));
}
