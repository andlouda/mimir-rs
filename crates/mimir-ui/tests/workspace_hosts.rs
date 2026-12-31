//! The workspace: SSH profiles, hosts, tmux sessions, forwards, uploads and hooks.
//! The core here is a stand-in that records requests and answers at once;
//! events are handed to the workspace the way the real core's events are.
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

#[gpui::test]
fn with_no_session_left_the_first_pane_gets_a_new_one(cx: &mut TestAppContext) {
    let setup = open_with_sessions(cx, &[], false);

    let requests = setup.core.take();

    assert_eq!(sessions_asked_for(&requests), [Some("pane-1".to_owned())]);
    // Which sessions there are was asked before the window opened: the
    // workspace asks for its panes right away, without a question first.
    assert!(matches!(requests.first(), Some(Request::OpenPane { .. })));
}

#[gpui::test]
fn sessions_that_are_still_there_are_shown_again(cx: &mut TestAppContext) {
    // Mimir was closed with three panes open; one session is a stranger's.
    let mut setup = open_with_sessions(cx, &["pane-2", "pane-10", "pane-7", "other"], false);

    let requests = setup.core.take();
    assert_eq!(
        sessions_asked_for(&requests),
        [
            Some("pane-2".to_owned()),
            Some("pane-7".to_owned()),
            Some("pane-10".to_owned())
        ],
        "in the order they were made, and only Mimir's own"
    );

    // A new pane gets a name that no session has had.
    for pane in 1..=3 {
        setup.announce(pane);
    }
    setup.cx.dispatch_action(SplitRight);
    assert_eq!(
        sessions_asked_for(&setup.core.take()),
        [Some("pane-11".to_owned())]
    );
}

#[gpui::test]
fn every_new_pane_gets_a_session_of_its_own(cx: &mut TestAppContext) {
    let mut setup = open_with_sessions(cx, &[], false);
    setup.announce(1);
    setup.core.take();

    setup.cx.dispatch_action(SplitRight);
    setup.announce(2);
    setup.cx.dispatch_action(SplitDown);

    assert_eq!(
        sessions_asked_for(&setup.core.take()),
        [Some("pane-2".to_owned()), Some("pane-3".to_owned())]
    );
}

#[gpui::test]
fn without_tmux_panes_open_all_the_same_and_the_user_is_told_once(cx: &mut TestAppContext) {
    let mut setup = open_with_sessions(cx, &[], true);

    let requests = setup.core.take();
    assert_eq!(
        sessions_asked_for(&requests),
        [Some("pane-1".to_owned()), None],
        "the pane is asked for again without a session"
    );
    let notice = setup
        .workspace
        .read_with(setup.cx, |workspace, _| {
            workspace.notice().map(str::to_owned)
        })
        .expect("a notice");
    assert!(notice.contains("tmux"), "{notice}");

    // From then on nobody asks for sessions any more.
    setup.announce(1);
    setup.cx.dispatch_action(SplitRight);
    assert_eq!(sessions_asked_for(&setup.core.take()), [None]);
}

#[gpui::test]
fn the_sidebar_shows_the_branch_or_worktree_of_a_pane_and_its_title_where_none_is_known(
    cx: &mut TestAppContext,
) {
    let mut setup = open_three(cx);
    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some("vim notes.txt".into()),
    });
    // Two panes that would look alike are told apart by their numbers:
    // nothing else differs between them.
    let titles = [
        (1, "vim notes.txt".to_owned()),
        (2, "Shell #2".to_owned()),
        (3, "Shell #3".to_owned()),
    ];
    assert_eq!(sidebar_of(&mut setup).0, titles);

    *setup.core.branches.borrow_mut() = vec![
        on_branch(1, "feature/login"),
        PaneBranch {
            pane: PaneId(2),
            head: GitHead {
                at: GitAt::Branch {
                    name: "fix/crash".to_owned(),
                },
                worktree: Some("hotfix".to_owned()),
            },
            top: None,
        },
        PaneBranch {
            pane: PaneId(3),
            head: GitHead {
                at: GitAt::Detached {
                    commit: "1a2b3c4".to_owned(),
                },
                worktree: None,
            },
            top: None,
        },
        // A pane the window does not have is not shown.
        on_branch(9, "elsewhere"),
    ];
    a_branch_round(&mut setup);

    assert_eq!(
        sidebar_of(&mut setup).0,
        [
            (1, "feature/login".to_owned()),
            (2, "worktree hotfix".to_owned()),
            (3, "detached at 1a2b3c4".to_owned()),
        ]
    );
    // The header of the pane says its title, as before, and so is the
    // gate told: the branch is the user's view and no tool's.
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("vim notes.txt"));
    assert_eq!(panes_for_the_gate(&mut setup)[0].title, "vim notes.txt");
    assert_eq!(
        setup.workspace.read_with(setup.cx, |workspace, _| {
            workspace.pane_branch(PaneId(1))
        }),
        Some("feature/login".to_owned())
    );

    // What is said about the pane follows the branch as it follows a
    // title: an isolated pane shows its branch, and that it is isolated,
    // with the tag that never gives way (docs/SPEC.md, "Isolierte Panes").
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(
        sidebar_of(&mut setup).0[2],
        (3, "detached at 1a2b3c4".to_owned())
    );
    assert!(
        row_tags(&mut setup, 3).contains(&ISOLATED_TAG.to_owned()),
        "{:?}",
        row_tags(&mut setup, 3)
    );
    setup.cx.dispatch_action(ToggleIsolation);
    confirm_lift(&mut setup);

    // The core cannot say any more: the rows show their titles again.
    *setup.core.branches.borrow_mut() = Vec::new();
    a_branch_round(&mut setup);
    assert_eq!(sidebar_of(&mut setup).0, titles);
}

#[gpui::test]
fn a_hostile_title_is_shown_as_cleaned_data_and_cut(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some("  ok\u{202e}gnp.exe\u{200b}\u{1b}[2J\u{7}  ".into()),
    });
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("okgnp.exe[2J"));
    let long = "w".repeat(200);
    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some(long),
    });
    let shown = heading_of(&mut setup, 1).unwrap();
    assert_eq!(shown.chars().count(), workspace::MAX_SHOWN_TITLE);
    assert!(shown.ends_with('…'), "{shown}");
    // A title of nothing but such characters is none.
    *setup.core.foregrounds.borrow_mut() = vec![in_front(1, Some("bash"), None)];
    a_branch_round(&mut setup);
    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some("\u{200b}\u{202e} \u{1b}".into()),
    });
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("bash"));
    assert_eq!(
        workspace::shown_title("a\u{2066}b\u{e0041}c").as_deref(),
        Some("abc")
    );
}

#[gpui::test]
fn a_pane_on_a_host_names_its_host_in_the_header_and_not_in_the_row(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    let host = build_box().label();
    // Over SSH with tmux the program in the pane sets no title (its TERM
    // is tmux's): the core says what runs there instead.
    *setup.core.foregrounds.borrow_mut() = vec![in_front(3, Some("cargo"), Some("api"))];
    a_branch_round(&mut setup);

    let header = heading_of(&mut setup, 3).unwrap();
    assert_eq!(header, format!("cargo · api · {host}"));
    let row = sidebar_of(&mut setup)
        .0
        .into_iter()
        .find(|(pane, _)| *pane == 3)
        .expect("a row")
        .1;
    assert_eq!(row, "cargo · api");
    // A pane of this machine names no host; beside pane 2, which says the
    // same, it carries its number.
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("Shell #1"));
}

#[gpui::test]
fn the_layout_names_the_sessions_where_their_panes_stand(cx: &mut TestAppContext) {
    let mut setup = open_with_sessions(cx, &[], false);
    setup.announce(1);
    setup.cx.dispatch_action(SplitRight);
    setup.announce(2);
    setup.cx.dispatch_action(SplitDown);
    setup.announce(3);
    setup.cx.dispatch_action(MinimizePane);
    assert_eq!(setup.shape(), "[1 2]");

    let layout = layout_of(&mut setup);

    assert_eq!(layout.version, mimir_ui::layout::VERSION);
    // The minimised pane stands where it comes back to.
    assert_eq!(sessions_shape(&layout.tree), "[pane-1 {pane-2 pane-3}]");
    assert_eq!(layout.minimized, ["pane-3"]);
    assert_eq!(layout.sidebar_width, mimir_ui::theme::SIDEBAR_WIDTH);
    assert!(layout.sidebar_shown);
}

#[gpui::test]
fn a_saved_layout_puts_the_sessions_back_where_they_were(cx: &mut TestAppContext) {
    let mut setup = open_with_layout(cx, &["pane-1", "pane-2", "pane-3"], saved_layout());
    for pane in 1..=3 {
        setup.announce(pane);
    }

    // The minimised pane is minimised again, and the sidebar is put away as
    // it was.
    assert_eq!(setup.shape(), "[1 2]");
    assert_eq!(minimised(&mut setup), [3]);
    assert_eq!(minimised_in_the_sidebar(&mut setup), [3]);
    let shown = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.sidebar_shown());
    assert!(!shown);
    // A pane that is shown has the keyboard.
    let active = setup.active().expect("a pane has the keyboard");
    assert!(active == PaneId(1) || active == PaneId(2));
    // The panes have the sizes of the last run: pane 1 a quarter of the
    // width.
    let (left, right) = (setup.pane_bounds(1), setup.pane_bounds(2));
    let whole = right.right() - left.left();
    assert!(near(left.size.width, whole * 0.25), "{left:?} of {whole:?}");

    // What the workspace reports is what it was given.
    assert_eq!(layout_of(&mut setup), saved_layout());
    // Brought back, the pane stands where it stood, and the sidebar comes
    // back as narrow as it was.
    setup.cx.dispatch_action(RestorePane);
    assert_eq!(setup.shape(), "[1 {2 3}]");
    setup.cx.dispatch_action(ToggleSidebar);
    assert_eq!(setup.pane_bounds(1).left(), px(140.));
}

#[gpui::test]
fn sessions_a_layout_does_not_know_are_shown_and_ones_that_are_gone_are_left_out(
    cx: &mut TestAppContext,
) {
    // pane-2 has ended since the last run, and pane-9 is new.
    let mut setup = open_with_layout(cx, &["pane-1", "pane-3", "pane-9"], saved_layout());
    for pane in 1..=3 {
        setup.announce(pane);
    }

    // pane-1 is pane 1, pane-3 is pane 2 and minimised, pane-9 is pane 3
    // and stands at the end.
    assert_eq!(minimised(&mut setup), [2]);
    assert_eq!(setup.shape(), "[1 3]");
    assert_eq!(
        sessions_shape(&layout_of(&mut setup).tree),
        "[pane-1 pane-3 pane-9]"
    );
}

#[gpui::test]
fn a_layout_waits_until_every_session_has_its_pane(cx: &mut TestAppContext) {
    let mut setup = open_with_layout(cx, &["pane-1", "pane-2", "pane-3"], saved_layout());

    // Two of three panes are there: nothing is arranged yet, and what the
    // workspace reports is still the layout it was given, so that nobody
    // writes a half-way arrangement over the saved one.
    setup.announce(1);
    setup.announce(2);
    assert_eq!(minimised(&mut setup), [] as [u64; 0]);
    assert_eq!(layout_of(&mut setup), saved_layout());

    setup.announce(3);
    assert_eq!(minimised(&mut setup), [3]);
    assert_eq!(setup.shape(), "[1 2]");
}

#[gpui::test]
fn the_ssh_row_of_the_sidebar_shows_the_profiles_the_core_keeps(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let panes_began = setup.pane_bounds(1).left();
    setup.core.profiles.borrow_mut().push(build_box());
    assert!(!ssh_shown(&mut setup));

    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);

    assert!(ssh_shown(&mut setup));
    assert_eq!(setup.core.take(), [Request::ListProfiles {}]);
    assert_eq!(
        ssh_rows(&mut setup),
        (SshView::List, vec!["Build box".to_owned()])
    );
    let page = setup
        .cx
        .debug_bounds("ssh-page")
        .expect("the page was painted");
    assert_eq!(page.left(), panes_began, "where the panes were");
    let hidden = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.pane_bounds(PaneId(1)));
    assert_eq!(hidden, None);
    // What is typed now is not input for a program.
    setup.cx.simulate_keystrokes("x");
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn the_key_for_ssh_opens_the_page_and_escape_goes_back_to_the_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    setup.cx.simulate_keystrokes("ctrl-shift-s");
    assert!(ssh_shown(&mut setup));
    setup.core.take();

    setup.cx.simulate_keystrokes("escape");
    assert!(!ssh_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.cx.simulate_keystrokes("x");
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(2),
            bytes: b"x".to_vec()
        }]
    );
}

#[gpui::test]
fn a_new_profile_is_saved_by_the_core_and_then_listed(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    setup.core.take();

    press(&mut setup, "ssh-new");
    type_into_ssh_field(&mut setup, "name", "Lab");
    type_into_ssh_field(&mut setup, "host", "lab.example.org");
    type_into_ssh_field(&mut setup, "user", "ops");
    // Enter in a field saves.
    setup.cx.simulate_keystrokes("enter");
    setup.cx.run_until_parked();

    let expected = SshProfile {
        name: "Lab".to_owned(),
        host: "lab.example.org".to_owned(),
        user: "ops".to_owned(),
        ..SshProfile::default()
    };
    assert_eq!(
        setup.core.take(),
        [
            Request::SaveProfile {
                profile: Box::new(expected)
            },
            // The list is the core's: it is asked for again.
            Request::ListProfiles {},
        ]
    );
    assert_eq!(
        ssh_rows(&mut setup),
        (SshView::List, vec!["Lab".to_owned()])
    );
}

#[gpui::test]
fn a_profile_is_deleted_by_the_core_after_the_second_click(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.profiles.borrow_mut().push(build_box());
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    setup.core.take();
    let id = build_box().id;

    // The page names what a row offers by the place of the row.
    press(&mut setup, "ssh-delete-0");
    assert_eq!(setup.core.take(), [], "the first click only asks");
    press(&mut setup, "ssh-delete-yes-0");

    assert_eq!(
        setup.core.take(),
        [Request::DeleteProfile { id }, Request::ListProfiles {}]
    );
    assert_eq!(ssh_rows(&mut setup), (SshView::List, vec![]));
}

/// Fails if a list of profiles that did not come is called a pane that could
/// not be opened, as it was: nobody asked for a pane.
#[gpui::test]
fn profiles_that_were_not_listed_are_not_called_a_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.profiles_busy.set(true);
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);

    let notice = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.notice().map(str::to_owned)
    });
    assert_eq!(
        notice.as_deref(),
        Some("That did not work: too many requests wait")
    );
}

#[gpui::test]
fn profiles_the_core_could_not_hand_out_are_not_passed_over_in_silence(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.profiles.borrow_mut().push(build_box());
    setup.core.profiles_damaged.set(2);

    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);

    let notice = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.notice().map(str::to_owned)
    });
    let notice = notice.expect("the user is told");
    assert!(notice.contains('2'), "{notice}");
    assert_eq!(
        ssh_rows(&mut setup),
        (SshView::List, vec!["Build box".to_owned()])
    );
}

#[gpui::test]
fn the_sidebar_lists_the_profiles_without_a_pane_and_choosing_one_connects(
    cx: &mut TestAppContext,
) {
    let mut setup = with_two_profiles(cx);
    // By name, or by user and host where there is no name.
    assert_eq!(
        profiles_without_a_pane(&mut setup),
        ["Build box", "deploy@staging.example.org"]
    );

    choose_in_sidebar(
        &mut setup,
        SidebarEvent::ConnectRequested {
            profile: build_box().id,
        },
    );

    // One step from the sidebar: the page "SSH" is not needed for it.
    assert_eq!(
        setup.core.take(),
        [Request::OpenSshPane {
            profile: build_box().id,
            session: None,
            columns: 80,
            rows: 24,
            for_client: false,
            isolated: false,
        }]
    );
    assert!(!ssh_shown(&mut setup));
    setup.announce(3);
    assert_eq!(setup.active(), Some(PaneId(3)));
    // The host has a pane now and stands with the hosts; only the other
    // profile is left among those without one.
    assert_eq!(
        profiles_without_a_pane(&mut setup),
        ["deploy@staging.example.org"]
    );
    let hosts: Vec<String> = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let overview = workspace.sidebar().read(cx).overview();
        overview
            .hosts
            .iter()
            .map(|host| host.host.clone())
            .collect()
    });
    assert!(hosts.contains(&"Build box".to_owned()), "{hosts:?}");
}

#[gpui::test]
fn a_profile_is_back_among_those_without_a_pane_when_its_last_pane_is_gone(
    cx: &mut TestAppContext,
) {
    let mut setup = with_two_profiles(cx);
    choose_in_sidebar(
        &mut setup,
        SidebarEvent::ConnectRequested {
            profile: build_box().id,
        },
    );
    setup.announce(3);
    assert_eq!(
        profiles_without_a_pane(&mut setup),
        ["deploy@staging.example.org"]
    );

    // Its shell ends: the pane closes, and the host has none any more.
    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Code(0),
    });
    setup.event(Event::PaneClosed { pane: PaneId(3) });

    assert_eq!(
        profiles_without_a_pane(&mut setup),
        ["Build box", "deploy@staging.example.org"]
    );
}

#[gpui::test]
fn asking_twice_to_connect_before_the_core_answers_opens_one_pane(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);
    setup.core.host_pane_hangs.set(true);
    let ask = SidebarEvent::ConnectRequested {
        profile: build_box().id,
    };

    // Enter held down asks again and again.
    choose_in_sidebar(&mut setup, ask.clone());
    choose_in_sidebar(&mut setup, ask.clone());
    choose_in_sidebar(&mut setup, ask);

    let asked = setup.core.take();
    assert_eq!(asked.len(), 1, "{asked:?}");
    // Another profile is not held up by that.
    choose_in_sidebar(
        &mut setup,
        SidebarEvent::ConnectRequested {
            profile: staging().id,
        },
    );
    assert_eq!(setup.core.take().len(), 1);
}

#[gpui::test]
fn the_sidebar_follows_the_profiles_the_core_keeps(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);

    // A profile is deleted on the page "SSH": it leaves the sidebar too.
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    setup.core.profiles.borrow_mut().remove(0);
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.load_profiles(window, cx)
        });
    setup.cx.run_until_parked();

    assert_eq!(
        profiles_without_a_pane(&mut setup),
        ["deploy@staging.example.org"]
    );
    // A profile that is not there cannot be connected to.
    setup.core.take();
    choose_in_sidebar(
        &mut setup,
        SidebarEvent::ConnectRequested {
            profile: build_box().id,
        },
    );
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn what_was_typed_into_a_profile_is_still_there_after_another_page(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-new");
    type_into_ssh_field(&mut setup, "host", "half.typed");

    choose_in_sidebar(&mut setup, SidebarEvent::SettingsRequested);
    assert!(!ssh_shown(&mut setup));
    assert!(settings_shown(&mut setup));
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);

    assert!(ssh_shown(&mut setup));
    assert!(!settings_shown(&mut setup));
    assert_eq!(ssh_field(&mut setup, SshField::Host), "half.typed");
}

#[gpui::test]
fn choosing_a_pane_in_the_sidebar_leaves_the_ssh_page(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);

    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(1)));

    assert!(!ssh_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(1)));
    assert!(setup.cx.debug_bounds("ssh-page").is_none());
}

#[gpui::test]
fn connect_opens_a_pane_on_the_host_of_the_profile(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.profiles.borrow_mut().push(build_box());
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    setup.core.take();
    let id = build_box().id;

    press(&mut setup, "ssh-connect-0");

    assert_eq!(
        setup.core.take(),
        [Request::OpenSshPane {
            profile: id,
            session: None,
            columns: 80,
            rows: 24,
            for_client: false,
            isolated: false,
        }]
    );
    setup.announce(3);
    // The pane is to be seen and has the keyboard; the page made room.
    assert!(!ssh_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(3)));
    assert!(setup.pane_bounds(3).size.width > px(0.));
    // The sidebar lists it under its host, after this machine's panes.
    let hosts = hosts_of_the_sidebar(&mut setup);
    assert_eq!(hosts.len(), 2, "{hosts:?}");
    assert_eq!(hosts[0].1, [1, 2]);
    assert_eq!(hosts[1], ("Build box".to_owned(), vec![3]));
    // What is typed goes to the program on the host.
    setup.cx.simulate_keystrokes("x");
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(3),
            bytes: b"x".to_vec()
        }]
    );
}

#[gpui::test]
fn a_connection_that_cannot_be_started_is_said_and_the_page_stays(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.profiles.borrow_mut().push(build_box());
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    setup.core.opening_fails.set(true);

    press(&mut setup, "ssh-connect-0");

    assert!(ssh_shown(&mut setup));
    let notice = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.notice().map(str::to_owned)
    });
    assert!(notice
        .expect("the user is told")
        .contains("ssh was not found"));
    // The profile can be tried again.
    let connecting = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let page = workspace.ssh_page().expect("the page exists").read(cx);
        page.rows()[0].connecting
    });
    assert!(!connecting);
}

#[gpui::test]
fn the_panes_of_a_host_leave_the_sidebar_with_the_last_of_them(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.profiles.borrow_mut().push(build_box());
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-connect-0");
    setup.announce(3);
    assert_eq!(hosts_of_the_sidebar(&mut setup).len(), 2);

    setup.event(Event::PaneClosed { pane: PaneId(3) });

    let hosts = hosts_of_the_sidebar(&mut setup);
    assert_eq!(hosts.len(), 1, "{hosts:?}");
    assert_eq!(hosts[0].1, [1, 2]);
}

#[gpui::test]
fn a_pane_on_a_host_whose_connection_failed_stays_and_says_how_it_ended(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup.event(Event::Output {
        pane: PaneId(3),
        bytes: b"dev@10.0.0.5: Permission denied (publickey).\r\n".to_vec(),
    });

    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Code(255),
    });

    // Nothing is closed: what ssh said is the only place that says why.
    assert_eq!(setup.core.take(), []);
    assert!(setup.pane_bounds(3).size.width > px(0.));
    assert!(setup.row(3, 0).contains("Permission denied"));
    // The sidebar says that it has ended, and how.
    let (rows, _) = sidebar_of(&mut setup);
    let label = &rows.iter().find(|(pane, _)| *pane == 3).expect("listed").1;
    assert!(label.contains("255"), "{label}");
    // Closing it is the user's, with the key for it.
    setup.cx.dispatch_action(ClosePane);
    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(3) }]);
}

#[gpui::test]
fn a_pane_whose_connection_was_not_made_says_in_mimirs_words_what_happened_and_what_to_do(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    let failure = ConnectFailure::LoginRefused {
        methods: vec![AuthMethod::PublicKey],
        way: SshAuth::Key,
    };
    not_reached(
        &mut setup,
        b"dev@10.0.0.5: Permission denied (publickey).\r\n",
        failure.clone(),
    );

    // Mimir's own words, as the texts in the language of the window have
    // them: what happened, what the host allows, what to do, and that
    // ssh's words stand below.
    let shown = unreached_words(&mut setup, 3).expect("Mimir's words are shown");
    let expected = mimir_ui::connect_failure::words(&failure, "en").lines();
    assert_eq!(shown, expected);
    assert_eq!(
        shown[0],
        mimir_ui::text("connect_failure.login_refused", "en")
    );
    assert!(
        shown.iter().all(|line| !line.starts_with("ssh:")),
        "{shown:?}"
    );
    // In the pane, between its header and its terminal.
    let line = setup
        .cx
        .debug_bounds("pane-unreached-3")
        .expect("the line is painted");
    let header = setup.header_bounds(3);
    let pane = setup.pane_bounds(3);
    assert!(
        line.top() >= header.bottom() - px(1.),
        "{line:?} {header:?}"
    );
    assert!(line.bottom() <= pane.bottom(), "{line:?} {pane:?}");
    // ssh's own words are still in the pane as they were.
    assert!(setup.row(3, 0).contains("Permission denied"));
    // The pane stands and nothing goes to the core.
    assert_eq!(setup.core.take(), []);
    // The other panes say nothing of the kind.
    assert_eq!(unreached_words(&mut setup, 1), None);
    assert!(setup.cx.debug_bounds("pane-unreached-1").is_none());

    // The words go with the pane.
    setup.cx.dispatch_action(ClosePane);
    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(3) }]);
    setup.event(Event::PaneClosed { pane: PaneId(3) });
    assert_eq!(unreached_words(&mut setup, 3), None);
}

#[gpui::test]
fn a_host_key_that_changed_is_said_with_the_fingerprint_and_nothing_to_accept_it(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    let fingerprint = "SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s";
    let failure = ConnectFailure::HostKeyChanged {
        fingerprint: HostKeyFingerprint::parse(fingerprint),
        told_by: mimir_proto::ssh::KeyToldBy::Handed,
        hop: None,
    };
    not_reached(
        &mut setup,
        b"@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\r\n\
          Host key verification failed.\r\n",
        failure.clone(),
    );

    let shown = unreached_words(&mut setup, 3).expect("Mimir's words are shown");
    assert_eq!(
        shown,
        mimir_ui::connect_failure::words(&failure, "en").lines()
    );
    assert!(
        shown.iter().any(|line| line.contains(fingerprint)),
        "{shown:?}"
    );
    assert!(setup
        .cx
        .debug_bounds("pane-unreached-fingerprint-3")
        .is_some());
    // Refusing is all that happens by itself: no button in the line that
    // accepts anything, nothing sent, and nothing put into the clipboard.
    // What the line leads to is the test below.
    assert!(setup.cx.debug_bounds("pane-unreached-button-3").is_none());
    assert_eq!(setup.core.take(), []);
    assert_eq!(setup.cx.read_from_clipboard(), None);
}

/// The page "Known hosts" from the line of a pane whose host sent another
/// key (owner's decision D12): the window asks the core, hands on the
/// user's word with the end of the new fingerprint, reads again whatever
/// came of it, and connects again only once no old entry is left.
#[gpui::test]
fn a_changed_host_key_leads_to_its_old_entry_and_on_to_a_new_connection(cx: &mut TestAppContext) {
    let print = |text: &str| HostKeyFingerprint::parse(text).expect("its form");
    let sent = print("SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s");
    let old = print("SHA256:OEaftQOTYgiiV5C8cxFx/Fzjgx0qqRsd3x9irWGayPY");
    let changed = |old: Vec<mimir_proto::ssh::KnownHostKey>| Response::ChangedHostKey {
        host: "10.0.0.5".to_owned(),
        sent: sent.clone(),
        told_by: mimir_proto::ssh::KeyToldBy::Handed,
        old,
        complete: true,
    };
    let entry = mimir_proto::ssh::KnownHostKey {
        file: "/home/dev/.local/share/mimir-rs/known_hosts".to_owned(),
        own: true,
        line: 4,
        names: vec!["10.0.0.5".to_owned()],
        host: Some("10.0.0.5".to_owned()),
        kind: "ssh-ed25519".to_owned(),
        fingerprint: old.clone(),
    };
    let mut setup = open_two(cx);
    not_reached(
        &mut setup,
        b"Host key verification failed.\r\n",
        ConnectFailure::HostKeyChanged {
            fingerprint: Some(sent.clone()),
            told_by: mimir_proto::ssh::KeyToldBy::Handed,
            hop: None,
        },
    );
    *setup.core.changed_key.borrow_mut() = Some(changed(vec![entry]));
    // Tall enough for the whole page.
    setup.cx.simulate_resize(gpui::size(px(1200.), px(3000.)));
    setup.core.take();

    press(&mut setup, "pane-host-key-3");

    assert_eq!(
        setup.core.take(),
        [
            Request::KnownHosts {},
            Request::ChangedHostKey { pane: PaneId(3) }
        ]
    );
    assert!(painted(&mut setup, "known-hosts-old-0"));
    assert!(
        !painted(&mut setup, "known-hosts-connect"),
        "not while an old entry stands"
    );

    // Something else typed: nothing goes to the core.
    press(&mut setup, "known-hosts-typed");
    setup.cx.simulate_input("xxxxxxxx");
    press(&mut setup, "known-hosts-remove-0");
    assert_eq!(setup.core.take(), []);
    assert!(painted(&mut setup, "known-hosts-mismatch"));

    // The end of the new fingerprint: the core is asked for that one entry.
    // It refuses, which is said, and the files are read again.
    press(&mut setup, "known-hosts-typed");
    setup.cx.dispatch_action(mimir_ui::text_field::SelectAll);
    setup.cx.simulate_input("Cvj3tD2s");
    *setup.core.removed_key.borrow_mut() = Some(Response::Error {
        code: ErrorCode::Invalid,
        message: "the line does not hold the key".into(),
    });
    press(&mut setup, "known-hosts-remove-0");
    let remove = Request::RemoveHostKey {
        pane: PaneId(3),
        line: 4,
        old,
        sent: sent.clone(),
        typed: "Cvj3tD2s".to_owned(),
    };
    let reads = [
        Request::KnownHosts {},
        Request::ChangedHostKey { pane: PaneId(3) },
    ];
    let mut asked = vec![remove.clone()];
    asked.extend(reads.clone());
    assert_eq!(setup.core.take(), asked);
    assert!(painted(&mut setup, "known-hosts-problem"));

    // Done this time: no old entry is left, and the way on is a new
    // connection, where `ssh` asks about the new key.
    *setup.core.removed_key.borrow_mut() = Some(Response::Done);
    *setup.core.changed_key.borrow_mut() = Some(changed(Vec::new()));
    press(&mut setup, "known-hosts-remove-0");
    assert_eq!(setup.core.take(), asked);
    assert!(!painted(&mut setup, "known-hosts-problem"));
    press(&mut setup, "known-hosts-connect");
    let asked = setup.core.take();
    assert!(
        asked.iter().any(|request| matches!(
            request,
            Request::OpenSshPane { profile, session: None, .. } if *profile == build_box().id
        )),
        "{asked:?}"
    );
    assert!(asked.contains(&Request::ClosePane { pane: PaneId(3) }));
}

/// Without a fingerprint there is nothing to compare, and no way to the
/// removal; a connection that failed for another reason has none either.
#[gpui::test]
fn only_a_changed_key_with_its_fingerprint_leads_to_the_old_entry(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    not_reached(
        &mut setup,
        b"Host key verification failed.\r\n",
        ConnectFailure::HostKeyChanged {
            fingerprint: None,
            told_by: mimir_proto::ssh::KeyToldBy::Terminal,
            hop: None,
        },
    );
    assert!(painted(&mut setup, "pane-unreached-3"));
    assert!(!painted(&mut setup, "pane-host-key-3"));

    setup.event(Event::PaneUnreached {
        pane: PaneId(3),
        failure: ConnectFailure::PortClosed,
    });
    assert!(!painted(&mut setup, "pane-host-key-3"));
}

/// From the page "SSH" the page is about no host whose key changed, and
/// Escape leads back to the panes.
#[gpui::test]
fn the_page_ssh_leads_to_the_known_hosts(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    setup.core.take();
    *setup.core.known_hosts.borrow_mut() = Some(Response::KnownHosts {
        own_file: Some("/home/dev/.local/share/mimir-rs/known_hosts".into()),
        own_check: Default::default(),
        own_digest: None,
        own: Vec::new(),
        other_lines: 0,
        others: Vec::new(),
        unread: Vec::new(),
    });

    press(&mut setup, "ssh-known-hosts");

    assert_eq!(setup.core.take(), [Request::KnownHosts {}]);
    assert!(painted(&mut setup, "known-hosts-page"));
    assert!(painted(&mut setup, "known-hosts-own-none"));
    assert!(!painted(&mut setup, "known-hosts-changed"));
    assert!(!ssh_shown(&mut setup));

    setup.cx.simulate_keystrokes("escape");
    assert!(!painted(&mut setup, "known-hosts-page"));
    assert!(setup.active().is_some());
}

/// In a small pane the words take at most half of it, so that what ssh
/// said stays in view below them.
#[gpui::test]
fn the_words_about_a_failed_connection_take_at_most_half_of_a_small_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let failure = ConnectFailure::HostKeyChanged {
        fingerprint: HostKeyFingerprint::parse(
            "SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s",
        ),
        told_by: mimir_proto::ssh::KeyToldBy::Terminal,
        hop: None,
    };
    not_reached(&mut setup, b"Host key verification failed.\r\n", failure);
    setup.cx.simulate_resize(gpui::size(px(500.), px(320.)));
    setup.cx.run_until_parked();
    let pane = setup.pane_bounds(3);
    let words = setup
        .cx
        .debug_bounds("pane-unreached-3")
        .expect("Mimir's words are shown");
    assert!(
        f32::from(words.size.height) <= f32::from(pane.size.height) / 2. + 1.,
        "{words:?} in {pane:?}"
    );
}

#[gpui::test]
fn a_program_on_the_host_that_ended_badly_gets_no_words_about_the_connection(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup.event(Event::Output {
        pane: PaneId(3),
        bytes: b"dev@10.0.0.5: Permission denied (publickey).\r\n".to_vec(),
    });

    // The core says nothing about the connection: it stood.
    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Code(255),
    });

    assert_eq!(unreached_words(&mut setup, 3), None);
    assert!(setup.cx.debug_bounds("pane-unreached-3").is_none());
}

#[gpui::test]
fn a_pane_on_a_host_that_was_left_in_good_order_closes_like_any_other(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);

    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Code(0),
    });

    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(3) }]);
}

/// After a loss of the register a session nobody knows has no right, and one
/// Mimir made itself has. Fails if the window calls a session new that was
/// found running, or does not say it of one that was just made.
#[gpui::test]
fn the_window_says_of_a_session_on_a_host_whether_mimir_has_just_made_it(cx: &mut TestAppContext) {
    for resumed in [true, false] {
        let mut setup = open_two(cx);
        connect_to_build_box(&mut setup);
        let events = told(&mut setup);
        setup.event(Event::PaneKept {
            pane: PaneId(3),
            session: Some(SESSION_ON_HOST.to_owned()),
            resumed,
        });
        let named: Vec<bool> = events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                WorkspaceEvent::SessionNamed { pane, new, .. } if pane.0 == 3 => Some(*new),
                _ => None,
            })
            .collect();
        assert_eq!(named, [!resumed]);
    }
}

#[gpui::test]
fn a_pane_whose_session_on_the_host_is_over_closes_like_any_other(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: false,
    });

    // tmux does not say how the program of a session ended; that it has
    // ended is all there is to know.
    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Unknown,
    });

    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(3) }]);
}

#[gpui::test]
fn a_pane_that_lost_the_way_to_its_session_stays_and_says_so(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: false,
    });
    setup.event(Event::Output {
        pane: PaneId(3),
        bytes: b"\r\nlost the tmux session: its client ended\r\n".to_vec(),
    });

    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Lost,
    });

    // Nothing is closed: closing would end a session that still runs.
    assert_eq!(setup.core.take(), []);
    assert!(setup.pane_bounds(3).size.width > px(0.));
    let (rows, _) = sidebar_of(&mut setup);
    let label = &rows.iter().find(|(pane, _)| *pane == 3).expect("listed").1;
    let plain = &rows.iter().find(|(pane, _)| *pane == 1).expect("listed").1;
    assert_ne!(label, plain, "the sidebar says that this pane is cut off");
    assert!(!label.contains("ended"), "{label}");
}

#[gpui::test]
fn closing_a_pane_that_lost_its_session_says_that_the_session_runs_on(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    lost_on_build_box(&mut setup);

    // The user closes the pane: that ends nothing on the host.
    setup.cx.dispatch_action(ClosePane);
    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(3) }]);
    setup.event(Event::PaneClosed { pane: PaneId(3) });

    // Nobody is left thinking the program is gone with its pane: the
    // window names the session and the host it runs on.
    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains(SESSION_ON_HOST), "{notice}");
    assert!(notice.contains("Build box"), "{notice}");
    // It is something to know, not something that went wrong; what the
    // window said when the pane was cut off has made room for it.
    assert!(!says_a_failure(&mut setup));
}

#[gpui::test]
fn a_pane_that_is_closed_with_its_session_says_nothing_about_a_session_that_runs_on(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: false,
    });

    // The way to the session stands: closing the pane ends the session.
    // Its shell waits, so nothing is asked first.
    setup.core.shell_waits.set(Some(Some(true)));
    setup.cx.dispatch_action(ClosePane);
    setup.event(Event::PaneClosed { pane: PaneId(3) });

    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn a_lost_pane_that_is_taken_up_again_says_nothing_about_a_session_left_behind(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    lost_on_build_box(&mut setup);

    // Enter takes the session up again: a new pane takes the place of the
    // old one, which goes without a word about a session that runs on.
    setup.cx.simulate_keystrokes("enter");
    setup.cx.run_until_parked();
    setup.announce(4);
    setup.event(Event::PaneKept {
        pane: PaneId(4),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: true,
    });
    // The core closes the lost pane, as the window asked it to.
    setup.event(Event::PaneClosed { pane: PaneId(3) });

    let notice = notice_of(&mut setup).unwrap_or_default();
    assert!(!notice.contains(SESSION_ON_HOST), "{notice}");
    assert!(!notice.contains("without a pane"), "{notice}");
}

#[gpui::test]
fn a_pane_without_a_session_stays_when_nobody_says_how_it_ended(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: None,
        resumed: false,
    });

    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Unknown,
    });

    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn a_local_pane_that_did_not_get_into_its_session_stays_with_the_reason(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.event(Event::Output {
        pane: PaneId(2),
        bytes: b"cannot start the tmux session: no server\r\n".to_vec(),
    });

    setup.event(Event::PaneExited {
        pane: PaneId(2),
        exit: Exit::Lost,
    });

    // The reason is in the pane and nowhere else.
    assert_eq!(setup.core.take(), []);
    assert!(setup.row(2, 0).contains("cannot start"));
}

#[gpui::test]
fn a_pane_on_a_host_that_cannot_keep_its_session_says_so(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // `tmux` is on for a new profile, and the page says what that is for.
    assert!(build_box().tmux);
    connect_to_build_box(&mut setup);
    assert_eq!(notice_of(&mut setup), None, "nothing is known yet");

    // The host has no tmux: the pane works, and ends with the connection.
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: None,
        resumed: false,
    });

    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("tmux"), "{notice}");
    // It says which host, in the words the sidebar uses for it.
    assert!(notice.contains(&build_box().label()), "{notice}");
}

#[gpui::test]
fn a_host_that_keeps_no_session_is_named_also_if_that_is_heard_first(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.profiles.borrow_mut().push(build_box());
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    // The core's word about the pane overtakes its answer to the request:
    // the window does not know yet whose pane that is.
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: None,
        resumed: false,
    });
    assert_eq!(notice_of(&mut setup), None);

    press(&mut setup, "ssh-connect-0");
    setup.announce(3);

    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("tmux"), "{notice}");
}

#[gpui::test]
fn a_pane_that_is_kept_in_a_session_on_its_host_needs_no_word(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);

    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: false,
    });

    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn a_profile_that_asks_for_no_session_is_not_told_that_it_has_none(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.profiles.borrow_mut().push(SshProfile {
        tmux: false,
        ..build_box()
    });
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-connect-0");
    setup.announce(3);

    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: None,
        resumed: false,
    });

    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn a_host_without_tmux_is_offered_the_exact_command_with_its_name(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    build_box_without_tmux(&mut setup, Some(apt_offer()));

    assert_eq!(setup.core.tmux_offers_asked.get(), 1);
    assert_eq!(
        tmux_offer_of(&mut setup),
        Some((
            PaneId(3),
            build_box().label(),
            Some("sudo apt-get install tmux".to_owned())
        ))
    );
    // The window shows it, with the command and both answers.
    for shown in [
        "tmux-offer",
        "tmux-offer-command",
        "tmux-offer-install",
        "tmux-offer-decline",
    ] {
        assert!(setup.cx.debug_bounds(shown).is_some(), "{shown}");
    }
    // Asking installs nothing.
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn going_on_without_tmux_closes_the_offer_and_sends_nothing(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_without_tmux(&mut setup, Some(apt_offer()));

    press(&mut setup, "tmux-offer-decline");

    assert_eq!(tmux_offer_of(&mut setup), None);
    assert!(setup.cx.debug_bounds("tmux-offer").is_none());
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn installing_asks_the_core_to_install_tmux_for_that_pane_once(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_without_tmux(&mut setup, Some(apt_offer()));

    // Finding R30 of the seventh review: the offer comes by itself, and a
    // press that was on its way installs nothing. Fails where
    // `accept_tmux_offer` does not ask how long the offer has stood.
    setup.cx.update(|window, _| window.activate_window());
    setup.cx.run_until_parked();
    press(&mut setup, "tmux-offer-install");
    assert_eq!(setup.core.take(), []);
    let_the_question_be_read(&mut setup);
    press(&mut setup, "tmux-offer-install");

    assert_eq!(
        setup.core.take(),
        [Request::InstallTmux { pane: PaneId(3) }]
    );
    // The yes was for this one time: the offer is gone.
    assert_eq!(tmux_offer_of(&mut setup), None);
    // Under what was said about the host first, the window says where the
    // command runs and what a new pane on that host gets.
    setup
        .workspace
        .update(setup.cx, |workspace, cx| workspace.dismiss_notice(cx));
    setup.cx.run_until_parked();
    let note = notice_of(&mut setup).expect("the user is told");
    assert!(note.contains(&build_box().label()), "{note}");
    assert!(!says_a_failure(&mut setup));
}

#[gpui::test]
fn a_host_the_core_offers_nothing_for_shows_no_offer(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    build_box_without_tmux(&mut setup, None);

    assert_eq!(setup.core.tmux_offers_asked.get(), 1);
    assert_eq!(tmux_offer_of(&mut setup), None);
    assert!(setup.cx.debug_bounds("tmux-offer").is_none());
    // What the window said about the host stays.
    assert!(notice_of(&mut setup).is_some());
}

#[gpui::test]
fn a_profile_that_asks_for_no_session_is_offered_no_tmux(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.tmux_offer.borrow_mut() = Some(apt_offer());
    setup.core.profiles.borrow_mut().push(SshProfile {
        tmux: false,
        ..build_box()
    });
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-connect-0");
    setup.announce(3);

    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: None,
        resumed: false,
    });

    assert_eq!(setup.core.tmux_offers_asked.get(), 0);
    assert_eq!(tmux_offer_of(&mut setup), None);
}

#[gpui::test]
fn a_session_on_a_host_from_the_last_run_gets_its_pane_back_where_it_stood(
    cx: &mut TestAppContext,
) {
    let mut setup = open_with_host_sessions(
        cx,
        layout_with_host(),
        vec![left_on_build_box()],
        vec![build_box()],
    );

    // The pane is asked for by the name of its session, for its profile.
    let asked = setup.core.take();
    assert!(
        asked.contains(&Request::OpenSshPane {
            profile: build_box().id,
            session: Some(SESSION_ON_HOST.to_owned()),
            columns: 80,
            rows: 24,
            for_client: false,
            isolated: false,
        }),
        "{asked:?}"
    );
    setup.announce(1);
    setup.announce(2);

    // The local pane is 1, the one on the host 2: it stands at the left,
    // where the last run had it, and the next layout names it again.
    assert_eq!(setup.shape(), "[2 1]");
    assert_eq!(
        sessions_shape(&layout_of(&mut setup).tree),
        format!("[{SESSION_ON_HOST} pane-1]")
    );
    // The sidebar has it under its host, and nothing says that anything
    // went wrong.
    let hosts: Vec<String> = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let overview = workspace.sidebar().read(cx).overview();
        overview
            .hosts
            .iter()
            .map(|group| group.host.clone())
            .collect()
    });
    assert!(
        hosts.iter().any(|host| host.contains("Build box")),
        "{hosts:?}"
    );
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn a_pane_on_a_host_that_was_isolated_is_isolated_again_before_anybody_can_ask(
    cx: &mut TestAppContext,
) {
    let layout = mimir_ui::layout::Layout {
        isolated: vec![SESSION_ON_HOST.to_owned()],
        ..layout_with_host()
    };

    let mut setup =
        open_with_host_sessions(cx, layout, vec![left_on_build_box()], vec![build_box()]);

    // Known from the answer of the core, before the pane is even shown.
    assert_eq!(isolated(&mut setup), [2]);
    // And told with the request: if the host has lost the session, its new
    // shell keeps its history in no file (owner's decision D6).
    let told: Vec<bool> = setup
        .core
        .take()
        .iter()
        .filter_map(|request| match request {
            Request::OpenSshPane { isolated, .. } => Some(*isolated),
            _ => None,
        })
        .collect();
    assert_eq!(told, [true]);
    setup.announce(1);
    setup.announce(2);
    assert_eq!(isolated(&mut setup), [2]);
}

/// The same for an isolated pane that lost its session and comes back to
/// it, on a host and on this machine.
#[gpui::test]
fn an_isolated_pane_that_comes_back_says_so_to_the_core(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    lost_on_build_box(&mut setup);
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [3]);
    setup.core.take();
    setup.cx.simulate_keystrokes("enter");
    let asked = setup.core.take();
    assert!(
        matches!(
            asked.first(),
            Some(Request::OpenSshPane { isolated: true, .. })
        ),
        "{asked:?}"
    );
}

#[gpui::test]
fn an_isolated_pane_of_this_machine_that_comes_back_says_so_to_the_core(cx: &mut TestAppContext) {
    let mut setup = open_with_sessions(cx, &["pane-1"], false);
    setup.announce(1);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.event(Event::PaneExited {
        pane: PaneId(1),
        exit: Exit::Lost,
    });
    setup.core.take();
    setup.cx.simulate_keystrokes("enter");
    assert_eq!(
        setup.core.take(),
        [
            Request::ReopenPane {
                session: "pane-1".to_owned(),
                directory: None,
                columns: 80,
                rows: 24,
                isolated: true,
            },
            Request::ClosePane { pane: PaneId(1) }
        ]
    );
    // The new pane is isolated before anybody can ask for it.
    assert!(isolated(&mut setup).contains(&2), "the new pane");
}

#[gpui::test]
fn a_pane_that_came_back_to_a_session_that_was_gone_says_that_it_was_started_anew(
    cx: &mut TestAppContext,
) {
    let mut setup = open_with_host_sessions(
        cx,
        layout_with_host(),
        vec![left_on_build_box()],
        vec![build_box()],
    );
    setup.announce(1);
    setup.announce(2);
    let plain = label_of(&mut setup, 2);

    // The host lost the session; the pane has a new one of that name.
    setup.event(Event::PaneKept {
        pane: PaneId(2),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: false,
    });

    let label = label_of(&mut setup, 2);
    assert_ne!(label, plain);
    assert!(label.contains("anew"), "{label}");
    // Until the pane is used: then the user has seen it.
    setup.cx.simulate_keystrokes("x");
    assert_eq!(label_of(&mut setup, 2), plain);
}

#[gpui::test]
fn a_new_pane_on_a_host_is_not_said_to_be_started_anew(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    let plain = label_of(&mut setup, 3);

    // A session that was just made for a pane the user just opened.
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: false,
    });

    assert_eq!(label_of(&mut setup, 3), plain);
    // The layout names the pane by its session from now on, so that the
    // next run finds its place.
    let tree = sessions_shape(&layout_of(&mut setup).tree);
    assert!(tree.contains(SESSION_ON_HOST), "{tree}");
}

#[gpui::test]
fn a_session_whose_profile_is_gone_is_not_asked_for_and_the_user_is_told(cx: &mut TestAppContext) {
    // The profile was deleted; the session is still remembered.
    let mut setup = open_with_host_sessions(
        cx,
        layout_with_host(),
        vec![left_on_build_box()],
        Vec::new(),
    );

    let asked = setup.core.take();
    assert!(
        !asked
            .iter()
            .any(|request| matches!(request, Request::OpenSshPane { .. })),
        "{asked:?}"
    );
    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains('1'), "{notice}");
}

#[gpui::test]
fn enter_in_a_pane_that_lost_its_session_takes_the_session_up_again(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    lost_on_build_box(&mut setup);
    let before = setup.shape();
    // The user is told that the session may run on and how to get back.
    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("Enter"), "{notice}");

    setup.cx.simulate_keystrokes("enter");

    // Not input for a program nobody can reach: a pane in the same
    // session is asked for, and the lost one is closed. Closing it ends
    // no session, there is no way to one.
    assert_eq!(
        setup.core.take(),
        [
            takes_up_on_build_box(),
            Request::ClosePane { pane: PaneId(3) }
        ]
    );
    setup.announce(4);
    setup.event(Event::PaneClosed { pane: PaneId(3) });

    // The new pane stands where the lost one stood, under the same host.
    assert_eq!(setup.shape(), before.replace('3', "4"));
    assert!(!label_of(&mut setup, 4).contains("not reachable"));
    // The layout names the session once, by the pane that shows it now.
    let tree = sessions_shape(&layout_of(&mut setup).tree);
    assert_eq!(tree.matches(SESSION_ON_HOST).count(), 1, "{tree}");
}

#[gpui::test]
fn enter_in_a_pane_whose_first_connection_failed_takes_nothing_up(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    // `ssh` never got in: there is no session to come back to.
    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Code(255),
    });
    setup.core.take();

    setup.cx.simulate_keystrokes("enter");

    let asked = setup.core.take();
    assert!(
        !asked.iter().any(|request| matches!(
            request,
            Request::OpenSshPane { .. } | Request::OpenPane { .. }
        )),
        "{asked:?}"
    );
}

#[gpui::test]
fn a_lost_pane_of_this_machine_comes_back_to_its_session_too(cx: &mut TestAppContext) {
    let mut setup = open_with_sessions(cx, &["pane-1"], false);
    setup.announce(1);
    setup.core.take();
    // The tmux client of the pane was ended from outside; its session runs
    // on.
    setup.event(Event::PaneExited {
        pane: PaneId(1),
        exit: Exit::Lost,
    });
    assert_eq!(setup.core.take(), []);

    setup.cx.simulate_keystrokes("enter");

    assert_eq!(
        setup.core.take(),
        [
            Request::OpenPane {
                command: None,
                directory: None,
                session: Some("pane-1".to_owned()),
                columns: 80,
                rows: 24,
            },
            Request::ClosePane { pane: PaneId(1) }
        ]
    );
}

#[gpui::test]
fn a_session_on_a_host_that_no_pane_shows_stands_under_its_host(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    assert_eq!(setup.core.host_questions.get(), 0, "no host is reached yet");

    build_box_with_a_session_without_a_pane(&mut setup);

    // Asked once the connection stands: that is when a pane has its
    // session.
    assert!(setup.core.host_questions.get() >= 1);
    let listed = without_pane(&mut setup);
    let host = listed
        .iter()
        .find(|(host, _)| host.contains("Build box"))
        .expect("the host is listed");
    // The session the pane shows is not one without a pane.
    assert_eq!(host.1, [WITHOUT_PANE]);
    // This machine has none.
    assert!(listed
        .iter()
        .filter(|(host, _)| !host.contains("Build box"))
        .all(|(_, sessions)| sessions.is_empty()));
}

#[gpui::test]
fn choosing_a_session_without_a_pane_opens_a_pane_for_it_once(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_with_a_session_without_a_pane(&mut setup);
    let chosen = SidebarEvent::SessionOpenRequested {
        profile: build_box().id,
        session: WITHOUT_PANE.to_owned(),
    };

    // A held Enter asks more than once.
    choose_in_sidebar(&mut setup, chosen.clone());
    choose_in_sidebar(&mut setup, chosen);

    assert_eq!(
        setup.core.take(),
        [Request::OpenSshPane {
            profile: build_box().id,
            session: Some(WITHOUT_PANE.to_owned()),
            columns: 80,
            rows: 24,
            for_client: false,
            isolated: false,
        }]
    );
    setup.announce(4);
    // It has a pane now, under the same host, and is no longer listed as
    // without one.
    assert!(without_pane(&mut setup)
        .iter()
        .all(|(_, sessions)| sessions.is_empty()));
    assert!(sidebar_of(&mut setup).0.iter().any(|(pane, _)| *pane == 4));
}

#[gpui::test]
fn a_session_whose_pane_is_on_its_way_is_not_asked_for_again(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_with_a_session_without_a_pane(&mut setup);
    // The host is slow: the answer of the core is not there yet when the
    // user asks again.
    setup.core.host_pane_hangs.set(true);
    let chosen = SidebarEvent::SessionOpenRequested {
        profile: build_box().id,
        session: WITHOUT_PANE.to_owned(),
    };

    choose_in_sidebar(&mut setup, chosen.clone());
    choose_in_sidebar(&mut setup, chosen);

    let asked = setup.core.take();
    assert_eq!(asked.len(), 1, "{asked:?}");
    // And while it is on its way, it is not offered as a session without a
    // pane any more.
    assert!(without_pane(&mut setup)
        .iter()
        .all(|(_, sessions)| sessions.is_empty()));
}

#[gpui::test]
fn ending_a_session_without_a_pane_asks_the_core_and_looks_again(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_with_a_session_without_a_pane(&mut setup);
    let asked_before = setup.core.host_questions.get();
    // The core ends it: afterwards the host has one session less.
    *setup.core.on_host.borrow_mut() = vec![SESSION_ON_HOST.to_owned()];

    choose_in_sidebar(
        &mut setup,
        SidebarEvent::SessionEndRequested {
            profile: build_box().id,
            session: WITHOUT_PANE.to_owned(),
        },
    );

    assert_eq!(
        setup.core.take(),
        [Request::EndHostSession {
            profile: build_box().id,
            session: WITHOUT_PANE.to_owned(),
        }]
    );
    assert!(setup.core.host_questions.get() > asked_before);
    assert!(without_pane(&mut setup)
        .iter()
        .all(|(_, sessions)| sessions.is_empty()));
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn a_session_that_could_not_be_ended_stays_listed_and_the_user_is_told_why(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    build_box_with_a_session_without_a_pane(&mut setup);
    *setup.core.ending_fails.borrow_mut() =
        Some("there is no connection to the host of this profile".to_owned());

    choose_in_sidebar(
        &mut setup,
        SidebarEvent::SessionEndRequested {
            profile: build_box().id,
            session: WITHOUT_PANE.to_owned(),
        },
    );

    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("no connection"), "{notice}");
    let listed = without_pane(&mut setup);
    assert!(listed
        .iter()
        .any(|(_, sessions)| sessions == &[WITHOUT_PANE.to_owned()]));
}

#[gpui::test]
fn the_sessions_of_a_host_are_looked_at_again_when_one_of_its_panes_goes(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_with_a_session_without_a_pane(&mut setup);
    // A second pane of the same host.
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-connect-0");
    setup.announce(4);
    let asked_before = setup.core.host_questions.get();

    setup.event(Event::PaneClosed { pane: PaneId(4) });

    assert!(setup.core.host_questions.get() > asked_before);
}

#[gpui::test]
fn a_pane_on_a_host_without_a_session_says_so_where_it_is_named(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let local = label_of(&mut setup, 1);

    // The profile asks for none: known from the first moment.
    connect_without_a_session(&mut setup);

    let label = label_of(&mut setup, 3);
    assert!(label.contains("no session"), "{label}");
    // The header of the pane says the same as the sidebar.
    let header = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.pane_label(PaneId(3)));
    assert_eq!(header.as_deref(), Some(label.as_str()));
    // A pane of this machine is no such pane.
    assert_eq!(label_of(&mut setup, 1), local);
    assert!(!local.contains("no session"));
}

#[gpui::test]
fn a_pane_says_that_it_has_no_session_once_its_host_has_said_so(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    // The profile asks for a session; whether the host keeps one is not
    // known while the pane connects, and nothing is claimed.
    assert!(!label_of(&mut setup, 3).contains("no session"));

    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: None,
        resumed: false,
    });

    assert!(label_of(&mut setup, 3).contains("no session"));
}

#[gpui::test]
fn a_pane_that_is_kept_in_a_session_does_not_say_that_it_has_none(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);

    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: false,
    });

    assert!(!label_of(&mut setup, 3).contains("no session"));
}

#[gpui::test]
fn a_pane_without_a_session_that_has_ended_says_how_it_ended_instead(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_without_a_session(&mut setup);

    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Code(255),
    });

    let label = label_of(&mut setup, 3);
    assert!(label.contains("255"), "{label}");
    assert!(!label.contains("no session"), "{label}");
}

#[gpui::test]
fn splitting_a_pane_on_a_host_opens_another_pane_on_that_host_beside_it(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: false,
    });
    setup.core.take();
    let before = setup.shape();

    // Whoever splits a pane wants more room for the same work, on the same
    // machine.
    setup.cx.dispatch_action(SplitRight);

    assert_eq!(
        setup.core.take(),
        [Request::OpenSshPane {
            profile: build_box().id,
            session: None,
            columns: 80,
            rows: 24,
            for_client: false,
            isolated: false,
        }]
    );
    setup.announce(4);
    // It stands at the right of the pane that was split, and the sidebar
    // has it under the same host.
    // (A row takes the new pane into itself, right behind the one that was
    // split.)
    assert_eq!(setup.shape(), before.replace('3', "3 4"));
    let hosts: Vec<(String, usize)> = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let overview = workspace.sidebar().read(cx).overview();
        overview
            .hosts
            .iter()
            .map(|group| {
                let panes = group.directories.iter().map(|d| d.rows.len()).sum();
                (group.host.clone(), panes)
            })
            .collect()
    });
    assert!(
        hosts
            .iter()
            .any(|(host, panes)| host.contains("Build box") && *panes == 2),
        "{hosts:?}"
    );
    // Its profile asks for a session: nothing is claimed while it connects,
    // and the next split from it goes to the host as well.
    assert!(!label_of(&mut setup, 4).contains("no session"));
    setup.cx.dispatch_action(SplitDown);
    assert!(matches!(
        setup.core.take().as_slice(),
        [Request::OpenSshPane { session: None, .. }]
    ));
}

#[gpui::test]
fn splitting_a_pane_without_a_session_gives_a_pane_that_says_so_too(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_without_a_session(&mut setup);

    setup.cx.dispatch_action(SplitRight);
    setup.announce(4);

    assert!(label_of(&mut setup, 4).contains("no session"));
}

#[gpui::test]
fn asking_for_the_profiles_of_the_old_mimir_takes_them_over_and_says_how_many(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    *setup.core.old_profiles.borrow_mut() = Some(Ok(vec![build_box()]));
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    setup.core.take();

    press(&mut setup, "ssh-import");

    assert!(setup.core.take().contains(&Request::ImportGoProfiles {}));
    // The list has the profile now, and the user reads what was done: one
    // taken over, one that was here already, two that are no profiles.
    let (_, rows) = ssh_rows(&mut setup);
    assert!(rows.iter().any(|row| row.contains("Build box")), "{rows:?}");
    let notice = notice_of(&mut setup).expect("the user is told");
    for number in ["1", "2"] {
        assert!(notice.contains(number), "{notice}");
    }
}

#[gpui::test]
fn an_import_that_found_no_file_says_so_and_changes_nothing(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.old_profiles.borrow_mut() = Some(Err(
        "no file with profiles of the earlier Mimir could be read".to_owned(),
    ));
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);

    press(&mut setup, "ssh-import");

    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("no file"), "{notice}");
    let (_, rows) = ssh_rows(&mut setup);
    assert!(rows.is_empty(), "{rows:?}");
}

#[gpui::test]
fn files_dropped_on_a_pane_on_a_host_are_put_on_that_host(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup
        .workspace
        .update(setup.cx, |workspace, cx| workspace.dismiss_notice(cx));

    drop_files(
        &mut setup,
        3,
        &["/home/dev/shot one.png", "/home/dev/notes.txt"],
    );

    // One after the other, each as it is: the core gives the names on the
    // host and types the paths into the pane.
    assert_eq!(
        setup.core.take(),
        [
            file(3, "/home/dev/shot one.png"),
            file(3, "/home/dev/notes.txt")
        ]
    );
    assert_eq!(notice_of(&mut setup), None);
}

/// The same mistake as finding V8, on this machine: a line break in the
/// name of a dropped file went into the terminal as Enter.
#[gpui::test]
fn a_dropped_file_with_a_line_break_in_its_name_is_not_typed(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    drop_files(&mut setup, 1, &["/tmp/plain", "/tmp/a\nreboot\n"]);

    let typed = setup.core.take();
    assert!(
        !typed
            .iter()
            .any(|request| matches!(request, Request::Paste { .. } | Request::Input { .. })),
        "{typed:?}"
    );
    let said = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.notice().is_some() && workspace.notice_is_failure()
    });
    assert!(said, "and the user is told");
}

#[gpui::test]
fn files_dropped_on_a_pane_of_this_machine_only_get_their_paths_typed(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    drop_files(
        &mut setup,
        1,
        &[
            "/home/dev/shot one.png",
            "/home/dev/it's.txt",
            "/srv/a-b_c.d",
        ],
    );

    // Each path is one word for a shell; nothing is copied anywhere.
    assert_eq!(
        setup.core.take(),
        [Request::Paste {
            pane: PaneId(1),
            text: r"'/home/dev/shot one.png' '/home/dev/it'\''s.txt' /srv/a-b_c.d".to_owned(),
            confirmed: true,
        }]
    );
}

#[gpui::test]
fn a_picture_in_the_clipboard_is_pasted_into_a_pane_on_a_host_as_a_file_there(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    put_picture_into_the_clipboard(&mut setup, gpui::ImageFormat::Png);

    setup.cx.simulate_keystrokes("ctrl-shift-v");
    setup.cx.run_until_parked();

    assert_eq!(
        setup.core.take(),
        [Request::UploadToPane {
            pane: PaneId(3),
            source: UploadSource::Image {
                bytes: picture(),
                extension: "png".to_owned(),
            },
        }]
    );
}

#[gpui::test]
fn text_in_the_clipboard_is_pasted_as_text_on_a_host_as_everywhere(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup
        .cx
        .write_to_clipboard(ClipboardItem::new_string("ls -la".to_owned()));

    setup.cx.simulate_keystrokes("ctrl-shift-v");
    setup.cx.run_until_parked();

    assert_eq!(
        setup.core.take(),
        [Request::Paste {
            pane: PaneId(3),
            text: "ls -la".to_owned(),
            confirmed: false,
        }]
    );
}

#[gpui::test]
fn a_picture_for_a_pane_of_this_machine_goes_nowhere_and_the_window_says_why(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    put_picture_into_the_clipboard(&mut setup, gpui::ImageFormat::Png);

    setup.cx.simulate_keystrokes("ctrl-shift-v");
    setup.cx.run_until_parked();

    assert_eq!(setup.core.take(), []);
    assert!(notice_of(&mut setup).is_some());
}

#[gpui::test]
fn a_kind_of_picture_that_is_not_put_on_hosts_is_said_and_not_sent(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup
        .workspace
        .update(setup.cx, |workspace, cx| workspace.dismiss_notice(cx));
    put_picture_into_the_clipboard(&mut setup, gpui::ImageFormat::Svg);

    setup.cx.simulate_keystrokes("ctrl-shift-v");
    setup.cx.run_until_parked();

    assert_eq!(setup.core.take(), []);
    assert!(notice_of(&mut setup).is_some());
}

#[gpui::test]
fn an_upload_that_fails_is_said_with_its_reason(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    *setup.core.upload_fails.borrow_mut() = Some("the host is not connected".to_owned());

    drop_files(&mut setup, 3, &["/home/dev/shot.png"]);

    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("the host is not connected"), "{notice}");
    // The pane no longer says that something is on its way.
    let (rows, _) = sidebar_of(&mut setup);
    let label = &rows.iter().find(|(pane, _)| *pane == 3).expect("listed").1;
    assert!(!label.contains("uploading"), "{label}");
}

#[gpui::test]
fn while_a_file_is_on_its_way_the_pane_says_so(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup.core.upload_hangs.set(true);

    drop_files(&mut setup, 3, &["/home/dev/large.bin"]);

    let (rows, _) = sidebar_of(&mut setup);
    let label = &rows.iter().find(|(pane, _)| *pane == 3).expect("listed").1;
    assert!(label.contains("uploading"), "{label}");
    // The other panes say nothing of the kind.
    assert!(!rows[0].1.contains("uploading"));
}

#[gpui::test]
fn the_log_names_a_profile_by_what_the_user_calls_it(cx: &mut TestAppContext) {
    use mimir_ui::ai_page::{LogOutcome, LogRow};
    let mut setup = with_two_profiles(cx);
    let row = |profile: &str| LogRow {
        host_key: None,
        way: None,
        void: None,
        keyring: None,
        count: None,
        time: 1_766_160_000_000,
        role: "mcp".into(),
        client: "claude-code".into(),
        tool: "connect_profile".into(),
        level: Some(4),
        pane: None,
        profile: Some(profile.to_owned()),
        key: None,
        size: None,
        outcome: LogOutcome::Done,
        address: None,
        allowed_by: None,
        named: false,
        local_port: None,
        remote_port: None,
    };
    // The log holds ids: one of a profile that is there, one of a profile
    // that was deleted since.
    let state = mimir_ui::audit_page::AuditState {
        entries: vec![
            row(&build_box().id),
            row("000000000000000000000000000000ff"),
        ],
        ..Default::default()
    };

    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_audit_state(state, 1_766_160_005_000, cx)
    });
    choose_in_sidebar(&mut setup, SidebarEvent::AuditRequested);

    let shown: Vec<Option<String>> = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let page = workspace.audit_page().expect("the page is open").read(cx);
        page.lines().into_iter().map(|line| line.pane).collect()
    });
    // The newest first. A profile that is gone keeps its id: the log
    // does not pretend to know more than it holds.
    assert_eq!(
        shown,
        [
            Some("profile 000000000000000000000000000000ff".to_owned()),
            Some("profile Build box".to_owned()),
        ]
    );
}

// The tools for SSH, as the window carries them out for the gate.

#[gpui::test]
fn the_window_tells_the_gate_which_profiles_there_are_by_id_and_name(cx: &mut TestAppContext) {
    use mimir_proto::control::ProfileInfo;
    let mut setup = with_two_profiles(cx);

    let carried = carry(&mut setup, Tool::ListProfiles {});

    assert_eq!(
        carried,
        Ok(Carried::Profiles(vec![
            ProfileInfo {
                profile: build_box().id,
                name: "Build box".to_owned(),
                purpose: None,
                hops: 0,
            },
            ProfileInfo {
                profile: staging().id,
                name: "deploy@staging.example.org".to_owned(),
                purpose: None,
                hops: 0,
            },
        ]))
    );
    // A look: nothing is asked of the core for it.
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn the_question_about_a_connection_names_the_profile(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);

    let _verdict = ask_the_user(
        &mut setup,
        7,
        Tool::ConnectProfile {
            profile: build_box().id,
            name: None,
        },
    );

    let asked = question(&mut setup).expect("the window asks");
    // By what the user calls it, and that it leads to another machine.
    assert!(asked.contains("Build box"), "{asked}");
    assert!(asked.contains("another machine"), "{asked}");
    assert!(!asked.contains(&build_box().id), "{asked}");
}

#[gpui::test]
fn the_question_about_a_connection_shows_the_name_the_new_pane_will_get(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);

    let _verdict = ask_the_user(
        &mut setup,
        7,
        Tool::ConnectProfile {
            profile: build_box().id,
            name: Some("prod-db".to_owned()),
        },
    );

    let asked = question(&mut setup).expect("the window asks");
    assert!(asked.contains("Build box"), "{asked}");
    assert!(asked.contains("“prod-db”"), "{asked}");
    assert!(asked.contains("new pane"), "{asked}");

    // Without a name the question says nothing of one.
    let_the_question_be_read(&mut setup);
    setup.cx.dispatch_action(mimir_ui::workspace::RefuseAi);
    setup.cx.run_until_parked();
    let _verdict = ask_the_user(
        &mut setup,
        8,
        Tool::ConnectProfile {
            profile: build_box().id,
            name: None,
        },
    );
    let asked = question(&mut setup).expect("the window asks");
    assert!(!asked.contains("new pane"), "{asked}");
}

#[gpui::test]
fn the_question_about_a_session_shows_the_name_the_new_pane_will_get(cx: &mut TestAppContext) {
    let mut setup = with_a_session_without_a_pane(cx);

    let _open = ask_the_user(
        &mut setup,
        7,
        Tool::OpenHostSession {
            profile: build_box().id,
            session: WITHOUT_PANE.to_owned(),
            name: Some("nightly".to_owned()),
        },
    );
    let asked = question(&mut setup).expect("the window asks");
    assert!(asked.contains(WITHOUT_PANE), "{asked}");
    assert!(asked.contains("“nightly”"), "{asked}");
    assert!(asked.contains("new pane"), "{asked}");
}

#[gpui::test]
fn the_questions_about_a_session_name_the_session_and_the_profile(cx: &mut TestAppContext) {
    let mut setup = with_a_session_without_a_pane(cx);

    let _open = ask_the_user(
        &mut setup,
        7,
        Tool::OpenHostSession {
            profile: build_box().id,
            session: WITHOUT_PANE.to_owned(),
            name: None,
        },
    );
    let asked = question(&mut setup).expect("the window asks");
    assert!(
        asked.contains("Build box") && asked.contains(WITHOUT_PANE),
        "{asked}"
    );

    let mut setup = setup;
    let_the_question_be_read(&mut setup);
    setup.cx.dispatch_action(mimir_ui::workspace::RefuseAi);
    setup.cx.run_until_parked();
    let _end = ask_the_user(
        &mut setup,
        8,
        Tool::EndHostSession {
            profile: build_box().id,
            session: WITHOUT_PANE.to_owned(),
        },
    );
    let asked = question(&mut setup).expect("the window asks");
    assert!(
        asked.contains("Build box") && asked.contains(WITHOUT_PANE),
        "{asked}"
    );
    // Ending is said for what it is.
    assert!(asked.contains("ends"), "{asked}");
}

#[gpui::test]
fn an_agent_on_a_host_that_does_not_tell_where_it_works_is_named_without_a_directory(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    setup.core.agents.borrow_mut().insert(
        1,
        AgentReport {
            kind: AgentKind::OpenCode,
            directory: None,
            session: None,
        },
    );

    let carried = carry(&mut setup, Tool::ReadAgent { pane: 1 });

    assert_eq!(
        carried,
        Ok(Carried::Agent {
            pane: 1,
            known: true,
            agent: Some(AgentInfo {
                kind: AgentKind::OpenCode,
                directory: None,
            }),
        })
    );
}

#[gpui::test]
fn a_name_comes_back_with_its_session_after_a_restart(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    {
        let mut setup = open_with_names(cx, FirstPanes::Sessions(Vec::new()), directory.path());
        setup.announce(1);
        name_active_pane(&mut setup, "build");
    }

    // The next run finds the session and the name kept for it.
    let mut setup = open_with_names(
        cx,
        FirstPanes::Sessions(vec!["pane-1".to_owned()]),
        directory.path(),
    );
    setup.announce(1);

    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("build"));
    assert_eq!(sidebar_of(&mut setup).0, [(1, "build".to_owned())]);
}

#[gpui::test]
fn a_new_session_does_not_inherit_a_name_left_from_one_that_is_gone(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    // A name left from a session of the same name that is gone: the
    // listing of the sessions at the start may not have been complete.
    pane_names_in(directory.path())
        .put(&local("pane-1"), "old")
        .expect("kept");

    let mut setup = open_with_names(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);

    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("Shell"));
    assert_eq!(kept_name(directory.path(), &local("pane-1")), None);
}

#[gpui::test]
fn a_pane_without_a_kept_session_keeps_its_name_only_for_the_run(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Plain, directory.path());
    setup.announce(1);

    name_active_pane(&mut setup, "build");

    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("build"));
    assert!(
        name_entries(directory.path()).is_empty(),
        "nothing is written for a pane whose program ends with Mimir"
    );
}

#[gpui::test]
fn a_pane_on_a_host_named_before_its_session_is_known_keeps_the_name_with_it(
    cx: &mut TestAppContext,
) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Plain, directory.path());
    setup.announce(1);
    setup.split_right(2);
    connect_to_build_box(&mut setup);
    let key = mimir_ui::pane_names::SessionKey::host(build_box().id, SESSION_ON_HOST);

    // Named before the host has said which session keeps the pane: only
    // for the run so far.
    name_active_pane(&mut setup, "deploy");
    assert_eq!(heading_of(&mut setup, 3).as_deref(), Some("deploy"));
    assert!(name_entries(directory.path()).is_empty());

    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: false,
    });
    assert_eq!(kept_name(directory.path(), &key).as_deref(), Some("deploy"));

    setup.event(Event::PaneClosed { pane: PaneId(3) });
    assert_eq!(kept_name(directory.path(), &key), None);
}

#[gpui::test]
fn list_panes_tells_each_agent_by_the_rule_of_read_inbox_and_the_hooks_of_this_machine(
    cx: &mut TestAppContext,
) {
    let mut setup = open_three(cx);
    // Pane 3 has the keyboard; the user isolates it.
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [3]);
    // Pane 1 waits by its hooks, pane 2 by a session file; both work
    // where the isolated agent keeps its sessions.
    *setup.core.states.borrow_mut() = vec![
        PaneAgent {
            from_hooks: true,
            subagents: 2,
            waits_for: Some(mimir_proto::WaitsFor::Permission),
            ..waiting_in(1, Some("/home/u/my.proj"))
        },
        waiting_in(2, Some("/home/u/my.proj")),
        working_in(3, Some("/home/u/my-proj")),
    ];
    a_round(&mut setup);

    let told = agents_for_the_gate(&mut setup);

    assert_eq!(
        told,
        [
            // Proven by the hooks of a pane on this machine: told whole.
            (
                1,
                Some(AgentStatus {
                    kind: AgentKind::ClaudeCode,
                    state: AgentState::Waiting,
                    waits_for: Some(mimir_proto::WaitsFor::Permission),
                    subagents: 2,
                    from_hooks: true,
                })
            ),
            // It could be the isolated agent's session: unknown, and no
            // more.
            (
                2,
                Some(AgentStatus {
                    kind: AgentKind::ClaudeCode,
                    state: AgentState::Unknown,
                    waits_for: None,
                    subagents: 0,
                    from_hooks: false,
                })
            ),
            // The isolated pane is handed to the gate to be counted, with
            // nothing of its agent, its tmux or its folder.
            (3, None),
        ]
    );
    let panes = panes_for_the_gate(&mut setup);
    assert!(!panes[2].tmux && panes[2].folder.is_none());
    // read_inbox follows the same rule.
    assert_eq!(waiting_for_a_client(&mut setup), [1]);

    // Without the isolation the same: a state no hooks prove is unknown
    // to every client, isolated panes or not (owner's decision D11), so
    // that the difference tells nothing.
    setup.cx.dispatch_action(ToggleIsolation);
    confirm_lift(&mut setup);
    let told = agents_for_the_gate(&mut setup);
    let states: Vec<Option<AgentState>> = told.iter().map(|(_, agent)| told_state(agent)).collect();
    assert_eq!(
        states,
        [
            Some(AgentState::Waiting),
            Some(AgentState::Unknown),
            Some(AgentState::Unknown)
        ]
    );
}

#[gpui::test]
fn the_gate_hears_the_agents_whenever_they_change_with_the_panes_on_a_host(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    let heard: Rc<RefCell<Vec<HeardAgents>>> = Rc::new(RefCell::new(Vec::new()));
    {
        let heard = heard.clone();
        setup.workspace.update(setup.cx, |workspace, _| {
            workspace.tell_agents_to(move |agents, remote| {
                let panes = agents.iter().map(|agent| agent.pane.0).collect();
                heard
                    .borrow_mut()
                    .push((panes, remote.into_iter().collect()));
            })
        });
    }
    // Told at once, with what is known now: nothing.
    assert_eq!(*heard.borrow(), [(Vec::new(), Vec::new())]);

    *setup.core.states.borrow_mut() = vec![
        working_in(1, Some("/home/u/a")),
        waiting_in(3, Some("/home/u/b")),
    ];
    a_round(&mut setup);
    // The same answer again changes nothing and is not told again.
    a_round(&mut setup);

    let heard = heard.borrow();
    assert_eq!(heard.len(), 2, "{heard:?}");
    let (mut panes, remote) = heard[1].clone();
    panes.sort_unstable();
    assert_eq!(panes, [1, 3]);
    // Pane 3 is on the host of the profile.
    assert_eq!(remote, [3]);
}

#[gpui::test]
fn a_pane_whose_host_cannot_tell_asks_too(cx: &mut TestAppContext) {
    asks_where_nobody_can_tell(cx, Some(None));
}

#[gpui::test]
fn detach_in_the_question_lets_the_pane_go_and_its_session_run_on(cx: &mut TestAppContext) {
    let mut setup = open_in_session(cx);
    setup.core.shell_waits.set(Some(Some(false)));
    close_key(&mut setup);
    setup.core.take();
    assert_eq!(
        close_choices_of(&mut setup, 1),
        [CloseChoice::Close, CloseChoice::Detach, CloseChoice::Cancel]
    );

    setup.cx.simulate_keystrokes("left enter");
    setup.cx.run_until_parked();

    assert_eq!(setup.core.take(), [Request::DetachPane { pane: PaneId(1) }]);
    setup.event(Event::PaneClosed { pane: PaneId(1) });
    // The user is told that the session runs on.
    let note = notice_of(&mut setup).expect("the user is told");
    assert!(note.contains("pane-1"), "{note}");
    assert!(!says_a_failure(&mut setup));
}

#[gpui::test]
fn a_pane_without_a_session_offers_no_detach(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.core.shell_waits.set(Some(Some(false)));
    assert!(!detachable(&mut setup, 1));

    close_key(&mut setup);

    assert_eq!(
        close_choices_of(&mut setup, 1),
        [CloseChoice::Close, CloseChoice::Cancel]
    );
    assert!(setup.cx.debug_bounds("close-answer-detach").is_none());
    setup.core.take();
    // Asked from the menu all the same, nothing is closed.
    setup.cx.simulate_keystrokes("escape");
    let view = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.pane_view(PaneId(1)).expect("the pane").clone()
    });
    view.update(setup.cx, |_, cx| {
        cx.emit(mimir_ui::terminal::TerminalViewEvent::DetachRequested)
    });
    setup.cx.run_until_parked();
    assert_eq!(setup.core.take(), []);
    assert!(says_a_failure(&mut setup));
}

#[gpui::test]
fn a_pane_kept_in_a_session_on_a_host_offers_detach(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup.core.shell_waits.set(Some(Some(false)));
    // Before the host said that it keeps the pane in a session: no.
    assert!(!detachable(&mut setup, 3));

    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: false,
    });
    assert!(detachable(&mut setup, 3));
    setup.core.take();
    close_key(&mut setup);
    setup.core.take();

    assert_eq!(
        close_choices_of(&mut setup, 3),
        [CloseChoice::Close, CloseChoice::Detach, CloseChoice::Cancel]
    );
    setup.cx.simulate_keystrokes("left enter");
    setup.cx.run_until_parked();
    assert_eq!(setup.core.take(), [Request::DetachPane { pane: PaneId(3) }]);
    setup.event(Event::PaneClosed { pane: PaneId(3) });
    let note = notice_of(&mut setup).expect("the user is told");
    assert!(note.contains(SESSION_ON_HOST), "{note}");
    assert!(note.contains("Build box"), "{note}");
}

#[gpui::test]
fn a_pane_on_a_host_without_a_session_offers_no_detach(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: None,
        resumed: false,
    });
    setup.core.take();
    setup.core.shell_waits.set(Some(None));

    close_key(&mut setup);

    assert!(!detachable(&mut setup, 3));
    assert_eq!(
        close_choices_of(&mut setup, 3),
        [CloseChoice::Close, CloseChoice::Cancel]
    );
}

#[gpui::test]
fn the_menu_of_a_pane_in_a_session_lets_it_go(cx: &mut TestAppContext) {
    let mut setup = open_in_session(cx);
    assert!(detachable(&mut setup, 1));
    let view = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.pane_view(PaneId(1)).expect("the pane").clone()
    });

    view.update(setup.cx, |_, cx| {
        cx.emit(mimir_ui::terminal::TerminalViewEvent::DetachRequested)
    });
    setup.cx.run_until_parked();

    assert_eq!(setup.core.take(), [Request::DetachPane { pane: PaneId(1) }]);
}

#[gpui::test]
fn a_detached_pane_keeps_its_name_with_its_session(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    name_active_pane(&mut setup, "build");
    setup.core.take();

    setup.cx.dispatch_action(ClosePane);
    setup.cx.run_until_parked();
    setup.cx.simulate_keystrokes("left enter");
    setup.cx.run_until_parked();
    assert!(setup
        .core
        .take()
        .contains(&Request::DetachPane { pane: PaneId(1) }));
    setup.event(Event::PaneClosed { pane: PaneId(1) });

    // The session runs on, and so does its name: it comes back with it.
    assert_eq!(
        kept_name(directory.path(), &local("pane-1")).as_deref(),
        Some("build")
    );
}

#[gpui::test]
fn a_host_whose_profile_allows_it_writes_to_the_clipboard_and_the_window_says_so(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    build_box_writing(&mut setup, true);

    host_writes(&mut setup, 3, false, "hello from the host");

    assert_eq!(
        clipboard_of(&mut setup).as_deref(),
        Some("hello from the host")
    );
    assert_eq!(primary_of(&mut setup).as_deref(), Some(MINE));
    // The user sees which host changed the clipboard, and how much it put
    // there, but not what.
    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(!says_a_failure(&mut setup));
    assert!(notice.contains("Build box"), "{notice}");
    assert!(notice.contains("19"), "{notice}");
    assert!(!notice.contains("hello"), "{notice}");
}

#[gpui::test]
fn a_host_that_names_the_primary_selection_writes_there_and_nowhere_else(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_writing(&mut setup, true);

    host_writes(&mut setup, 3, true, "for the middle button");

    assert_eq!(
        primary_of(&mut setup).as_deref(),
        Some("for the middle button")
    );
    assert_eq!(clipboard_of(&mut setup).as_deref(), Some(MINE));
    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("primary"), "{notice}");
    assert!(!notice.contains("middle"), "{notice}");
}

#[gpui::test]
fn a_host_whose_profile_does_not_allow_it_changes_nothing(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_writing(&mut setup, false);

    // The event should not have come; the window does not believe it.
    host_writes(&mut setup, 3, false, "hello from the host");
    host_writes(&mut setup, 3, true, "hello from the host");

    assert_eq!(clipboard_of(&mut setup).as_deref(), Some(MINE));
    assert_eq!(primary_of(&mut setup).as_deref(), Some(MINE));
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn a_session_on_this_machine_without_a_pane_stands_under_it_from_the_start(
    cx: &mut TestAppContext,
) {
    let mut setup = open_with_a_local_session(cx);

    // Asked when the window starts.
    assert!(setup.core.here_questions.get() >= 1);
    // The session a pane shows is not one without a pane.
    assert_eq!(here_without_pane(&mut setup), ["pane-2"]);
    // A session that is not of Mimir's making is never listed, whatever
    // the core says.
    *setup.core.here.borrow_mut() = vec!["work".to_owned(), "pane-02".to_owned()];
    setup.event(Event::PaneClosed { pane: PaneId(1) });
    assert!(here_without_pane(&mut setup).is_empty());
}

#[gpui::test]
fn choosing_a_session_on_this_machine_opens_a_pane_for_it_once(cx: &mut TestAppContext) {
    let mut setup = open_with_a_local_session(cx);
    setup.core.take();
    let chosen = SidebarEvent::SessionOpenRequested {
        profile: String::new(),
        session: "pane-2".to_owned(),
    };

    // A held Enter asks more than once.
    choose_in_sidebar(&mut setup, chosen.clone());
    choose_in_sidebar(&mut setup, chosen);

    assert_eq!(
        setup.core.take(),
        [Request::OpenPane {
            command: None,
            directory: None,
            session: Some("pane-2".to_owned()),
            columns: 80,
            rows: 24,
        }]
    );
    setup.announce(2);
    // It has a pane now and is no longer listed as without one.
    assert!(here_without_pane(&mut setup).is_empty());
    assert!(sidebar_of(&mut setup).0.iter().any(|(pane, _)| *pane == 2));
}

#[gpui::test]
fn ending_a_session_on_this_machine_asks_the_core_and_looks_again(cx: &mut TestAppContext) {
    let mut setup = open_with_a_local_session(cx);
    setup.core.take();
    let asked_before = setup.core.here_questions.get();
    // The core ends it: afterwards this machine has one session less.
    *setup.core.here.borrow_mut() = vec!["pane-1".to_owned()];

    choose_in_sidebar(
        &mut setup,
        SidebarEvent::SessionEndRequested {
            profile: String::new(),
            session: "pane-2".to_owned(),
        },
    );

    assert_eq!(
        setup.core.take(),
        [Request::EndSession {
            session: "pane-2".to_owned(),
        }]
    );
    assert!(setup.core.here_questions.get() > asked_before);
    assert!(here_without_pane(&mut setup).is_empty());
    assert_eq!(notice_of(&mut setup), None);
}

#[gpui::test]
fn a_session_on_this_machine_that_could_not_be_ended_stays_listed_and_the_user_is_told_why(
    cx: &mut TestAppContext,
) {
    let mut setup = open_with_a_local_session(cx);
    *setup.core.ending_fails.borrow_mut() = Some("tmux did not answer in time".to_owned());

    choose_in_sidebar(
        &mut setup,
        SidebarEvent::SessionEndRequested {
            profile: String::new(),
            session: "pane-2".to_owned(),
        },
    );

    let notice = notice_of(&mut setup).expect("the user is told");
    assert!(notice.contains("tmux did not answer"), "{notice}");
    assert_eq!(here_without_pane(&mut setup), ["pane-2"]);
}

#[gpui::test]
fn detaching_a_pane_on_this_machine_lists_its_session_as_one_without_a_pane(
    cx: &mut TestAppContext,
) {
    let mut setup = open_in_session(cx);
    assert!(here_without_pane(&mut setup).is_empty());
    let asked_before = setup.core.here_questions.get();
    setup.core.shell_waits.set(Some(Some(false)));
    close_key(&mut setup);
    setup.core.take();
    // The core lets the pane go; its session runs on without one.
    *setup.core.here.borrow_mut() = vec!["pane-1".to_owned()];

    setup.cx.simulate_keystrokes("left enter");
    setup.cx.run_until_parked();
    assert_eq!(setup.core.take(), [Request::DetachPane { pane: PaneId(1) }]);
    setup.event(Event::PaneClosed { pane: PaneId(1) });

    assert!(setup.core.here_questions.get() > asked_before);
    assert_eq!(here_without_pane(&mut setup), ["pane-1"]);
}

#[gpui::test]
fn a_pane_on_this_machine_without_a_session_asks_nothing_about_sessions_when_it_goes(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    let asked_before = setup.core.here_questions.get();

    setup.event(Event::PaneClosed { pane: PaneId(1) });

    assert_eq!(setup.core.here_questions.get(), asked_before);
}

#[gpui::test]
fn an_agent_with_subagents_in_a_tmux_session_has_its_tags_and_a_plain_shell_none(
    cx: &mut TestAppContext,
) {
    let mut setup = open_with_sessions(cx, &[], false);
    setup.announce(1);
    *setup.core.states.borrow_mut() = vec![PaneAgent {
        subagents: 3,
        ..pane_agent(1, AgentKind::ClaudeCode, AgentState::Working)
    }];
    a_round(&mut setup);

    // The subagents are a number alone, no word beside it (owner's
    // decision D10, 22 December 2026: "ich brauch nur eine Zahl kein Wort").
    assert_eq!(row_tags(&mut setup, 1), ["CC · working", "3", "tx"]);
    assert_eq!(header_words(&mut setup, 1)[1], "3");
    // The header shows the same tags; a pane of this machine names no
    // host there.
    assert!(setup.cx.debug_bounds("pane-tag-1-0").is_some());
    assert!(setup.cx.debug_bounds("pane-tag-1-2").is_some());
    assert!(setup.cx.debug_bounds("pane-tag-1-3").is_none());

    // Waiting for its own subagents is work: no lamp, never "waits".
    *setup.core.states.borrow_mut() = vec![PaneAgent {
        subagents: 2,
        waits_for: Some(mimir_proto::WaitsFor::Subagents),
        ..pane_agent(1, AgentKind::ClaudeCode, AgentState::Working)
    }];
    a_round(&mut setup);
    let tags = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.sidebar().read(cx).overview().hosts[0].directories[0].rows[0]
            .tags
            .clone()
    });
    assert_eq!(tags[0].text, "CC · subagents");
    assert_eq!(tags[0].look, mimir_ui::tags::TagLook::Quiet);

    // An agent that waits for the user lights the one tag with a fill.
    *setup.core.states.borrow_mut() = vec![pane_agent(1, AgentKind::OpenCode, AgentState::Waiting)];
    a_round(&mut setup);
    let tags = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.sidebar().read(cx).overview().hosts[0].directories[0].rows[0]
            .tags
            .clone()
    });
    assert_eq!(tags[0].text, "OC · waits");
    assert_eq!(tags[0].look, mimir_ui::tags::TagLook::Waits);
}

#[gpui::test]
fn a_plain_shell_without_a_session_has_no_tags(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    assert!(row_tags(&mut setup, 1).is_empty());
    assert!(setup.cx.debug_bounds("pane-tag-1-0").is_none());
}

#[gpui::test]
fn the_header_shows_the_load_of_the_host_quietly_and_warns_above_the_threshold(
    cx: &mut TestAppContext,
) {
    use mimir_ui::tags::TagLook::{Quiet, Strained};
    /// The tags of pane 1 after the core said this of its host.
    fn told(setup: &mut Setup, load: PaneLoad) -> Vec<(String, mimir_ui::tags::TagLook)> {
        *setup.core.loads.borrow_mut() = vec![load];
        a_branch_round(setup);
        header_tags_of(setup, 1)
    }
    let mut setup = open(cx);
    // Nothing known: no tag.
    a_branch_round(&mut setup);
    assert!(header_tags_of(&mut setup, 1).is_empty());
    assert!(setup.cx.debug_bounds("pane-tag-1-0").is_none());

    // A quiet tag with the load on the processors and the memory in use,
    // drawn in the header and not in the row of the sidebar.
    assert_eq!(
        told(&mut setup, loaded(1, 243, 4, 52)),
        [("load 2.4/4 · RAM 52%".to_owned(), Quiet)]
    );
    assert!(setup.cx.debug_bounds("pane-tag-1-0").is_some());
    assert!(row_tags(&mut setup, 1).is_empty());

    // Exactly at the threshold it stays quiet.
    assert_eq!(
        told(&mut setup, loaded(1, 400, 4, 90)),
        [("load 4.0/4 · RAM 90%".to_owned(), Quiet)]
    );
    // Above it, for the processors or for the memory, it warns.
    assert_eq!(
        told(&mut setup, loaded(1, 410, 4, 10)),
        [("load 4.1/4 · RAM 10%".to_owned(), Strained)]
    );
    assert_eq!(
        told(&mut setup, loaded(1, 10, 4, 91)),
        [("load 0.1/4 · RAM 91%".to_owned(), Strained)]
    );
    // From 10 on the load is a whole number, rounded.
    assert_eq!(
        told(&mut setup, loaded(1, 1250, 16, 30)),
        [("load 13/16 · RAM 30%".to_owned(), Quiet)]
    );
    assert_eq!(
        told(&mut setup, loaded(1, 995, 8, 30)),
        [("load 10/8 · RAM 30%".to_owned(), Strained)]
    );

    // What the host does not say is missing.
    let memory_only = PaneLoad {
        pane: PaneId(1),
        load: mimir_proto::HostLoad {
            cpu: None,
            memory_percent: Some(40),
        },
    };
    assert_eq!(
        told(&mut setup, memory_only),
        [("RAM 40%".to_owned(), Quiet)]
    );
    let cpu_only = PaneLoad {
        pane: PaneId(1),
        load: mimir_proto::HostLoad {
            cpu: Some(mimir_proto::CpuLoad {
                hundredths: 250,
                cpus: 2,
            }),
            memory_percent: None,
        },
    };
    assert_eq!(
        told(&mut setup, cpu_only),
        [("load 2.5/2".to_owned(), Strained)]
    );
    // Numbers no host can have are not shown, whoever sent them.
    assert!(told(&mut setup, loaded(1, 100, 0, 101)).is_empty());
    assert_eq!(
        told(&mut setup, loaded(1, 100, 0, 50)),
        [("RAM 50%".to_owned(), Quiet)]
    );

    // A pane the window does not have shows nothing, and when the core no
    // longer says it, the tag is gone.
    assert!(told(&mut setup, loaded(9, 100, 4, 50)).is_empty());
    assert_eq!(told(&mut setup, loaded(1, 100, 4, 50)).len(), 1);
    *setup.core.loads.borrow_mut() = Vec::new();
    a_branch_round(&mut setup);
    assert!(header_tags_of(&mut setup, 1).is_empty());
    assert!(setup.cx.debug_bounds("pane-tag-1-0").is_none());
}

/// The council's warning: a host agents run on that is given the user's SSH
/// agent says so in its pane, until the user has read it, and on the page
/// Hooks.
#[gpui::test]
fn a_host_that_is_given_the_users_ssh_agent_says_so_in_its_pane_and_on_the_page(
    cx: &mut TestAppContext,
) {
    the_forwarded_agent_is_said_until_it_was_read(cx, |setup| press(setup, "agent-forward-read"));
}

/// The same without a pointer: the key that closes a message reads it.
#[gpui::test]
fn the_line_about_a_forwarded_agent_is_read_with_the_key_as_well(cx: &mut TestAppContext) {
    the_forwarded_agent_is_said_until_it_was_read(cx, |setup| {
        setup.cx.simulate_keystrokes("ctrl-shift-j");
    });
}

fn the_forwarded_agent_is_said_until_it_was_read(
    cx: &mut TestAppContext,
    read: impl FnOnce(&mut Setup),
) {
    let mut setup = open_two(cx);
    *setup.core.host_hooks.borrow_mut() = vec![HostHooks {
        forwards_agent: true,
        ..build_box_hooks(true, true)
    }];
    connect_to(
        &mut setup,
        SshProfile {
            hooks: true,
            ..build_box()
        },
    );
    assert!(painted(&mut setup, "agent-forward-3"));
    let views = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.host_hooks_views());
    assert!(views.iter().any(|view| view.hooks.forwards_agent));

    // Whatever the window says first is closed before it.
    for _ in 0..5 {
        if setup
            .workspace
            .read_with(setup.cx, |workspace, _| workspace.said())
            .is_empty()
        {
            break;
        }
        setup.cx.simulate_keystrokes("ctrl-shift-j");
    }
    read(&mut setup);
    assert!(!painted(&mut setup, "agent-forward-3"));
    a_round(&mut setup);
    assert!(!painted(&mut setup, "agent-forward-3"));
}

#[gpui::test]
fn claude_code_on_a_host_without_mimirs_hooks_is_offered_them_once_in_its_pane(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    *setup.core.host_hooks.borrow_mut() = vec![build_box_hooks(false, false)];
    *setup.core.host_file.borrow_mut() = Some(build_box_file(true));
    *setup.core.host_plan.borrow_mut() = Some(build_box_plan());
    connect_to(&mut setup, build_box());

    // The core read the file on the host once, and found Claude Code.
    assert_eq!(setup.core.host_files_asked.get(), 1);
    assert_eq!(
        hooks_offer_of(&mut setup),
        Some((build_box().id, PaneId(3)))
    );
    // A line in the pane: under its header, above its terminal.
    assert!(painted(&mut setup, "hooks-offer-3"));
    let line = setup.cx.debug_bounds("hooks-offer-3").unwrap();
    let header = setup.header_bounds(3);
    let grid = setup.grid(3);
    assert!(
        line.top() >= header.bottom() - px(1.),
        "{line:?} {header:?}"
    );
    assert!(line.bottom() <= grid.top() + px(1.), "{line:?} {grid:?}");
    // Nothing is planned or written by the offer itself.
    let asked = setup.core.take();
    assert!(
        !asked
            .iter()
            .any(|request| matches!(request, Request::PlanHostHooks { .. })),
        "{asked:?}"
    );

    // "Set up" leads to the page Hooks with the core's plan.
    press(&mut setup, "hooks-offer-set-up");
    assert!(hooks_offer_of(&mut setup).is_none());
    let asked = setup.core.take();
    assert!(
        asked.contains(&Request::PlanHostHooks {
            profile: build_box().id,
            change: HostHooksChange::SetUp,
        }),
        "{asked:?}"
    );
    assert_eq!(asked_to_apply(&asked), Vec::<String>::new());

    // A second pane on the same host in the same run: no second offer.
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-connect-0");
    setup.announce(4);
    assert!(hooks_offer_of(&mut setup).is_none());
}

#[gpui::test]
fn a_host_whose_user_declined_or_whose_hooks_are_on_is_not_offered_them(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.host_hooks.borrow_mut() = vec![build_box_hooks(false, false)];
    *setup.core.host_file.borrow_mut() = Some(build_box_file(true));
    let declined = SshProfile {
        hooks_declined: true,
        ..build_box()
    };
    connect_to(&mut setup, declined);
    // Not even asked whether Claude Code is there.
    assert_eq!(setup.core.host_files_asked.get(), 0);
    assert!(hooks_offer_of(&mut setup).is_none());
    // Claude Code in the pane does not bring it either.
    *setup.core.states.borrow_mut() =
        vec![pane_agent(3, AgentKind::ClaudeCode, AgentState::Working)];
    a_round(&mut setup);
    assert!(hooks_offer_of(&mut setup).is_none());
    assert!(!painted(&mut setup, "hooks-offer-3"));
}

#[gpui::test]
fn a_host_with_its_hooks_switched_on_is_not_offered_them(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.host_hooks.borrow_mut() = vec![build_box_hooks(true, true)];
    *setup.core.host_file.borrow_mut() = Some(build_box_file(true));
    let on = SshProfile {
        hooks: true,
        ..build_box()
    };
    connect_to(&mut setup, on);
    assert_eq!(setup.core.host_files_asked.get(), 0);
    assert!(hooks_offer_of(&mut setup).is_none());
}

#[gpui::test]
fn claude_code_found_in_a_pane_brings_the_offer_and_not_for_this_host_is_kept(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    *setup.core.host_hooks.borrow_mut() = vec![build_box_hooks(false, false)];
    // The core cannot read the file: the agent in the pane tells.
    connect_to(&mut setup, build_box());
    assert!(hooks_offer_of(&mut setup).is_none());
    *setup.core.states.borrow_mut() =
        vec![pane_agent(3, AgentKind::ClaudeCode, AgentState::Working)];
    a_round(&mut setup);
    assert_eq!(
        hooks_offer_of(&mut setup),
        Some((build_box().id, PaneId(3)))
    );
    setup.core.take();

    // "Not for this host": kept in the profile by the core.
    press(&mut setup, "hooks-offer-decline");
    assert!(hooks_offer_of(&mut setup).is_none());
    let saved: Vec<SshProfile> = setup
        .core
        .take()
        .into_iter()
        .filter_map(|request| match request {
            Request::SaveProfile { profile } => Some(*profile),
            _ => None,
        })
        .collect();
    assert_eq!(
        saved,
        [SshProfile {
            hooks_declined: true,
            ..build_box()
        }]
    );
    // Not again in this run, whatever the agents do.
    a_round(&mut setup);
    assert!(hooks_offer_of(&mut setup).is_none());
}

#[gpui::test]
fn the_sidebar_and_the_overview_say_at_each_host_whether_its_hooks_are_on(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.host_hooks.borrow_mut() = vec![build_box_hooks(true, true)];
    connect_to(
        &mut setup,
        SshProfile {
            hooks: true,
            ..build_box()
        },
    );
    let host = build_box().label();
    assert_eq!(sidebar_host_hooks(&mut setup, &host), Some(HooksTag::On));
    // This machine is no SSH host: its heading says nothing about hooks.
    assert_eq!(sidebar_host_hooks(&mut setup, "pi5"), None);
    let tagged = (0..8).any(|line| {
        let name: &'static str = Box::leak(format!("sidebar-host-hooks-{line}").into_boxed_str());
        painted(&mut setup, name)
    });
    assert!(tagged, "the heading of the host wears the tag");

    choose_in_sidebar(&mut setup, SidebarEvent::OverviewRequested);
    assert_eq!(
        overview_host_hooks(&mut setup),
        Some(vec![(host.clone(), HooksTag::On)])
    );
    assert!(painted(&mut setup, "overview-host-hooks-0"));

    // The forwarding fails: the next answer of the core says so, and both
    // say it, never what was true before. The switch is still on: not
    // "Hooks off", but on without events.
    *setup.core.host_hooks.borrow_mut() = vec![HostHooks {
        active: false,
        forward: HostHooksForward::Failed {
            problem: mimir_proto::HostHooksProblem::ForwardRefused,
        },
        ..build_box_hooks(true, true)
    }];
    a_round(&mut setup);
    assert_eq!(
        sidebar_host_hooks(&mut setup, &host),
        Some(HooksTag::OnWithoutEvents)
    );
    assert_eq!(
        overview_host_hooks(&mut setup),
        Some(vec![(host.clone(), HooksTag::OnWithoutEvents)])
    );
    // The switch goes off: off.
    *setup.core.host_hooks.borrow_mut() = vec![build_box_hooks(false, false)];
    a_round(&mut setup);
    assert_eq!(sidebar_host_hooks(&mut setup, &host), Some(HooksTag::Off));
    assert_eq!(
        overview_host_hooks(&mut setup),
        Some(vec![(host.clone(), HooksTag::Off)])
    );

    // The core cannot say: nothing is left standing.
    setup.core.host_hooks.borrow_mut().clear();
    a_round(&mut setup);
    assert_eq!(sidebar_host_hooks(&mut setup, &host), None);
    assert_eq!(overview_host_hooks(&mut setup), Some(Vec::new()));
}

/// The hooks of this machine are what the core says this machine can do:
/// asked, not assumed (`Capabilities.hooks`).
#[gpui::test]
fn this_machine_says_whether_its_hooks_reach_mimir_as_the_core_tells(cx: &mut TestAppContext) {
    for told in [true, false] {
        let mut setup = open_two(cx);
        setup
            .workspace
            .update(setup.cx, |workspace, cx| workspace.set_host("pi5", cx));
        setup.core.local_hooks.set(Some(told));
        *setup.core.host_hooks.borrow_mut() = vec![build_box_hooks(true, true)];
        connect_to(
            &mut setup,
            SshProfile {
                hooks: true,
                ..build_box()
            },
        );
        let tag = if told { HooksTag::On } else { HooksTag::Off };
        assert_eq!(sidebar_host_hooks(&mut setup, "pi5"), Some(tag));
    }
}

/// A profile whose switch for hooks is on has its section on the page
/// Hooks before it is connected in this run: the page says that it is not
/// connected, and offers nothing to write.
#[gpui::test]
fn a_profile_with_its_hooks_switched_on_is_on_the_page_before_it_connects(cx: &mut TestAppContext) {
    let setup = open_two(cx);
    setup.core.profiles.borrow_mut().extend([
        SshProfile {
            hooks: true,
            ..build_box()
        },
        staging(),
    ]);
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.load_profiles(window, cx)
        });
    setup.cx.run_until_parked();

    let views = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.host_hooks_views());
    assert_eq!(views.len(), 1, "only the profile whose switch is on");
    assert_eq!(views[0].label, "Build box");
    assert!(views[0].hooks.switched_on);
    assert!(!views[0].hooks.connected);
    assert!(!views[0].hooks.active);
}

#[gpui::test]
fn a_host_whose_last_pane_goes_keeps_its_sessions_without_a_pane_while_it_is_connected(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    build_box_with_a_session_without_a_pane(&mut setup);
    let asked_before = setup.core.host_questions.get();

    setup.event(Event::PaneClosed { pane: PaneId(3) });

    // The host is asked again over the connection that stands, and its
    // group stays with both sessions: the one that had no pane and the one
    // whose pane went.
    assert!(setup.core.host_questions.get() > asked_before);
    let listed = without_pane(&mut setup);
    let host = listed
        .iter()
        .find(|(host, _)| host == "Build box")
        .expect("the host is still listed");
    assert_eq!(host.1, [SESSION_ON_HOST, WITHOUT_PANE]);
    // The way to a new pane on the host stays where it is.
    assert!(profiles_without_a_pane(&mut setup).contains(&"Build box".to_owned()));
    // Nothing went wrong.
    assert!(!says_a_failure(&mut setup));
}

#[gpui::test]
fn a_session_without_a_pane_says_what_runs_in_it_and_since_when(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.about.borrow_mut() = vec![SessionOnHost {
        session: WITHOUT_PANE.to_owned(),
        program: Some("claude".to_owned()),
        // Five minutes short of four hours.
        age_seconds: Some(4 * 3_600 - 300),
        directory: None,
        attached: false,
    }];
    build_box_without_a_pane(&mut setup);

    let said = session_text_of(&mut setup, &build_box().id, WITHOUT_PANE);
    assert!(said.contains("claude"), "{said}");
    assert!(said.contains("3 h"), "{said}");
    // Of the other session the host said nothing more.
    assert_eq!(
        session_text_of(&mut setup, &build_box().id, SESSION_ON_HOST),
        "no pane"
    );

    // The age counts on with the clock of the window; the host is not
    // asked again for it.
    let asked = setup.core.host_questions.get();
    wait(&mut setup, std::time::Duration::from_secs(600));
    let said = session_text_of(&mut setup, &build_box().id, WITHOUT_PANE);
    assert!(said.contains("4 h"), "{said}");
    assert_eq!(setup.core.host_questions.get(), asked);

    // A client is told the names, nothing of what runs there.
    let carried = carry(
        &mut setup,
        Tool::ListHostSessions {
            profile: build_box().id,
        },
    );
    assert!(!format!("{carried:?}").contains("claude"), "{carried:?}");
}

#[gpui::test]
fn a_session_without_a_pane_says_where_it_works_and_that_it_is_connected_elsewhere(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    *setup.core.about.borrow_mut() = vec![SessionOnHost {
        session: WITHOUT_PANE.to_owned(),
        program: None,
        age_seconds: None,
        directory: Some("~/src/mimir".to_owned()),
        attached: true,
    }];
    build_box_without_a_pane(&mut setup);

    let said = session_text_of(&mut setup, &build_box().id, WITHOUT_PANE);
    assert_eq!(
        said,
        "no pane \u{b7} connected elsewhere \u{b7} ~/src/mimir"
    );
    // A client is told the name alone.
    let carried = carry(
        &mut setup,
        Tool::ListHostSessions {
            profile: build_box().id,
        },
    );
    let carried = format!("{carried:?}");
    assert!(!carried.contains("src/mimir"), "{carried}");
    assert!(!carried.contains("elsewhere"), "{carried}");
}

#[gpui::test]
fn a_directory_from_the_host_that_the_window_would_not_show_is_not_shown(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // Something no core lets through: a character that turns the direction
    // of writing.
    *setup.core.about.borrow_mut() = vec![SessionOnHost {
        session: WITHOUT_PANE.to_owned(),
        program: Some("claude".to_owned()),
        age_seconds: None,
        directory: Some("~/src/\u{202e}mimir".to_owned()),
        attached: false,
    }];
    build_box_without_a_pane(&mut setup);

    let said = session_text_of(&mut setup, &build_box().id, WITHOUT_PANE);
    assert_eq!(said, "claude \u{b7} no pane");
}

#[gpui::test]
fn a_host_without_a_pane_goes_when_its_connection_ends_and_the_user_is_told_the_way_back(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    build_box_without_a_pane(&mut setup);
    assert!(listed_hosts(&mut setup).contains(&"Build box".to_owned()));

    // The connection ends after its while without a user.
    setup.core.host_gone.set(true);
    wait(
        &mut setup,
        workspace::HOSTS_WITHOUT_PANE_EVERY + std::time::Duration::from_millis(50),
    );

    // The window asked whether it stands, not for the sessions (which
    // would use the connection), and lets the host go.
    assert!(setup.core.connection_questions.get() >= 1);
    assert!(!listed_hosts(&mut setup).contains(&"Build box".to_owned()));
    // The user is told what ran there and how to see it again: the
    // profile in the sidebar connects.
    let said = notice_of(&mut setup).expect("the user is told");
    assert!(said.contains("Build box"), "{said}");
    assert!(said.contains('2'), "{said}");
    assert!(!says_a_failure(&mut setup));
    assert!(profiles_without_a_pane(&mut setup).contains(&"Build box".to_owned()));

    // Nothing is asked any more once no such host is listed.
    let asked = setup.core.connection_questions.get();
    wait(&mut setup, workspace::HOSTS_WITHOUT_PANE_EVERY * 3);
    assert_eq!(setup.core.connection_questions.get(), asked);
}

#[gpui::test]
fn a_host_with_a_pane_is_not_asked_after_its_connection_on_a_clock(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_with_a_session_without_a_pane(&mut setup);

    wait(&mut setup, workspace::HOSTS_WITHOUT_PANE_EVERY * 3);

    assert_eq!(setup.core.connection_questions.get(), 0);
}

#[gpui::test]
fn a_host_found_gone_when_its_last_pane_goes_is_not_listed_and_the_user_is_told_the_way_back(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    build_box_with_a_session_without_a_pane(&mut setup);
    // The pane was the connection's last user, and the connection went
    // with it before the host could be asked.
    setup.core.host_gone.set(true);

    setup.event(Event::PaneClosed { pane: PaneId(3) });

    assert!(!listed_hosts(&mut setup).contains(&"Build box".to_owned()));
    assert!(profiles_without_a_pane(&mut setup).contains(&"Build box".to_owned()));
    // The session that ran there without a pane is not forgotten unsaid.
    let said = notice_of(&mut setup).expect("the user is told");
    assert!(said.contains("Build box"), "{said}");
    assert!(!says_a_failure(&mut setup));
}

#[gpui::test]
fn a_session_on_a_host_without_a_pane_opens_under_its_host(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    build_box_without_a_pane(&mut setup);

    choose_in_sidebar(
        &mut setup,
        SidebarEvent::SessionOpenRequested {
            profile: build_box().id,
            session: WITHOUT_PANE.to_owned(),
        },
    );
    assert_eq!(
        setup.core.take(),
        [Request::OpenSshPane {
            profile: build_box().id,
            session: Some(WITHOUT_PANE.to_owned()),
            columns: 80,
            rows: 24,
            for_client: false,
            isolated: false,
        }]
    );
    setup.announce(4);

    // The new pane stands under the host by its name, not under a host
    // without one.
    let hosts = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let overview = workspace.sidebar().read(cx).overview();
        overview
            .hosts
            .iter()
            .map(|host| {
                let panes: Vec<u64> = host
                    .directories
                    .iter()
                    .flat_map(|directory| directory.rows.iter().map(|row| row.pane.0))
                    .collect();
                (host.host.clone(), panes)
            })
            .collect::<Vec<_>>()
    });
    let build = hosts
        .iter()
        .find(|(host, _)| host == "Build box")
        .expect("the host is listed");
    assert_eq!(build.1, [4]);
    assert!(hosts.iter().all(|(host, _)| !host.is_empty()), "{hosts:?}");
}

#[gpui::test]
fn an_ssh_pane_is_switched_only_while_the_developer_mode_with_ssh_is_on(cx: &mut TestAppContext) {
    use mimir_core::access::{DeveloperMode, PaneSite};
    use mimir_ui::workspace::ToggleSimpleCommands;
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    assert_eq!(setup.active(), Some(PaneId(3)));
    let events = told(&mut setup);

    // Without the developer mode and its switch SSH the window does not
    // even ask, and says why.
    for developer in [
        DeveloperMode::default(),
        DeveloperMode {
            on: true,
            ssh: false,
            off_at_start: false,
        },
    ] {
        gate_says(&mut setup, &[], developer);
        setup.cx.dispatch_action(ToggleSimpleCommands);
        assert_eq!(*events.borrow(), [], "{developer:?}");
        let said = setup
            .workspace
            .read_with(setup.cx, |workspace, _| {
                workspace.notice().map(str::to_owned)
            })
            .expect("the window says why");
        assert!(said.contains("SSH"), "{said}");
    }

    let with_ssh = DeveloperMode {
        on: true,
        ssh: true,
        off_at_start: false,
    };
    gate_says(&mut setup, &[], with_ssh);
    setup.cx.dispatch_action(ToggleSimpleCommands);
    // Not at one key press: the window asks first (finding T2).
    assert_eq!(decided(&events), []);
    confirm_lift(&mut setup);
    assert_eq!(
        decided(&events),
        [
            confirmed_by_click(mimir_core::access::Widening::SimpleCommandsUnasked { pane: 3 }),
            simple_commands_asked(3, true, PaneSite::Ssh)
        ]
    );
    gate_says(&mut setup, &[3], with_ssh);
    assert!(painted_at(&mut setup, "pane-simple-3").is_some());

    // The core drops it when the mode goes off; the mark goes with it and
    // the window says so.
    gate_says(&mut setup, &[], DeveloperMode::default());
    assert!(painted_at(&mut setup, "pane-simple-3").is_none());
    let said = setup
        .workspace
        .read_with(setup.cx, |workspace, _| {
            workspace.notice().map(str::to_owned)
        })
        .expect("the window says it");
    assert!(said.contains('3'), "{said}");
}

#[gpui::test]
fn the_sidebar_groups_the_panes_of_each_host_by_the_git_directory_they_work_in(
    cx: &mut TestAppContext,
) {
    let mut setup = panes_in_two_worktrees(cx);
    let host = build_box().label();

    // A pane outside any repository stands right under its host, before
    // the groups.
    assert_eq!(
        groups_here(&mut setup),
        [(String::new(), vec![2]), ("~/mimir-rs".to_owned(), vec![1])]
    );
    // Two worktrees of one repository are two groups; in a group the panes
    // stand by their numbers, the groups by their first pane.
    assert_eq!(
        groups_on(&mut setup, &host),
        [
            ("/srv/app".to_owned(), vec![3, 5]),
            ("/srv/app-hotfix".to_owned(), vec![4]),
        ]
    );
    // Each group has a heading of its own in the list.
    let headings: Vec<(String, String)> = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .sidebar()
            .read(cx)
            .lines()
            .into_iter()
            .filter_map(|line| match line {
                mimir_ui::sidebar::Line::Directory { host, path, .. } => Some((host, path)),
                _ => None,
            })
            .collect()
    });
    assert_eq!(headings.len(), 3, "{headings:?}");
    assert_eq!(headings[1], (host.clone(), "/srv/app".to_owned()));
    assert_eq!(headings[2], (host, "/srv/app-hotfix".to_owned()));
}

#[gpui::test]
fn a_pane_of_an_agent_host_or_of_a_profile_without_a_kind_opens_as_before(cx: &mut TestAppContext) {
    for profile in [agent_box(), build_box()] {
        let mut setup = open_two(cx);
        connect_to(&mut setup, profile.clone());
        assert_eq!(isolated(&mut setup), Vec::<u64>::new(), "{profile:?}");
        assert!(
            !row_tags(&mut setup, 3).iter().any(|tag| tag == SERVER_TAG),
            "{profile:?}"
        );
    }
}

#[gpui::test]
fn a_session_of_a_server_from_the_last_run_comes_back_isolated(cx: &mut TestAppContext) {
    // The last run had the pane open to clients: what the profile is for
    // counts now.
    let mut setup = open_with_host_sessions(
        cx,
        layout_with_host(),
        vec![left_on_build_box()],
        vec![mail_server()],
    );

    assert_eq!(isolated(&mut setup), [2]);
    setup.announce(1);
    setup.announce(2);
    assert_eq!(isolated(&mut setup), [2]);
}

#[gpui::test]
fn the_hooks_are_never_offered_for_a_server_and_its_host_is_not_asked_for_claude(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    *setup.core.host_hooks.borrow_mut() = vec![build_box_hooks(false, false)];
    *setup.core.host_file.borrow_mut() = Some(build_box_file(true));

    connect_to(&mut setup, mail_server());

    assert_eq!(setup.core.host_files_asked.get(), 0);
    assert_eq!(hooks_offer_of(&mut setup), None);
    assert!(!painted(&mut setup, "hooks-offer-3"));
    // Not even when an agent is found in its pane.
    *setup.core.states.borrow_mut() =
        vec![pane_agent(3, AgentKind::ClaudeCode, AgentState::Working)];
    a_round(&mut setup);
    assert_eq!(hooks_offer_of(&mut setup), None);
}

#[gpui::test]
fn the_window_tells_the_gate_what_each_profile_is_for(cx: &mut TestAppContext) {
    use mimir_proto::control::ProfileInfo;
    let mut setup = open_two(cx);
    setup.core.profiles.borrow_mut().extend([
        mail_server(),
        SshProfile {
            purpose: Some(mimir_proto::ssh::SshPurpose::AgentHost),
            ..staging()
        },
    ]);
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.load_profiles(window, cx)
        });
    setup.cx.run_until_parked();

    let carried = carry(&mut setup, Tool::ListProfiles {});

    assert_eq!(
        carried,
        Ok(Carried::Profiles(vec![
            ProfileInfo {
                profile: build_box().id,
                name: "Build box".to_owned(),
                purpose: Some(mimir_proto::ssh::SshPurpose::Server),
                hops: 0,
            },
            ProfileInfo {
                profile: staging().id,
                name: "deploy@staging.example.org".to_owned(),
                purpose: Some(mimir_proto::ssh::SshPurpose::AgentHost),
                hops: 0,
            },
        ]))
    );
}

#[gpui::test]
fn a_forward_the_core_refuses_is_refused_with_its_reason(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);
    setup
        .core
        .forward_refusal
        .set(Some(ForwardProblem::NotConnected));

    let carried = carry(&mut setup, add_forward(8080, 5173));

    let refusal = carried.expect_err("refused");
    assert_eq!(refusal.code, RefusalCode::Busy);
    assert!(
        refusal.message.contains("connection"),
        "{}",
        refusal.message
    );
}

#[gpui::test]
fn the_question_about_a_forward_names_profile_and_ports_and_warns(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);

    let _verdict = ask_the_user(
        &mut setup,
        7,
        Tool::AddForward {
            profile: build_box().id,
            local_port: 8080,
            remote_host: Some("127.0.0.1".to_owned()),
            remote_port: 5173,
        },
    );

    let asked = question(&mut setup).expect("the window asks");
    assert!(asked.contains("Build box"), "{asked}");
    assert!(asked.contains("127.0.0.1:8080"), "{asked}");
    assert!(asked.contains("127.0.0.1:5173"), "{asked}");
    // What it means: every program here reaches the host through it.
    assert!(asked.contains("every program"), "{asked}");
    assert!(!asked.contains(&build_box().id), "{asked}");
    // In German as well.
    let german = mimir_ui::text("question.add_forward_warning", "de");
    assert!(german.contains("jedes Programm"), "{german}");
}

#[gpui::test]
fn the_page_ssh_lists_every_forward_and_ends_one(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);
    // Tall enough for the whole page, the editor included.
    setup.cx.simulate_resize(gpui::size(px(1200.), px(4000.)));
    setup.core.forwards.borrow_mut().push(dev_server());

    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);

    let shown = setup.workspace.read_with(setup.cx, |workspace, cx| {
        let page = workspace.ssh_page().expect("the page exists").read(cx);
        page.forwards().to_vec()
    });
    assert_eq!(shown, [dev_server()]);
    assert!(setup.cx.debug_bounds("ssh-forward-0").is_some());
    setup.core.take();

    press(&mut setup, "ssh-forward-end-0");

    assert_eq!(
        setup.core.take(),
        [Request::RemoveForward {
            profile: build_box().id,
            local_port: 3000,
        }]
    );
}

#[gpui::test]
fn without_a_forward_the_page_ssh_says_there_is_none(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);
    // Tall enough for the whole page, the editor included.
    setup.cx.simulate_resize(gpui::size(px(1200.), px(4000.)));

    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);

    assert!(setup.cx.debug_bounds("ssh-forwards-none").is_some());
    assert!(setup.cx.debug_bounds("ssh-forward-0").is_none());
}

#[gpui::test]
fn the_editor_of_a_profile_forwards_a_port_to_localhost_of_its_host(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);
    // Tall enough for the whole page, the editor included.
    setup.cx.simulate_resize(gpui::size(px(1200.), px(4000.)));
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-edit-0");
    setup.core.take();

    type_into_ssh_field(&mut setup, "forward-local", "8080");
    type_into_ssh_field(&mut setup, "forward-remote", "5173");
    press(&mut setup, "ssh-forward-add");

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
    // The editor stays, and nothing of the profile was saved.
    assert_eq!(ssh_rows(&mut setup).0, SshView::Editor);
}

#[gpui::test]
fn a_forward_the_core_refuses_in_the_editor_says_why_there(cx: &mut TestAppContext) {
    let mut setup = with_two_profiles(cx);
    // Tall enough for the whole page, the editor included.
    setup.cx.simulate_resize(gpui::size(px(1200.), px(4000.)));
    setup
        .core
        .forward_refusal
        .set(Some(ForwardProblem::NotConnected));
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    press(&mut setup, "ssh-edit-0");

    type_into_ssh_field(&mut setup, "forward-local", "8080");
    type_into_ssh_field(&mut setup, "forward-remote", "5173");
    press(&mut setup, "ssh-forward-add");

    assert!(setup.cx.debug_bounds("ssh-forward-problem").is_some());
    // A port here below 1024 is not even sent.
    setup.core.take();
    setup.workspace.update(setup.cx, |workspace, cx| {
        let page = workspace.ssh_page().expect("the page exists").clone();
        page.update(cx, |page, cx| page.set_forward_ports("80", "5173", cx));
    });
    setup.cx.run_until_parked();
    press(&mut setup, "ssh-forward-add");
    assert_eq!(setup.core.take(), []);
    assert!(setup.cx.debug_bounds("ssh-forward-problem").is_some());
}

#[gpui::test]
fn the_pane_of_ssh_keygen_is_named_for_the_key_it_makes_without_a_stored_name(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    let pane = make_stick_from_the_page(&mut setup);

    // Where the user looks now: the pane, called for what runs in it.
    assert!(!ssh_shown(&mut setup));
    let heading = heading_of(&mut setup, pane).expect("a heading");
    assert_eq!(heading, "ssh-keygen: new key Stick");
    assert_eq!(label_of(&mut setup, pane), "ssh-keygen: new key Stick");
    // No name of the pane: nothing of it is kept.
    assert_eq!(
        setup.workspace.read_with(setup.cx, |workspace, _| workspace
            .pane_name(PaneId(pane))
            .map(str::to_owned)),
        None
    );
}

#[gpui::test]
fn a_session_that_was_there_after_all_is_not_said_to_be_new(cx: &mut TestAppContext) {
    let mut setup = open_after_restart(cx, &["pane-2"], layout_before_the_restart(), |core| {
        core.reopen_found.set(true)
    });
    setup.announce(1);
    setup.announce(2);

    assert_eq!(restarted_words_of(&mut setup, 2), None);
    assert!(!heading_of(&mut setup, 2)
        .expect("a heading")
        .contains("started anew"));
    assert_eq!(setup.shape(), "[2 1]");
}

#[gpui::test]
fn a_session_of_this_machine_without_a_pane_says_what_runs_in_it_and_since_when(
    cx: &mut TestAppContext,
) {
    cx.update(workspace::init);
    let core = Rc::new(FakeCore::default());
    *core.here.borrow_mut() = vec!["pane-1".to_owned(), "pane-2".to_owned()];
    *core.about.borrow_mut() = vec![SessionOnHost {
        session: "pane-2".to_owned(),
        program: Some("claude".to_owned()),
        // Five minutes short of four hours.
        age_seconds: Some(4 * 3_600 - 300),
        directory: None,
        attached: false,
    }];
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

    assert_eq!(here_without_pane(&mut setup), ["pane-2"]);
    let said = session_text_of(&mut setup, "", "pane-2");
    assert!(said.contains("claude"), "{said}");
    assert!(said.contains("3 h"), "{said}");

    // The age counts on with the clock of the window; this machine is not
    // asked again for it.
    let asked = setup.core.here_questions.get();
    wait(&mut setup, std::time::Duration::from_secs(600));
    let said = session_text_of(&mut setup, "", "pane-2");
    assert!(said.contains("4 h"), "{said}");
    assert_eq!(setup.core.here_questions.get(), asked);

    // A client is told the names, nothing of what runs there.
    let carried = carry(
        &mut setup,
        Tool::ListHostSessions {
            profile: mimir_proto::control::THIS_MACHINE.to_owned(),
        },
    );
    assert!(!format!("{carried:?}").contains("claude"), "{carried:?}");
}

#[gpui::test]
fn a_shell_without_a_session_says_how_it_started_too(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    connect_to(&mut setup, build_box_with(mimir_proto::ssh::SshShell::Own));

    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: None,
        resumed: false,
    });
    // Room for every tag beside the name in a third of the window.
    setup.cx.simulate_resize(size(px(2400.), px(700.)));
    redraw(&mut setup);

    assert!(header_words(&mut setup, 3)
        .iter()
        .any(|tag| tag == "own shell"));
}

#[gpui::test]
fn a_session_taken_up_says_nothing_of_its_shell_and_a_changed_profile_changes_no_tag(
    cx: &mut TestAppContext,
) {
    use mimir_proto::ssh::SshShell;
    // A session that was there keeps the shell it had: Mimir does not know
    // how that one started.
    let mut setup = open_two(cx);
    connect_to(&mut setup, build_box_with(SshShell::Own));
    setup.event(Event::PaneKept {
        pane: PaneId(3),
        session: Some(SESSION_ON_HOST.to_owned()),
        resumed: true,
    });
    assert!(!header_words(&mut setup, 3)
        .iter()
        .any(|tag| tag == "own shell"));

    // What counts is how the shell started: a profile changed afterwards
    // changes nothing at the pane.
    let mut setup = open_two(cx);
    connect_to(&mut setup, build_box_with(SshShell::Own));
    in_a_new_session(&mut setup);
    assert!(header_words(&mut setup, 3)
        .iter()
        .any(|tag| tag == "own shell"));
    *setup.core.profiles.borrow_mut() = vec![build_box_with(SshShell::Clean)];
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.load_profiles(window, cx)
        });
    setup.cx.run_until_parked();
    let words = header_words(&mut setup, 3);
    assert!(words.iter().any(|tag| tag == "own shell"), "{words:?}");
    assert!(!words.iter().any(|tag| tag == "clean shell"), "{words:?}");

    // A pane that goes takes its tag along.
    setup.event(Event::PaneClosed { pane: PaneId(3) });
    assert!(header_words(&mut setup, 3).is_empty());
}

#[gpui::test]
fn a_connection_test_that_logs_in_closes_its_pane_and_says_so(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let asked = test_build_box(&mut setup);
    assert!(asks_for_a_test(&asked), "{asked:?}");
    // Only the test: no pane with a shell or a session.
    assert!(
        !asked
            .iter()
            .any(|request| matches!(request, Request::OpenSshPane { .. })),
        "{asked:?}"
    );
    setup.announce(3);
    assert!(tests_connection(&mut setup, 3));
    // The pane is shown: what ssh asks is answered there.
    assert!(!ssh_shown(&mut setup));
    assert!(setup.pane_bounds(3).size.width > px(0.));

    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Code(0),
    });

    // The login is done: the pane goes, and the window says so.
    assert!(setup
        .core
        .take()
        .contains(&Request::ClosePane { pane: PaneId(3) }));
    let said = notice_of(&mut setup).expect("the user is told");
    assert!(said.contains("Build box"), "{said}");
    assert!(!says_a_failure(&mut setup));
    assert!(!tests_connection(&mut setup, 3));
}

#[gpui::test]
fn a_connection_test_that_fails_keeps_its_pane_and_says_why(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    test_build_box(&mut setup);
    setup.announce(3);
    let failure = ConnectFailure::LoginRefused {
        methods: vec![AuthMethod::PublicKey],
        way: SshAuth::Key,
    };
    setup.event(Event::Output {
        pane: PaneId(3),
        bytes: b"dev@10.0.0.5: Permission denied (publickey).\r\n".to_vec(),
    });
    setup.event(Event::PaneUnreached {
        pane: PaneId(3),
        failure: failure.clone(),
    });
    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Code(255),
    });

    // The pane stays with the words of ssh and Mimir's line in it.
    assert!(!setup
        .core
        .take()
        .contains(&Request::ClosePane { pane: PaneId(3) }));
    assert!(setup.pane_bounds(3).size.width > px(0.));
    assert!(setup.row(3, 0).contains("Permission denied"));
    // The window says that the test failed, in Mimir's words.
    let said = notice_of(&mut setup).expect("the user is told");
    let what = mimir_ui::connect_failure::words(&failure, "en").what;
    assert!(said.contains("Build box") && said.contains(&what), "{said}");
    assert!(says_a_failure(&mut setup));
}

#[gpui::test]
fn a_connection_test_where_a_connection_stands_says_so_and_opens_nothing(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.connection_stands.set(true);

    let asked = test_build_box(&mut setup);

    assert!(asks_for_a_test(&asked), "{asked:?}");
    assert_eq!(setup.core.panes_opened.get(), 2);
    let said = notice_of(&mut setup).expect("the user is told");
    assert!(said.contains("Build box"), "{said}");
    assert!(!says_a_failure(&mut setup));
}

#[gpui::test]
fn switching_a_profile_to_a_key_offers_the_connection_test(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.ssh_keys.borrow_mut().push(listed_key());
    connect_to_build_box(&mut setup);
    insert_public_key(&mut setup, 3);
    let into = painted_at(&mut setup, "key-picker-into-pane-0").expect("into the pane");
    setup.cx.simulate_click(into.center(), Modifiers::none());
    setup.cx.run_until_parked();
    let switch = painted_at(&mut setup, "key-picker-switch").expect("the offer to switch");
    setup.cx.simulate_click(switch.center(), Modifiers::none());
    setup.cx.run_until_parked();
    // Nothing is tested before the user asks: the key may not be on the
    // host yet.
    assert!(!asks_for_a_test(&setup.core.take()));
    assert_eq!(
        setup.workspace.read_with(setup.cx, |workspace, _| workspace
            .connection_test_offered()
            .map(str::to_owned)),
        Some(build_box().id)
    );

    let test = painted_at(&mut setup, "connection-test-offer-test").expect("the offer to test");
    setup.cx.simulate_click(test.center(), Modifiers::none());
    setup.cx.run_until_parked();

    assert!(asks_for_a_test(&setup.core.take()));
    assert!(painted_at(&mut setup, "connection-test-offer").is_none());
}

#[gpui::test]
fn the_offer_to_switch_names_key_and_profile_and_the_test_waits_for_the_host(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.core.ssh_keys.borrow_mut().push(listed_key());
    connect_to_build_box(&mut setup);
    insert_public_key(&mut setup, 3);
    let into = painted_at(&mut setup, "key-picker-into-pane-0").expect("into the pane");
    setup.cx.simulate_click(into.center(), Modifiers::none());
    setup.cx.run_until_parked();

    // Which key, for which profile.
    let offer = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.key_switch_offer());
    assert_eq!(offer.as_deref(), Some("Use Laptop for Build box"));

    let switch = painted_at(&mut setup, "key-picker-switch").expect("the offer to switch");
    setup.cx.simulate_click(switch.center(), Modifiers::none());
    setup.cx.run_until_parked();

    // What was switched, and that the test comes once the command ran on
    // the host; nothing points to where the button is.
    let said = notice_of(&mut setup).expect("the user is told");
    assert!(
        said.contains("Build box") && said.contains("Laptop"),
        "{said}"
    );
    assert!(said.contains("“Test connection”"), "{said}");
    assert!(said.contains("on the host"), "{said}");
    assert!(!said.contains("below"), "{said}");
}

#[test]
fn switching_a_profile_to_a_key_is_said_with_both_names_in_both_languages() {
    use mimir_ui::workspace::{switch_offer_words, switched_words};
    assert_eq!(
        switch_offer_words("laptop", "Agent VM", "en"),
        "Use laptop for Agent VM"
    );
    assert_eq!(
        switch_offer_words("laptop", "Agent VM", "de"),
        "laptop für Agent VM verwenden"
    );
    for (locale, below) in [("en", "below"), ("de", "unten")] {
        let said = switched_words("laptop", "Agent VM", locale);
        assert!(
            said.contains("laptop") && said.contains("Agent VM"),
            "{said}"
        );
        // The button by its own words, and no place it would be in.
        assert!(
            said.contains(&mimir_ui::text("ssh.test", locale)),
            "{locale}: {said}"
        );
        assert!(!said.contains(below), "{locale}: {said}");
    }
}

// The known hosts of the old Mimir (docs/SPEC.md, "Bekannte Hosts der
// Go-Version"): taken over with the profiles, said with them.

#[gpui::test]
fn taking_over_from_the_old_mimir_says_which_known_hosts_were_taken_and_which_clash(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    *setup.core.old_profiles.borrow_mut() = Some(Ok(vec![build_box()]));
    *setup.core.old_known_hosts.borrow_mut() = Some(Response::KnownHostsImported {
        taken: vec!["[10.0.0.6]:2222".to_owned(), "build.example.org".to_owned()],
        taken_hashed: 1,
        known: 4,
        conflicts: vec!["old.example.org".to_owned()],
        conflicts_hashed: 0,
        markers: 1,
        skipped: 2,
    });
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    setup.core.take();

    press(&mut setup, "ssh-import");

    let asked = setup.core.take();
    assert!(asked.contains(&Request::ImportGoProfiles {}), "{asked:?}");
    assert!(asked.contains(&Request::ImportGoKnownHosts {}), "{asked:?}");
    let said = notice_of(&mut setup).expect("the user is told");
    // What became of the profiles, then of the known hosts: the hosts by
    // their names, and the one with another key named on its own.
    let profiles = said.find('1').expect("the profiles are counted");
    let hosts = said.find("build.example.org").expect("the hosts are named");
    assert!(profiles < hosts, "{said}");
    for name in ["[10.0.0.6]:2222", "old.example.org"] {
        assert!(said.contains(name), "{said}");
    }
    // Three taken (two named, one hashed), four known.
    for number in ["3", "4"] {
        assert!(said.contains(number), "{said}");
    }
    assert!(!says_a_failure(&mut setup));
}

#[gpui::test]
fn a_long_list_of_known_hosts_is_cut_and_the_rest_counted(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let taken: Vec<String> = (1..=20)
        .map(|n| format!("host{n:02}.example.org"))
        .collect();
    *setup.core.old_known_hosts.borrow_mut() = Some(Response::KnownHostsImported {
        taken,
        taken_hashed: 0,
        known: 0,
        conflicts: Vec::new(),
        conflicts_hashed: 0,
        markers: 0,
        skipped: 0,
    });
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);

    press(&mut setup, "ssh-import");

    let said = notice_of(&mut setup).expect("the user is told");
    assert!(said.contains("host12.example.org"), "{said}");
    assert!(!said.contains("host13.example.org"), "{said}");
    assert!(said.contains('8'), "{said}");
}

/// M5: the second pane of a held session in a run is held as the first
/// was.
///
/// On the old code the window let go of the session at its first pane: a
/// pane that showed it again after that one was closed reached clients
/// without its entry's seal.
#[gpui::test]
fn every_pane_of_a_held_session_is_held_not_only_the_first(cx: &mut TestAppContext) {
    let mut setup = with_a_session_without_a_pane(cx);
    setup.workspace.update(setup.cx, |workspace, _| {
        workspace.hold_sessions(
            [(WITHOUT_PANE.to_owned(), HELD_ENTRY.to_owned())]
                .into_iter()
                .collect(),
        )
    });
    let events = told(&mut setup);
    let chosen = SidebarEvent::SessionOpenRequested {
        profile: build_box().id,
        session: WITHOUT_PANE.to_owned(),
    };

    choose_in_sidebar(&mut setup, chosen.clone());
    setup.announce(4);
    setup.event(Event::PaneClosed { pane: PaneId(4) });
    choose_in_sidebar(&mut setup, chosen);
    setup.announce(5);

    assert_eq!(
        held_events(&events),
        [(4, HELD_ENTRY.to_owned()), (5, HELD_ENTRY.to_owned())]
    );
}

/// Finding N1 of the fourth review: a pane on a host opened with its
/// profile read restrictively says so, with the reason and what it means
/// (`docs/SPEC.md`, "Dein eigenes Verbinden mit einem Profil ohne gültiges
/// Siegel"). A new event; on the old code there was nothing to say.
#[gpui::test]
fn a_pane_whose_profile_was_read_restrictively_says_why_and_what_that_means(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    connect_to_build_box(&mut setup);
    for (why, word) in [
        (
            mimir_proto::ProfileRestriction::VaultLocked,
            "vault is locked",
        ),
        (
            mimir_proto::ProfileRestriction::SealsUnreadable,
            "seals of the vault do not read",
        ),
        (
            mimir_proto::ProfileRestriction::NotConfirmed,
            "no valid seal",
        ),
    ] {
        setup.event(Event::PaneProfileRestricted {
            pane: PaneId(3),
            why,
        });
        let said = notice_of(&mut setup).expect("the user is told");
        assert!(said.contains("Pane 3"), "{said}");
        assert!(said.contains(word), "{said}");
        assert!(said.contains("no clipboard for the host"), "{said}");
        assert!(said.contains("the checking hook on"), "{said}");
    }
}
