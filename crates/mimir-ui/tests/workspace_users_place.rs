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
            session: WITHOUT_PANE.to_owned(),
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
        "end_auto_mode" => Tool::EndAutoMode { pane: 1 },
        "held_call" => Tool::HeldCall {
            pane: 1,
            question: None,
            allow: None,
        },
        "list_agent_sessions" => Tool::ListAgentSessions { profile },
        "resume_agent_session" => Tool::ResumeAgentSession {
            profile,
            project: "-home-u-proj".into(),
            session: "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e".into(),
            name: None,
        },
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

/// What the window has to answer a call of the walk with, in its setup
/// (`walk_setup`): the walk says nothing of a tool that was refused before
/// it did anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answered {
    /// Carried out: an answer that is no refusal.
    Carried,
    /// Refused as not for the window to do, or for what the call names
    /// that is not there (`invalid`).
    NotHere,
    /// Held back at the gate, and refused by the window in the same words
    /// (`barred`).
    HeldBack,
}

/// The seven tools of finding H1 are carried out here, every one: a walk
/// in which they were refused would prove nothing about them.
fn expected(name: &str) -> Answered {
    match name {
        "focus_pane" | "open_pane" | "minimize_pane" | "restore_pane" | "zoom_pane"
        | "show_agent_panel" | "detach_pane" => Answered::Carried,
        // The host has the last word on whether the session is there; the
        // window opens the pane, so the walk covers this way to one as well.
        "open_host_session" => Answered::Carried,
        "write_text"
        | "send_enter"
        | "close_pane"
        | "list_profiles"
        | "connect_profile"
        | "send_key"
        | "open_link"
        | "run_command"
        | "read_inbox"
        | "show_inbox"
        | "hide_agent_panel"
        | "set_text_size"
        | "name_pane"
        | "list_folders"
        | "show_terminal_overview"
        | "show_agent_overview"
        | "list_forwards"
        | "add_forward"
        | "remove_forward"
        | "show_sidebar"
        | "hide_sidebar"
        | "show_page"
        | "resize_split"
        | "set_width"
        | "move_pane" => Answered::Carried,
        // On a folder, a group and a session that are there (`there`).
        "remove_folder" | "rename_folder" | "move_folder" | "fold_group" | "end_host_session"
        | "read_pane" | "list_host_sessions" | "read_agent" | "create_folder"
        | "move_to_folder" | "read_record" => Answered::Carried,
        // The gate answers these six itself, and makes the address of a
        // reference.
        "list_panes" | "wait_for" | "current_access" | "list_pane_rights" | "end_auto_mode"
        | "held_call" | "open_reference" => Answered::NotHere,
        "list_agent_sessions" | "resume_agent_session" => Answered::HeldBack,
        other => panic!("the walk does not say what {other} is answered with"),
    }
}

/// Puts what the call names into the window, so that it is carried out: the
/// lower of two folders, and a session without a pane.
fn there(setup: &mut Setup, tool: Tool) -> Tool {
    let mut lower = || {
        setup.workspace.update(setup.cx, |workspace, cx| {
            let mut made = |name| workspace.create_folder(name, None, cx).expect("made");
            let _ = made("upper");
            made("lower")
        })
    };
    match tool {
        Tool::RemoveFolder { .. } => Tool::RemoveFolder { folder: lower() },
        Tool::RenameFolder { name, .. } => Tool::RenameFolder {
            folder: lower(),
            name,
        },
        Tool::MoveFolder { up, .. } => Tool::MoveFolder {
            folder: lower(),
            up,
        },
        Tool::MoveToFolder { pane, .. } => Tool::MoveToFolder {
            pane,
            folder: Some(lower()),
        },
        Tool::FoldGroup { folded, .. } => Tool::FoldGroup {
            folder: Some(lower()),
            host: None,
            pane: None,
            folded,
        },
        other => other,
    }
}

/// Lets the window carry out a tool, announces the pane the core opened
/// for it as the core does, and holds the answer against `expected`.
fn call(setup: &mut Setup, name: &str) {
    let tool = there(setup, sample(name));
    assert_eq!(tool.name(), name, "the call for {name} is of another tool");
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.run_until_parked();
    let opened = setup.core.panes_opened.get();
    let there = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.pane_view(PaneId(opened)).is_some()
    });
    if !there {
        setup.announce(opened);
    }
    let answer = answer
        .try_recv()
        .unwrap_or_else(|_| panic!("{name}: no answer"));
    let code = answer.as_ref().err().map(|refusal| refusal.code);
    match expected(name) {
        Answered::Carried => assert_eq!(code, None, "{name} was refused: {answer:?}"),
        Answered::NotHere => assert_eq!(code, Some(RefusalCode::Invalid), "{name}: {answer:?}"),
        Answered::HeldBack => assert_eq!(code, Some(RefusalCode::Barred), "{name}: {answer:?}"),
    }
}

/// Pane 1 in a session that outlives it (so that it can be detached),
/// panes 2 and 3 beside it, pane 3 with the keyboard, and two profiles the
/// window knows. Nothing of the walk reaches the system's browser.
fn walk_setup(cx: &mut TestAppContext) -> (Setup<'_>, Rc<OpenedLinks>) {
    let mut setup = open_in_session(cx);
    setup.split_right(2);
    setup.split_right(3);
    setup
        .core
        .profiles
        .borrow_mut()
        .extend([build_box(), staging()]);
    *setup.core.on_host.borrow_mut() = vec![WITHOUT_PANE.to_owned()];
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.load_profiles(window, cx)
        });
    setup.cx.run_until_parked();
    setup.core.take();
    let links = links_opened(&mut setup);
    (setup, links)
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
/// "Vault": each tool is answered as `expected` says, the page stays, what
/// was typed stays, and the very same element has the keyboard after each
/// call. Fails for the tools that gave a pane the keyboard (`focus_pane`,
/// `open_pane`, `restore_pane`, `zoom_pane`, `show_agent_panel`, and
/// `minimize_pane`/`detach_pane` through the neighbour) if the check
/// `keyboard_stays_for_client` is taken out of `Workspace::activate`:
/// `activate` closes the page and focuses the pane.
#[gpui::test]
fn no_tool_of_a_client_closes_the_page_the_user_types_in_or_takes_the_keyboard(
    cx: &mut TestAppContext,
) {
    let (mut setup, _links) = walk_setup(cx);
    setup.core.vault.set(Some(VaultStatus::Locked));
    *setup.core.ways.borrow_mut() = vec![master_way()];
    setup.core.key.set(Some(READY));
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    type_into_vault_field(&mut setup, "vault-master", "not-a-real");
    let before = focused(&mut setup).expect("the field has the keyboard");
    let active = setup.active();
    let mut typed = "not-a-real".len();

    for name in Tool::NAMES {
        call(&mut setup, name);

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

/// Where the user's keyboard is while a walk runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seat {
    /// In pane 3.
    Pane,
    /// In the agent panel.
    Panel,
    /// In the inbox in the place of the panel.
    Inbox,
    /// In the sidebar.
    Sidebar,
    /// In the field for the name of pane 3, in its header.
    NameField,
}

/// Puts the keyboard where the user has it in this walk, by the user's own
/// means: pane 3 is the user's pane in every one of them.
fn sit(setup: &mut Setup, seat: Seat) {
    choose_in_sidebar(setup, SidebarEvent::PaneChosen(PaneId(3)));
    assert_eq!(setup.active(), Some(PaneId(3)));
    let (panel, inbox, sidebar) = setup.workspace.read_with(setup.cx, |workspace, _| {
        (
            workspace.agent_panel().clone(),
            workspace.inbox().clone(),
            workspace.sidebar().clone(),
        )
    });
    match seat {
        Seat::Pane => {}
        Seat::Panel => {
            if !panel_shown(setup) {
                bring_panel_out(setup);
            }
            setup
                .cx
                .update(|window, cx| gpui::Focusable::focus_handle(&panel, cx).focus(window, cx));
        }
        Seat::Inbox => {
            if !panel_shown(setup) {
                bring_panel_out(setup);
            }
            setup
                .cx
                .update(|window, cx| gpui::Focusable::focus_handle(&inbox, cx).focus(window, cx));
        }
        Seat::Sidebar => {
            if !sidebar_shown_now(setup) {
                setup.cx.dispatch_action(ToggleSidebar);
            }
            setup
                .cx
                .update(|window, cx| gpui::Focusable::focus_handle(&sidebar, cx).focus(window, cx));
        }
        Seat::NameField => setup.cx.simulate_keystrokes("ctrl-shift-r"),
    }
    setup.cx.run_until_parked();
}

/// The walk over every tool with the keyboard in `seat`: each tool is
/// answered as `expected` says, and after every call the user's next key
/// reaches what had the keyboard or, where the client took that out of
/// sight, nobody; never a pane the user was not in. Pane 3 stays the
/// user's pane or, where a client took it away, no pane is.
fn walk(cx: &mut TestAppContext, seat: Seat) {
    let (mut setup, _links) = walk_setup(cx);

    for name in Tool::NAMES {
        sit(&mut setup, seat);

        call(&mut setup, name);

        setup.core.take();
        setup.cx.simulate_input("x");
        // Enter as well where it is a key for a program: in the other
        // seats it is the user's own choice of a row or the end of a name.
        if seat == Seat::Pane {
            setup.cx.simulate_keystrokes("enter");
        }
        setup.cx.run_until_parked();
        let reached = panes_typed_into(&setup.core.take());
        match seat {
            Seat::Pane => assert!(
                reached.iter().all(|pane| *pane == 3),
                "{name}: the user's keys reached {reached:?}"
            ),
            _ => assert_eq!(
                reached,
                Vec::<u64>::new(),
                "{name} with the keyboard in {seat:?}: the user's keys reached a pane"
            ),
        }
        assert!(
            matches!(setup.active(), Some(PaneId(3)) | None),
            "{name} with the keyboard in {seat:?} made pane {:?} the user's",
            setup.active()
        );
    }
}

/// Fails like the walk above, and for `open_pane` if `Workspace::add_pane`
/// calls `activate` again in the place of `new_pane_arrived`.
#[gpui::test]
fn no_tool_of_a_client_brings_the_users_keys_into_another_pane(cx: &mut TestAppContext) {
    walk(cx, Seat::Pane);
}

/// Fails if `hide_agent_panel` or `show_inbox` hands the keyboard of the
/// panel to a pane again (`keep_users_place`).
#[gpui::test]
fn no_tool_of_a_client_brings_keys_for_the_agent_panel_into_a_pane(cx: &mut TestAppContext) {
    walk(cx, Seat::Panel);
}

#[gpui::test]
fn no_tool_of_a_client_brings_keys_for_the_inbox_into_a_pane(cx: &mut TestAppContext) {
    walk(cx, Seat::Inbox);
}

/// Fails if `hide_sidebar` hands the keyboard of the sidebar to the
/// active pane again for a client (`keep_users_place`).
#[gpui::test]
fn no_tool_of_a_client_brings_keys_for_the_sidebar_into_a_pane(cx: &mut TestAppContext) {
    walk(cx, Seat::Sidebar);
}

/// A name the user is typing for a pane is theirs: no tool ends the field
/// into a pane (`name_pane` of another pane included).
#[gpui::test]
fn no_tool_of_a_client_brings_keys_for_the_name_of_a_pane_into_a_pane(cx: &mut TestAppContext) {
    walk(cx, Seat::NameField);
}

/// Finding GF-H1 of the review of this branch. The user types the master
/// password; the pane they work in ends by itself (its program exits: the
/// agent in it chose the moment). The page stays, what was typed stays,
/// the same field has the keyboard, and the next keys go there. Fails if
/// `Workspace::hand_on_after` activates the neighbour of a pane the user
/// did not close.
#[gpui::test]
fn a_pane_that_ends_by_itself_does_not_close_the_page_the_user_types_in(cx: &mut TestAppContext) {
    let mut setup = open_vault_with(cx, VaultStatus::Locked, vec![master_way()]);
    assert_eq!(setup.active(), Some(PaneId(2)));
    type_into_vault_field(&mut setup, "vault-master", "not-a-real");
    let before = focused(&mut setup).expect("the field has the keyboard");

    // The program of the active pane ends; the window has the core close
    // the pane, and the core says it is closed.
    setup.event(Event::PaneExited {
        pane: PaneId(2),
        exit: Exit::Code(0),
    });
    assert!(setup
        .core
        .take()
        .contains(&Request::ClosePane { pane: PaneId(2) }));
    setup.event(Event::PaneClosed { pane: PaneId(2) });

    assert!(vault_view(&mut setup).is_some(), "the page went");
    assert_eq!(vault_typed(&mut setup), Some("not-a-real".len()));
    assert_eq!(focused(&mut setup), Some(before));
    setup.cx.simulate_input("rest");
    setup.cx.run_until_parked();
    assert!(!typed_into_a_pane(&setup.core.take()));
    assert_eq!(vault_typed(&mut setup), Some("not-a-realrest".len()));

    // The other pane ends as well, and with it the last one: still so.
    setup.event(Event::PaneClosed { pane: PaneId(1) });
    assert!(vault_view(&mut setup).is_some(), "the page went");
    assert_eq!(vault_typed(&mut setup), Some("not-a-realrest".len()));
}

/// Scenario A without a tool call: the user answers a prompt in pane 2,
/// blind, and the pane ends (its connection drops, somebody killed its
/// program). The rest of what they type reaches no pane; the neighbour is
/// the active pane now, and gets the keyboard by the user's own key.
/// Fails if `hand_on_after` gives the neighbour the keyboard.
#[gpui::test]
fn a_pane_that_ends_while_the_user_types_in_it_hands_the_keyboard_to_nobody(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.core.take();
    setup.cx.simulate_keystrokes("s e c");
    assert!(panes_typed_into(&setup.core.take())
        .iter()
        .all(|pane| *pane == 2));

    setup.event(Event::PaneExited {
        pane: PaneId(2),
        exit: Exit::Code(0),
    });
    setup.event(Event::PaneClosed { pane: PaneId(2) });

    setup.core.take();
    setup.cx.simulate_keystrokes("r e t enter");
    assert!(!typed_into_a_pane(&setup.core.take()));
    let note = notice_of(&mut setup).expect("the user is told");
    assert!(note.contains("Alt"), "{note}");
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.cx.simulate_keystrokes("alt-1");
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert_eq!(panes_typed_into(&setup.core.take()), [1]);
}

/// A pane the user closes hands the keyboard to its neighbour, as it
/// always did. Fails if `ask_before_closing` no longer marks the pane as
/// closed by the user (`close_for_user`).
#[gpui::test]
fn a_pane_the_user_closes_hands_the_keyboard_to_its_neighbour(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // The shell of the pane waits at its prompt: the key closes at once.
    setup.core.shell_waits.set(Some(Some(true)));
    setup.core.take();

    close_key(&mut setup);
    assert!(setup
        .core
        .take()
        .contains(&Request::ClosePane { pane: PaneId(2) }));
    setup.event(Event::PaneClosed { pane: PaneId(2) });

    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert_eq!(panes_typed_into(&setup.core.take()), [1]);
}

/// Finding GF-L3: the arrangement of the last run is put back when the
/// last awaited pane has come, which may be in the answer to a client's
/// call. It closes no page and takes no keyboard from one. Fails if
/// `arrange_as_saved` activates a pane while a page is open.
#[gpui::test]
fn putting_the_saved_arrangement_back_leaves_the_page_the_user_types_in(cx: &mut TestAppContext) {
    let mut setup = open_with_layout(cx, &["pane-1", "pane-2", "pane-3"], saved_layout());
    setup.announce(1);
    setup.announce(2);
    setup.core.vault.set(Some(VaultStatus::Locked));
    *setup.core.ways.borrow_mut() = vec![master_way()];
    choose_in_sidebar(&mut setup, SidebarEvent::VaultRequested);
    type_into_vault_field(&mut setup, "vault-master", "not-a-real");
    let before = focused(&mut setup).expect("the field has the keyboard");

    // The last pane of the saved arrangement comes.
    setup.announce(3);

    assert!(vault_view(&mut setup).is_some());
    assert_eq!(vault_typed(&mut setup), Some("not-a-real".len()));
    assert_eq!(focused(&mut setup), Some(before));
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

    // (A pane the user closes themselves hands the keyboard on as ever:
    // `a_pane_the_user_closes_hands_the_keyboard_to_its_neighbour`.)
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
