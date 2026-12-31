//! The workspace: the sidebar, the pages of the window, the inbox, the agent panel and the questions it asks.
//! The core here is a stand-in that records requests and answers at once;
//! events are handed to the workspace the way the real core's events are.
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

#[gpui::test]
fn a_new_workspace_asks_for_one_pane_with_the_users_shell(cx: &mut TestAppContext) {
    let setup = open_without_pane(cx);

    assert_eq!(
        setup.core.take(),
        [Request::OpenPane {
            command: None,
            directory: None,
            session: None,
            columns: 80,
            rows: 24,
        }]
    );
}

#[gpui::test]
fn the_close_key_asks_the_core_to_close_the_active_pane(cx: &mut TestAppContext) {
    let setup = open(cx);
    // The shell waits at its prompt: nothing to ask the user about.
    setup.core.shell_waits.set(Some(Some(true)));

    setup.cx.simulate_keystrokes("ctrl-shift-w");
    setup.cx.run_until_parked();

    assert_eq!(
        setup.core.take(),
        [
            Request::ShellWaits { pane: PaneId(1) },
            Request::ClosePane { pane: PaneId(1) }
        ]
    );
    setup.cx.dispatch_action(ClosePane);
    setup.cx.run_until_parked();
    assert_eq!(
        setup.core.take(),
        [
            Request::ShellWaits { pane: PaneId(1) },
            Request::ClosePane { pane: PaneId(1) }
        ],
        "asking twice is harmless"
    );
}

#[gpui::test]
fn the_title_of_a_program_is_kept(cx: &mut TestAppContext) {
    let mut setup = open(cx);

    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some("vim notes.txt".into()),
    });

    assert_eq!(
        setup.workspace.read_with(setup.cx, |workspace, _| workspace
            .pane_title(PaneId(1))
            .map(str::to_owned)),
        Some("vim notes.txt".to_owned())
    );
}

#[gpui::test]
fn a_pane_is_called_by_its_programs_title_and_by_what_it_is_without_one(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let label = |setup: &mut Setup, pane: u64| {
        setup
            .workspace
            .read_with(setup.cx, |workspace, _| workspace.pane_label(PaneId(pane)))
    };

    assert_eq!(label(&mut setup, 1).as_deref(), Some("Shell"));

    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some("vim notes.txt".into()),
    });
    assert_eq!(label(&mut setup, 1).as_deref(), Some("vim notes.txt"));

    // A title of nothing but blanks would leave the header empty.
    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some("  ".into()),
    });
    assert_eq!(label(&mut setup, 1).as_deref(), Some("Shell"));

    setup.event(Event::Title {
        pane: PaneId(1),
        title: None,
    });
    assert_eq!(label(&mut setup, 1).as_deref(), Some("Shell"));
    assert_eq!(label(&mut setup, 9), None, "no such pane");
}

#[gpui::test]
fn the_sidebar_lists_the_panes_by_what_their_headers_say(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    assert_eq!(sidebar_of(&mut setup).0, [(1, "Shell".to_owned())]);

    setup.cx.dispatch_action(SplitRight);
    setup.announce(2);
    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some("vim notes.txt".into()),
    });

    assert_eq!(
        sidebar_of(&mut setup).0,
        [(1, "vim notes.txt".to_owned()), (2, "Shell".to_owned())]
    );
    // All of them under one machine: this one.
    let hosts = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.sidebar().read(cx).overview().hosts.len()
    });
    assert_eq!(hosts, 1);
}

#[gpui::test]
fn the_header_and_the_row_say_name_agent_title_foreground_or_shell_in_this_order(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    let both = |setup: &mut Setup| {
        (
            heading_of(setup, 2).unwrap_or_default(),
            sidebar_of(setup).0[1].1.clone(),
        )
    };
    // Nothing known: the word for a shell, and as pane 1 says the same,
    // the number that tells them apart.
    assert_eq!(
        both(&mut setup),
        ("Shell #2".to_owned(), "Shell #2".to_owned())
    );

    // The program in the foreground and the last part of where it works.
    *setup.core.foregrounds.borrow_mut() = vec![
        in_front(2, Some("vim"), Some("mimir-rs")),
        // A pane the window does not have is not shown.
        in_front(9, Some("top"), None),
    ];
    a_branch_round(&mut setup);
    let front = "vim · mimir-rs".to_owned();
    assert_eq!(both(&mut setup), (front.clone(), front));
    // Only one of the two is said alone.
    *setup.core.foregrounds.borrow_mut() = vec![in_front(2, None, Some("srv"))];
    a_branch_round(&mut setup);
    assert_eq!(both(&mut setup).0, "srv");

    // A title the program set comes before that.
    setup.event(Event::Title {
        pane: PaneId(2),
        title: Some("make test".into()),
    });
    assert_eq!(
        both(&mut setup),
        ("make test".to_owned(), "make test".to_owned())
    );

    // An agent Mimir found comes before the title, by its product name.
    *setup.core.states.borrow_mut() =
        vec![pane_agent(2, AgentKind::ClaudeCode, AgentState::Working)];
    a_round(&mut setup);
    let (header, _) = both(&mut setup);
    assert_eq!(header, "Claude Code");
    *setup.core.states.borrow_mut() = vec![pane_agent(2, AgentKind::OpenCode, AgentState::Working)];
    a_round(&mut setup);
    assert_eq!(both(&mut setup).0, "OpenCode");

    // The name the user gave it comes first.
    name_active_pane(&mut setup, "build");
    assert_eq!(both(&mut setup), ("build".to_owned(), "build".to_owned()));

    // And each falls back when it goes: the agent ends, the name goes.
    *setup.core.states.borrow_mut() = Vec::new();
    a_round(&mut setup);
    setup.cx.simulate_keystrokes("ctrl-shift-r backspace enter");
    assert_eq!(both(&mut setup).0, "make test");
    // The gate is told the title as before, nothing of the rest.
    assert_eq!(panes_for_the_gate(&mut setup)[1].title, "make test");
}

#[gpui::test]
fn a_title_that_changes_while_the_pane_is_open_changes_the_header_and_the_row(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    for title in ["vim a.txt", "vim b.txt", "htop"] {
        setup.event(Event::Title {
            pane: PaneId(1),
            title: Some(title.into()),
        });
        assert_eq!(heading_of(&mut setup, 1).as_deref(), Some(title));
        assert_eq!(sidebar_of(&mut setup).0[0].1, title);
    }
    // A program that takes its title back leaves the next in line.
    *setup.core.foregrounds.borrow_mut() = vec![in_front(1, Some("bash"), Some("u"))];
    a_branch_round(&mut setup);
    setup.event(Event::Title {
        pane: PaneId(1),
        title: None,
    });
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("bash · u"));
}

#[gpui::test]
fn a_named_pane_shows_its_name_in_the_sidebar_and_not_its_branch(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.branches.borrow_mut() = vec![on_branch(1, "main"), on_branch(2, "main")];
    a_branch_round(&mut setup);

    name_active_pane(&mut setup, "build");

    assert_eq!(
        sidebar_of(&mut setup).0,
        [(1, "main".to_owned()), (2, "build".to_owned())]
    );
    // The branch is not forgotten: it is only not what the row says.
    assert_eq!(
        setup.workspace.read_with(setup.cx, |workspace, _| {
            workspace.pane_branch(PaneId(2))
        }),
        Some("main".to_owned())
    );
}

#[gpui::test]
fn where_in_git_the_panes_work_is_asked_less_often_than_what_the_agents_do(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    // From the start, for all panes at once.
    let asked = setup.core.branches_asked.get();
    assert!(asked >= 1);
    // Not with every question about the agents,
    a_round(&mut setup);
    assert_eq!(setup.core.branches_asked.get(), asked);
    // but once in its own while.
    a_branch_round(&mut setup);
    assert_eq!(setup.core.branches_asked.get(), asked + 1);
}

#[gpui::test]
fn the_sidebar_picks_out_the_pane_with_the_keyboard(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.cx.dispatch_action(SplitRight);
    setup.announce(2);
    assert_eq!(sidebar_of(&mut setup).1, Some(PaneId(2)));

    setup.cx.simulate_keystrokes("ctrl-shift-left");

    assert_eq!(sidebar_of(&mut setup).1, Some(PaneId(1)));
}

#[gpui::test]
fn a_pane_chosen_in_the_sidebar_gets_the_keyboard(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.cx.dispatch_action(SplitRight);
    setup.announce(2);
    setup.core.take();

    let sidebar = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.sidebar().clone());
    sidebar.update(setup.cx, |_, cx| {
        cx.emit(SidebarEvent::PaneChosen(PaneId(1)))
    });
    setup.cx.run_until_parked();

    assert_eq!(setup.active(), Some(PaneId(1)));
    // What is typed now goes to that pane.
    setup.cx.simulate_keystrokes("x");
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(1),
            bytes: b"x".to_vec()
        }]
    );
}

#[gpui::test]
fn a_pane_that_is_gone_leaves_the_sidebar(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.cx.dispatch_action(SplitRight);
    setup.announce(2);

    setup.event(Event::PaneClosed { pane: PaneId(1) });

    assert_eq!(
        sidebar_of(&mut setup),
        (vec![(2, "Shell".to_owned())], Some(PaneId(2)))
    );
}

#[gpui::test]
fn the_sidebar_can_be_put_away_and_the_panes_take_its_room(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let shown = |setup: &mut Setup| {
        setup
            .workspace
            .read_with(setup.cx, |workspace, _| workspace.sidebar_shown())
    };
    assert!(shown(&mut setup), "the sidebar is there from the start");
    let beside = setup.pane_bounds(1);
    assert_eq!(beside.left(), px(mimir_ui::theme::SIDEBAR_WIDTH));

    setup.cx.simulate_keystrokes("ctrl-shift-b");
    assert!(!shown(&mut setup));
    assert_eq!(setup.pane_bounds(1).left(), px(0.));
    assert!(setup.pane_bounds(1).size.width > beside.size.width);
    // The keyboard stays with the pane.
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert_eq!(setup.core.take().len(), 1);

    setup.cx.dispatch_action(ToggleSidebar);
    assert!(shown(&mut setup));
    assert_eq!(setup.pane_bounds(1), beside);
}

#[gpui::test]
fn the_edge_of_the_sidebar_follows_the_pointer(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let start = sidebar_width(&mut setup);
    assert_eq!(start, px(mimir_ui::theme::SIDEBAR_WIDTH));
    let edge = sidebar_edge(&mut setup);

    setup.press(edge);
    setup.drag_to(point(edge.x + px(60.), edge.y));
    assert!(near(sidebar_width(&mut setup), start + px(60.)));

    setup.drag_to(point(edge.x - px(40.), edge.y + px(90.)));
    setup.release(point(edge.x - px(40.), edge.y + px(90.)));
    assert!(near(sidebar_width(&mut setup), start - px(40.)));

    // Released, it stays where it is.
    setup.move_to(point(edge.x + px(200.), edge.y));
    assert!(near(sidebar_width(&mut setup), start - px(40.)));
    // The press on the edge was no click into the pane or the sidebar: the
    // keyboard is where it was.
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(1),
            bytes: b"x".to_vec()
        }]
    );
}

#[gpui::test]
fn the_edge_of_the_sidebar_follows_a_pointer_that_reports_faster_than_the_window_paints(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    let start = sidebar_width(&mut setup);
    let edge = sidebar_edge(&mut setup);
    let window = setup.pane_bounds(1).right();
    let at = |x: f32| point(edge.x + px(x), edge.y);

    // Three reports between two frames, each a step further right: the
    // edge is where the last one put it, not a step further for each.
    setup.press(edge);
    setup.drag_through_within_a_frame(&[at(20.), at(40.), at(60.)]);
    assert!(
        near(sidebar_width(&mut setup), start + px(60.)),
        "{:?} after three steps to the right from {start:?}",
        sidebar_width(&mut setup)
    );

    // Back past where it began, the same way.
    setup.drag_through_within_a_frame(&[at(30.), at(0.), at(-20.), at(-40.)]);
    assert!(
        near(sidebar_width(&mut setup), start - px(40.)),
        "{:?} after four steps to the left",
        sidebar_width(&mut setup)
    );

    // The limits hold within a frame as well: half the window at most,
    // and the least width, each reached in several reports.
    let far = |x: Pixels| point(x, edge.y);
    setup.drag_through_within_a_frame(&[
        far(window * 0.4),
        far(window * 0.7),
        far(window - px(5.)),
    ]);
    assert!(
        near(sidebar_width(&mut setup), window / 2.),
        "{:?} at the widest, of a window of {window:?}",
        sidebar_width(&mut setup)
    );
    setup.drag_through_within_a_frame(&[far(window * 0.3), far(px(40.)), far(px(3.))]);
    assert_eq!(
        sidebar_width(&mut setup),
        px(mimir_ui::sidebar::least_width())
    );
    setup.release(far(px(3.)));
}

#[gpui::test]
fn the_sidebar_keeps_a_least_width_and_leaves_the_panes_half_the_window(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let edge = sidebar_edge(&mut setup);
    let window = setup.pane_bounds(1).right();

    setup.press(edge);
    setup.drag_to(point(px(3.), edge.y));
    assert_eq!(
        sidebar_width(&mut setup),
        px(mimir_ui::sidebar::least_width())
    );

    setup.drag_to(point(window - px(5.), edge.y));
    assert!(near(sidebar_width(&mut setup), window / 2.));
    setup.release(point(window - px(5.), edge.y));
}

#[gpui::test]
fn escape_puts_the_edge_of_the_sidebar_back(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let start = sidebar_width(&mut setup);
    let edge = sidebar_edge(&mut setup);
    setup.press(edge);
    setup.drag_to(point(edge.x + px(80.), edge.y));
    setup.core.take();

    setup.cx.simulate_keystrokes("escape");

    assert_eq!(sidebar_width(&mut setup), start);
    assert_eq!(
        setup.core.take(),
        [],
        "the key was not input for the program"
    );
    setup.drag_to(point(edge.x + px(120.), edge.y));
    assert_eq!(sidebar_width(&mut setup), start);
}

#[gpui::test]
fn a_sidebar_that_was_put_away_comes_back_as_wide_as_it_was(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let edge = sidebar_edge(&mut setup);
    setup.press(edge);
    setup.drag_to(point(edge.x - px(30.), edge.y));
    setup.release(point(edge.x - px(30.), edge.y));
    let narrow = sidebar_width(&mut setup);

    setup.cx.dispatch_action(ToggleSidebar);
    assert_eq!(sidebar_width(&mut setup), px(0.));
    // Nothing to take hold of where the edge was.
    setup.press(point(px(0.), edge.y));
    setup.drag_to(point(px(100.), edge.y));
    setup.release(point(px(100.), edge.y));
    assert_eq!(sidebar_width(&mut setup), px(0.));

    setup.cx.dispatch_action(ToggleSidebar);
    assert_eq!(sidebar_width(&mut setup), narrow);
}

#[gpui::test]
fn choosing_a_minimised_pane_in_the_sidebar_brings_it_back(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);
    setup.cx.dispatch_action(MinimizePane);
    let sidebar = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.sidebar().clone());

    sidebar.update(setup.cx, |_, cx| {
        cx.emit(SidebarEvent::PaneChosen(PaneId(3)))
    });
    setup.cx.run_until_parked();

    assert_eq!(setup.shape(), "[1 {2 3}]");
    assert_eq!(setup.active(), Some(PaneId(3)));
    assert_eq!(minimised(&mut setup), [] as [u64; 0]);
}

#[gpui::test]
fn a_pane_chosen_in_the_sidebar_while_another_is_zoomed_is_shown(cx: &mut TestAppContext) {
    let mut setup = open_one_beside_two(cx);
    setup.cx.dispatch_action(ZoomPane);
    let sidebar = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.sidebar().clone());

    sidebar.update(setup.cx, |_, cx| {
        cx.emit(SidebarEvent::PaneChosen(PaneId(1)))
    });
    setup.cx.run_until_parked();

    assert_eq!(zoomed(&mut setup), None);
    assert_eq!(setup.active(), Some(PaneId(1)));
}

#[gpui::test]
fn the_close_button_asks_the_core_to_close_its_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // The shell waits at its prompt: nothing to ask the user about.
    setup.core.shell_waits.set(Some(Some(true)));

    click_button(&mut setup, 1, HeaderButton::Close);
    setup.cx.run_until_parked();

    assert_eq!(
        setup.core.take(),
        [
            Request::ShellWaits { pane: PaneId(1) },
            Request::ClosePane { pane: PaneId(1) }
        ]
    );
    // The pane goes when the core says so.
    assert_eq!(setup.shape(), "[1 2]");
}

#[gpui::test]
fn the_settings_row_of_the_sidebar_opens_the_settings_in_the_place_of_the_panes(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    let panes_began = setup.pane_bounds(1).left();
    assert!(!settings_shown(&mut setup));

    choose_in_sidebar(&mut setup, SidebarEvent::SettingsRequested);

    assert!(settings_shown(&mut setup));
    let page = setup
        .cx
        .debug_bounds("settings-page")
        .expect("the page was painted");
    assert_eq!(
        page.left(),
        panes_began,
        "right of the sidebar, where the panes were"
    );
    // The panes are not shown, and nothing was said to the core: their
    // programs run on behind the page.
    let hidden = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.pane_bounds(PaneId(1)));
    assert_eq!(hidden, None);
    assert_eq!(setup.core.take(), []);
    assert_eq!(setup.shape(), "[1 2]");
    // What is typed now is not input for a program.
    setup.cx.simulate_keystrokes("x");
    assert_eq!(setup.core.take(), []);
    // A program may write while the page is shown.
    setup.event(Event::Output {
        pane: PaneId(1),
        bytes: b"behind the page".to_vec(),
    });
}

#[gpui::test]
fn the_key_for_the_settings_opens_them_and_escape_goes_back_to_the_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    setup.cx.simulate_keystrokes("ctrl-,");
    assert!(settings_shown(&mut setup));

    setup.cx.simulate_keystrokes("escape");
    assert!(!settings_shown(&mut setup));
    assert_eq!(setup.core.take(), [], "the key was not input for a program");
    // The pane that had the keyboard has it again.
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.cx.simulate_keystrokes("x");
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(2),
            bytes: b"x".to_vec()
        }]
    );
    assert!(setup.cx.debug_bounds("settings-page").is_none());
    assert!(setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.pane_bounds(PaneId(1)))
        .is_some());
}

#[gpui::test]
fn choosing_a_pane_in_the_sidebar_leaves_the_settings(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(OpenSettings);

    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(1)));

    assert!(!settings_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(1)));
}

#[gpui::test]
fn a_new_pane_leaves_the_settings(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(OpenSettings);

    // The keys of the window work on the page too.
    setup.cx.simulate_keystrokes("ctrl-shift-d");
    assert!(matches!(setup.core.take()[..], [Request::OpenPane { .. }]));
    setup.announce(3);

    assert!(!settings_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(3)));
}

#[gpui::test]
fn the_settings_say_what_this_installation_does(cx: &mut TestAppContext) {
    use mimir_ui::settings_page::SettingsInfo;
    let setup = open(cx);
    let info = SettingsInfo {
        file: Some("/home/someone/.config/mimir-rs/settings.json".into()),
        software: true,
        ..SettingsInfo::default()
    };
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_settings_info(info.clone(), cx)
    });

    setup.cx.dispatch_action(OpenSettings);

    let shown = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .settings_page()
            .map(|page| page.read(cx).info().clone())
    });
    assert_eq!(shown, Some(info));
}

/// `docs/SPEC.md`, "Instanzen": the user's click copies the profiles, and
/// the window says what came of it and what is left to do.
#[gpui::test]
fn copying_the_profiles_of_the_own_mimir_asks_the_core_and_says_what_came_of_it(
    cx: &mut TestAppContext,
) {
    use mimir_ui::settings_page::SettingsInfo;
    let mut setup = open(cx);
    let info = SettingsInfo {
        instance: Some("dev".to_owned()),
        production: Some("/home/someone/.local/share/mimir-rs".into()),
        ..SettingsInfo::default()
    };
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_settings_info(info, cx)
    });
    *setup.core.old_profiles.borrow_mut() = Some(Ok(vec![build_box()]));
    setup.cx.dispatch_action(OpenSettings);
    setup.core.take();

    setup.cx.simulate_keystrokes("tab tab enter");

    let asked = setup.core.take();
    assert!(
        asked.contains(&Request::CopyProductionProfiles {}),
        "{asked:?}"
    );
    let said = notice_of(&mut setup).expect("the user is told");
    for part in ["1 copied", "1 already here", "2 not usable", "AI"] {
        assert!(said.contains(part), "{said}");
    }
    assert!(!says_a_failure(&mut setup));

    *setup.core.old_profiles.borrow_mut() = Some(Err("no way in".to_owned()));
    setup.cx.simulate_keystrokes("enter");
    let said = notice_of(&mut setup).expect("the user is told");
    assert!(said.contains("no way in"), "{said}");
    assert!(says_a_failure(&mut setup));
}

#[gpui::test]
fn every_shortcut_the_settings_list_is_bound_to_its_keys(cx: &mut TestAppContext) {
    let setup = open(cx);
    let bound: Vec<String> = setup.cx.update(|_, cx| {
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        keymap
            .bindings()
            .map(|binding| {
                binding
                    .keystrokes()
                    .iter()
                    .map(|keystroke| {
                        let modifiers = keystroke.modifiers();
                        let mut keys = String::new();
                        for (held, name) in [
                            (modifiers.control, "ctrl-"),
                            (modifiers.shift, "shift-"),
                            (modifiers.alt, "alt-"),
                        ] {
                            if held {
                                keys.push_str(name);
                            }
                        }
                        keys + keystroke.key()
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect()
    });

    for shortcut in mimir_ui::shortcuts::all() {
        // Escape is handled where it is needed, not through the key map of
        // the window.
        if shortcut.keys == "escape" && shortcut.scope == mimir_ui::shortcuts::Scope::Window {
            continue;
        }
        assert!(
            bound.iter().any(|keys| keys == shortcut.keys),
            "{} is listed but bound to nothing; bound are {bound:?}",
            shortcut.keys
        );
    }
}

#[gpui::test]
fn the_ai_row_of_the_sidebar_opens_the_page_about_ai_in_the_place_of_the_panes(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    let panes_began = setup.pane_bounds(1).left();

    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);

    assert!(ai_shown(&mut setup));
    let page = setup
        .cx
        .debug_bounds("ai-page")
        .expect("the page was painted");
    assert_eq!(page.left(), panes_began);
    assert_eq!(setup.core.take(), [], "nothing is said to the core");
    // The keys are not input for a program, and Escape leads back.
    setup.cx.simulate_keystrokes("x escape");
    assert_eq!(setup.core.take(), []);
    assert!(!ai_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(2)));
}

#[gpui::test]
fn one_page_stands_in_the_place_of_the_panes_at_a_time(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    choose_in_sidebar(&mut setup, SidebarEvent::SettingsRequested);
    assert!(settings_shown(&mut setup));
    assert!(!ai_shown(&mut setup));
    assert!(setup.cx.debug_bounds("ai-page").is_none());

    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    assert!(ai_shown(&mut setup));
    assert!(!settings_shown(&mut setup));

    // A pane chosen in the sidebar leaves whichever page is shown.
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(1)));
    assert!(!ai_shown(&mut setup) && !settings_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(1)));
}

#[gpui::test]
fn the_page_about_ai_shows_the_state_it_is_given_before_and_after_it_opens(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_ai_state(access_on(), 1_766_160_000_000, cx)
    });

    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);

    let shown = |setup: &mut Setup| {
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            workspace
                .ai_page()
                .map(|page| page.read(cx).state().clone())
        })
    };
    assert_eq!(shown(&mut setup), Some(access_on()));
    // What changes while the page is open is shown at once.
    let off = mimir_ui::ai_page::AiState::default();
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_ai_state(off.clone(), 1_766_160_005_000, cx)
    });
    assert_eq!(shown(&mut setup), Some(off));
}

#[gpui::test]
fn opening_the_page_about_ai_asks_its_owner_for_what_is_true_now(cx: &mut TestAppContext) {
    use mimir_ui::ai_page::AiPageEvent;
    let mut setup = open(cx);
    let events = told(&mut setup);

    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);

    assert_eq!(
        *events.borrow(),
        [WorkspaceEvent::Ai(AiPageEvent::StateRequested)]
    );
}

#[gpui::test]
fn a_switch_on_the_page_about_ai_is_passed_on_and_decides_nothing_here(cx: &mut TestAppContext) {
    use mimir_ui::ai_page::AiPageEvent;
    let mut setup = open(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    let events = told(&mut setup);

    press(&mut setup, "ai-access");

    // Switching access on gives an AI more: not at one click (finding
    // GF-M4 of the review of 24 December 2026). The window asks first, and
    // passes the switch on with the user's yes.
    assert_eq!(decided(&events), []);
    confirm_lift(&mut setup);
    assert_eq!(
        decided(&events),
        [
            confirmed_by_click(mimir_core::access::Widening::AccessOn),
            WorkspaceEvent::Ai(AiPageEvent::AccessToggled(true))
        ]
    );
    // The page shows what is true, and nobody has said yet that it is on.
    let enabled = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .ai_page()
            .map(|page| page.read(cx).state().enabled)
    });
    assert_eq!(enabled, Some(false));
    assert_eq!(setup.core.take(), [], "nothing of this is for a program");
}

#[gpui::test]
fn copy_on_the_page_about_ai_puts_the_command_into_the_clipboard(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_ai_state(access_on(), 1_766_160_000_000, cx)
    });
    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    // The page is long; the window is made tall enough to show the command.
    setup.cx.simulate_resize(gpui::size(px(1200.), px(14000.)));
    setup.cx.run_until_parked();

    press(&mut setup, "ai-copy");

    let copied = setup.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(
        copied.as_deref(),
        Some("claude mcp add mimir -- /opt/mimir/mimir mcp")
    );
}

#[gpui::test]
fn the_first_nine_panes_of_the_sidebar_have_a_digit(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    for pane in 2..=11 {
        setup.cx.dispatch_action(SplitRight);
        setup.announce(pane);
    }

    let digits = digits(&mut setup);

    assert_eq!(digits.len(), 11);
    for (index, (pane, digit)) in digits.iter().enumerate() {
        assert_eq!(*pane, index as u64 + 1);
        let expected = (index < 9).then_some(index as u8 + 1);
        assert_eq!(*digit, expected, "pane {pane}");
    }
}

#[gpui::test]
fn ctrl_shift_and_a_digit_leave_a_page_and_a_zoom(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    setup.cx.dispatch_action(ZoomPane);
    setup.cx.dispatch_action(OpenSettings);

    setup.cx.simulate_keystrokes("ctrl-shift-2");

    assert!(!settings_shown(&mut setup));
    assert_eq!(zoomed(&mut setup), None);
    assert_eq!(setup.active(), Some(PaneId(2)));
}

#[gpui::test]
fn the_sidebar_names_the_machine_as_the_core_calls_it(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    let host = |setup: &mut Setup| {
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            workspace.sidebar().read(cx).overview().hosts[0]
                .host
                .clone()
        })
    };

    // Until the core has said what the machine is called, a word for it:
    // the interface does not look into the system by itself.
    assert_eq!(host(&mut setup), "This machine");

    setup
        .workspace
        .update(setup.cx, |workspace, cx| workspace.set_host("pi5", cx));

    assert_eq!(host(&mut setup), "pi5");
}

#[gpui::test]
fn each_answer_to_an_attempt_at_the_key_reaches_the_page_in_its_own_words(cx: &mut TestAppContext) {
    let mut setup = open_vault_with(cx, VaultStatus::Locked, vec![master_way(), desk_key()]);
    press(&mut setup, "vault-way-open-1");

    let error = |code| Response::Error {
        code,
        message: "the core's own words".into(),
    };
    let cases = [
        // Mimir held the PIN back.
        (
            Response::KeyHeld {
                why: KeyHeld::Reserve,
                tries: Some(3),
            },
            "Mimir sent no PIN: only the reserve is left on the key. No try is gone. Tries left \
             on the key: 3.",
            false,
        ),
        // Another request is at the key.
        (
            error(ErrorCode::Busy),
            "Another request is at the hardware key. Wait for its answer, then try again.",
            false,
        ),
        // The key answered, and is no key of this vault.
        (
            error(ErrorCode::WrongSecret),
            "The key answered, but it is not a key of this vault.",
            false,
        ),
        // What the page has no words of its own for: it says that it did
        // not work, and the bar at the bottom says what the core said.
        (
            error(ErrorCode::Invalid),
            "That did not work. The bar at the bottom of the window says why. This page shows what \
             holds now; look, then try again.",
            true,
        ),
    ];
    for (answer, words, at_the_bottom) in cases {
        *setup.core.key_answer.borrow_mut() = Some(answer);
        type_into_vault_field(&mut setup, "vault-pin", PIN);
        press(&mut setup, "vault-open-with-key");

        assert_eq!(vault_problem(&mut setup).as_deref(), Some(words));
        let notice = notice_of(&mut setup);
        assert_eq!(notice.is_some(), at_the_bottom, "{words}: {notice:?}");
        assert_eq!(vault_status(&mut setup), Some(VaultStatus::Locked));
        // The PIN went out once.
        let sent = setup
            .core
            .take()
            .iter()
            .filter(|request| matches!(request, Request::UnlockVaultWithKey { .. }))
            .count();
        assert_eq!(sent, 1, "{words}");
    }
    let notice = notice_of(&mut setup).unwrap_or_default();
    assert!(notice.contains("the core's own words"), "{notice}");
}

#[gpui::test]
fn a_pane_is_isolated_in_the_window_and_the_window_says_so(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let events = Rc::new(RefCell::new(Vec::new()));
    setup.cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&setup.workspace, move |_, event: &WorkspaceEvent, _| {
            events.borrow_mut().push(event.clone())
        })
        .detach();
    });

    setup.cx.dispatch_action(ToggleIsolation);

    assert_eq!(isolated(&mut setup), [2]);
    assert_eq!(
        *events.borrow(),
        [WorkspaceEvent::Isolated {
            pane: PaneId(2),
            isolated: true
        }]
    );
    // Header and sidebar say it; the other pane is as it was.
    // Isolation is a tag of the row that never gives way (no longer a part
    // of the label).
    let tags_2 = sidebar_tags_of(&mut setup, 2);
    let tags_1 = sidebar_tags_of(&mut setup, 1);
    assert!(tags_2.iter().any(|tag| tag == "isolated"), "{tags_2:?}");
    assert!(!tags_1.iter().any(|tag| tag == "isolated"), "{tags_1:?}");
    // The gate is still told that the pane exists: it has to count it.
    assert_eq!(panes_for_the_gate(&mut setup).len(), 2);

    // Ending it is not done at one key press: the window asks first
    // (finding T2 of the threat model; `workspace_confirm_lift.rs`).
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [2]);
    confirm_lift(&mut setup);
    assert_eq!(isolated(&mut setup), Vec::<u64>::new());
    assert_eq!(
        events.borrow().last(),
        Some(&WorkspaceEvent::Isolated {
            pane: PaneId(2),
            isolated: false
        })
    );
    // None of this is anything for a program.
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn a_name_the_gate_did_not_clean_is_not_given_to_a_new_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    let tool = Tool::OpenPane {
        beside: Some(1),
        side: None,
        name: Some("a\u{202e}b".to_owned()),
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
    assert_eq!(name_of(&mut setup, 3), None);
}

#[gpui::test]
fn the_question_for_a_key_names_the_key_and_the_pane(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);

    let verdict = ask_the_user(
        &mut setup,
        1,
        Tool::SendKey {
            pane: 1,
            key: NamedKey::CtrlD,
        },
    );

    let asked = question(&mut setup).expect("the window asks");
    assert!(asked.contains("claude-code"), "{asked}");
    assert!(asked.contains("ctrl_d"), "{asked}");
    assert!(asked.contains('1'), "{asked}");
    assert!(!asked.contains("send_key"), "{asked}");
    drop(verdict);
    assert_eq!(setup.core.take(), [], "nothing was sent to a program");
}

#[gpui::test]
fn the_question_for_a_name_shows_the_pane_the_old_and_the_new_name_and_two_answers(
    cx: &mut TestAppContext,
) {
    use mimir_core::access::{offer_for, Check, Verdict as Answer};
    let mut setup = open_two(cx);
    assert_eq!(
        carry(
            &mut setup,
            Tool::NamePane {
                pane: 2,
                name: "db-test".into()
            }
        ),
        Ok(Carried::Changed(Change::Named { pane: 2 }))
    );
    let tool = Tool::NamePane {
        pane: 2,
        name: "db-prod".into(),
    };
    let offer = offer_for(&tool);
    let mut verdict = ask_with_check(&mut setup, 1, tool, Check::default(), offer);

    let asked = question(&mut setup).expect("the window asks");
    for part in ["claude-code", "2", "db-test", "db-prod"] {
        assert!(asked.contains(part), "{part}: {asked}");
    }
    // Once and no, nothing for the pane and nothing for good.
    assert!(setup.cx.debug_bounds("ai-question-allow").is_some());
    assert!(setup.cx.debug_bounds("ai-question-refuse").is_some());
    assert!(setup.cx.debug_bounds("ai-question-pane").is_none());
    assert!(setup.cx.debug_bounds("ai-question-always").is_none());
    let_the_question_be_read(&mut setup);
    press(&mut setup, "ai-question-allow");
    assert_eq!(verdict.try_recv().ok(), Some(Answer::Once));

    // Taking a name away says so.
    let tool = Tool::NamePane {
        pane: 1,
        name: String::new(),
    };
    let offer = offer_for(&tool);
    let _verdict = ask_with_check(&mut setup, 2, tool, Check::default(), offer);
    let asked = question(&mut setup).expect("the window asks");
    assert!(asked.contains("take the name away"), "{asked}");
    assert_eq!(setup.core.take(), [], "the window only answers");
}

#[gpui::test]
fn what_the_user_types_while_a_question_stands_is_no_answer(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let mut verdict = ask_the_user(&mut setup, 1, Tool::SendEnter { pane: 1 });

    // Enter, y and Escape go to the program the user is working in. A
    // question that took the keyboard would turn a keystroke meant for
    // the shell into a yes.
    setup.cx.simulate_keystrokes("enter");
    setup.cx.simulate_input("y");
    setup.cx.simulate_keystrokes("escape");

    assert_eq!(answered(&mut verdict), None);
    assert!(question(&mut setup).is_some());
    let typed = setup.core.take();
    assert!(
        matches!(
            typed.first(),
            Some(Request::Input { pane: PaneId(2), bytes }) if bytes == b"\r"
        ),
        "{typed:?}"
    );
}

#[gpui::test]
fn a_long_text_stands_whole_in_the_question_which_says_how_much_there_is(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let tool = Tool::WriteText {
        pane: 1,
        text: format!("echo hello\n{}\nrm -rf notes\n", "x".repeat(5000)),
    };

    let _verdict = ask_the_user(&mut setup, 1, tool);

    let asked = question(&mut setup).expect("the window asks");
    // What stands far behind the beginning runs as well.
    let whole = format!("echo hello⏎{}⏎rm -rf notes⏎", "x".repeat(5000));
    assert!(asked.contains(&whole), "{asked}");
    assert!(
        asked.contains("5025 characters in 3 lines"),
        "it says how long it is: {asked}"
    );
}

#[gpui::test]
fn a_command_is_shown_last_with_what_hides_in_it_written_out(cx: &mut TestAppContext) {
    use mimir_core::access::{Check, Offer};
    use mimir_core::command::Danger;
    let mut setup = open_two(cx);
    let check = Check {
        dangers: vec![Danger::Remove],
        ..Check::default()
    };
    let command = "echo \u{202e}olleh\u{200b}\u{e0041}\u{ad} Refuse?";
    let _verdict = ask_with_check(
        &mut setup,
        1,
        Tool::RunCommand {
            pane: 1,
            command: command.to_owned(),
        },
        check,
        Offer::Once,
    );
    let _other = ask_the_user(&mut setup, 2, Tool::ClosePane { pane: 2 });

    let asked = question(&mut setup).expect("the window asks");
    let shown = "echo \\u{202e}olleh\\u{200b}\\u{e0041}\\u{ad} Refuse?";
    // Nothing of Mimir's follows what the client wrote: neither the
    // warning nor how many wait could be pushed out of sight or imitated.
    assert!(asked.ends_with(shown), "{asked}");
    assert!(asked.contains("Warning"), "{asked}");
    assert!(asked.contains("1 more wait"), "{asked}");
    assert!(asked.contains("characters in one line"), "{asked}");
    assert!(
        !asked.chars().any(mimir_proto::hidden::is_hidden),
        "{asked:?}"
    );
}

#[gpui::test]
fn a_question_that_has_just_come_up_takes_neither_a_click_nor_a_key(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let mut first = ask_the_user(&mut setup, 1, Tool::SendEnter { pane: 1 });
    let mut second = ask_the_user(&mut setup, 2, Tool::ClosePane { pane: 2 });

    // Not seen yet: the window is not the active one.
    press(&mut setup, "ai-question-allow");
    assert_eq!(answered(&mut first), None);

    // Seen, but only just.
    setup.cx.update(|window, _| window.activate_window());
    setup.cx.run_until_parked();
    press(&mut setup, "ai-question-allow");
    setup.cx.simulate_keystrokes("ctrl-shift-y");
    setup.cx.simulate_keystrokes("ctrl-shift-n");
    let almost = mimir_ui::workspace::ANSWER_REST - std::time::Duration::from_millis(1);
    setup.cx.executor().advance_clock(almost);
    setup.cx.run_until_parked();
    press(&mut setup, "ai-question-allow");
    assert_eq!(answered(&mut first), None);

    // Read: it takes the answer. The second click of a double click, and a
    // key pressed twice, fall on the next question, which takes none yet.
    setup
        .cx
        .executor()
        .advance_clock(std::time::Duration::from_millis(1));
    setup.cx.run_until_parked();
    press(&mut setup, "ai-question-allow");
    assert_eq!(answered(&mut first), Some(true));
    press(&mut setup, "ai-question-allow");
    setup.cx.simulate_keystrokes("ctrl-shift-y");
    assert_eq!(answered(&mut second), None);
    assert!(question(&mut setup).is_some(), "the second still stands");

    let_the_question_be_read(&mut setup);
    setup.cx.simulate_keystrokes("ctrl-shift-y");
    assert_eq!(answered(&mut second), Some(true));
}

#[gpui::test]
fn an_answer_to_a_question_that_is_gone_does_not_answer_the_next(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let _first = ask_the_user(&mut setup, 1, Tool::SendEnter { pane: 1 });
    let mut second = ask_the_user(&mut setup, 2, Tool::ClosePane { pane: 2 });
    let_the_question_be_read(&mut setup);
    let place = setup
        .cx
        .debug_bounds("ai-question-allow")
        .expect("the first question is drawn");

    // The gate takes the first back, and the second comes to the front, all
    // before the window is drawn again: the user still sees the first.
    let workspace = setup.workspace.clone();
    setup.cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.handle_ask(Ask::Withdraw { id: 1 }, window, cx)
        });
        window.dispatch_event(
            PlatformInput::MouseDown(gpui::MouseDownEvent {
                button: MouseButton::Left,
                position: place.center(),
                modifiers: Modifiers::none(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
    });
    setup.cx.run_until_parked();

    assert_eq!(answered(&mut second), None);
    let asked = question(&mut setup).expect("the second question stands");
    assert!(asked.contains("close pane 2"), "{asked}");

    // It is the number of the question that decides, not only the pause:
    // the second takes answers by now, and still none meant for the first.
    let_the_question_be_read(&mut setup);
    let answer = |setup: &mut Setup, id: u64| {
        setup
            .workspace
            .update_in(setup.cx, |workspace, window, cx| {
                workspace.answer_question(id, mimir_core::access::Verdict::Once, window, cx)
            });
        setup.cx.run_until_parked();
    };
    answer(&mut setup, 1);
    assert_eq!(answered(&mut second), None);
    answer(&mut setup, 2);
    assert_eq!(answered(&mut second), Some(true));
}

#[gpui::test]
fn a_question_the_gate_took_back_leaves_the_window(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let mut verdict = ask_the_user(&mut setup, 7, Tool::SendEnter { pane: 1 });

    // The client is gone or the time is up: the gate withdraws.
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::Withdraw { id: 7 }, window, cx)
        });
    setup.cx.run_until_parked();

    assert_eq!(question(&mut setup), None);
    // Nobody said yes: the one who asked hears that the question is gone.
    assert!(matches!(
        verdict.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Closed)
    ));
    // Taking back a question that is not there changes nothing.
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::Withdraw { id: 99 }, window, cx)
        });
}

#[gpui::test]
fn questions_wait_in_line_and_each_gets_its_own_answer(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let mut first = ask_the_user(&mut setup, 1, Tool::SendEnter { pane: 1 });
    let mut second = ask_the_user(&mut setup, 2, Tool::ClosePane { pane: 2 });

    // One question at a time; the count says that more wait.
    let asked = question(&mut setup).expect("the window asks");
    assert!(asked.contains("Enter"), "{asked}");
    let_the_question_be_read(&mut setup);
    press(&mut setup, "ai-question-refuse");

    assert_eq!(answered(&mut first), Some(false));
    assert_eq!(answered(&mut second), None);
    let asked = question(&mut setup).expect("the second question");
    assert!(!asked.contains("Enter"), "{asked}");
    let_the_question_be_read(&mut setup);
    press(&mut setup, "ai-question-allow");
    assert_eq!(answered(&mut second), Some(true));
    assert_eq!(question(&mut setup), None);
}

#[gpui::test]
fn a_question_about_a_pane_that_is_isolated_or_gone_is_answered_with_no(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.cx.dispatch_action(ToggleIsolation);

    let mut isolated = ask_the_user(&mut setup, 1, Tool::SendEnter { pane: 2 });
    let mut missing = ask_the_user(&mut setup, 2, Tool::SendEnter { pane: 9 });

    // The user is not asked about a pane no client may reach.
    assert_eq!(answered(&mut isolated), Some(false));
    assert_eq!(answered(&mut missing), Some(false));
    assert_eq!(question(&mut setup), None);
}

#[gpui::test]
fn the_log_row_of_the_sidebar_shows_the_log_and_asks_for_it_to_be_read(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let events = told(&mut setup);
    assert!(!audit_shown(&mut setup));

    choose_in_sidebar(&mut setup, SidebarEvent::AuditRequested);

    assert!(audit_shown(&mut setup));
    assert!(setup.cx.debug_bounds("audit-page").is_some());
    // The log is on the disk and not the window's to read: its owner is
    // asked, every time the page is opened.
    assert_eq!(*events.borrow(), [WorkspaceEvent::AuditRequested]);
    // The panes are behind the page, and nothing was said to a program.
    let hidden = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.pane_bounds(PaneId(1)));
    assert_eq!(hidden, None);
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn the_log_page_shows_what_its_owner_read(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::AuditRequested);

    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_audit_state(one_entry(), 1_766_160_060_000, cx)
    });

    let shown = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .audit_page()
            .map(|page| page.read(cx).state().clone())
    });
    assert_eq!(shown, Some(one_entry()));
    assert!(setup.cx.debug_bounds("audit-row-0").is_some());
}

#[gpui::test]
fn the_page_about_ai_leads_to_the_log_the_way_the_key_for_the_log_does(cx: &mut TestAppContext) {
    use mimir_ui::sidebar::PageKind;
    let mut setup = open_two(cx);
    let open_page = |setup: &mut Setup| {
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            workspace.sidebar().read(cx).open_page()
        })
    };
    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    // The page is long; the window is made tall enough to show its end.
    setup.cx.simulate_resize(gpui::size(px(1200.), px(14000.)));
    setup.cx.run_until_parked();
    assert_eq!(open_page(&mut setup), Some(PageKind::Ai));
    setup.core.take();
    let events = told(&mut setup);
    let button = setup.cx.debug_bounds("ai-open-log").unwrap();
    assert!(
        button.bottom() < px(14000.),
        "the window is tall enough: {button:?}"
    );

    press(&mut setup, "ai-open-log");

    // The log stands where the page about AI stood, and the sidebar marks
    // it as the open page.
    assert!(audit_shown(&mut setup) && !ai_shown(&mut setup));
    assert!(setup.cx.debug_bounds("audit-page").is_some());
    assert!(setup.cx.debug_bounds("ai-page").is_none());
    assert_eq!(open_page(&mut setup), Some(PageKind::Audit));
    // Its owner is asked to read the log, as every time that page is
    // opened. Which page is shown the window decided itself: nobody is
    // told of that wish, and nothing of it is for a program.
    assert_eq!(*events.borrow(), [WorkspaceEvent::AuditRequested]);
    assert_eq!(setup.core.take(), []);

    // The key for the log does the same from the same place: afterwards
    // the two ways cannot be told apart.
    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    assert_eq!(open_page(&mut setup), Some(PageKind::Ai));
    events.borrow_mut().clear();
    setup.cx.simulate_keystrokes("ctrl-shift-l");
    setup.cx.run_until_parked();
    assert!(audit_shown(&mut setup) && !ai_shown(&mut setup));
    assert_eq!(open_page(&mut setup), Some(PageKind::Audit));
    assert_eq!(*events.borrow(), [WorkspaceEvent::AuditRequested]);

    // And the log is left for the panes as it is when its key opened it
    // from there.
    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();
    assert!(!audit_shown(&mut setup) && !ai_shown(&mut setup));
    assert_eq!(open_page(&mut setup), None);
    assert_eq!(setup.active(), Some(PaneId(2)));
}

#[gpui::test]
fn of_all_pages_one_stands_in_the_place_of_the_panes(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let shown = |setup: &mut Setup| {
        (
            settings_shown(setup),
            ai_shown(setup),
            ssh_shown(setup),
            audit_shown(setup),
        )
    };

    choose_in_sidebar(&mut setup, SidebarEvent::AuditRequested);
    assert_eq!(shown(&mut setup), (false, false, false, true));
    choose_in_sidebar(&mut setup, SidebarEvent::SshRequested);
    assert_eq!(shown(&mut setup), (false, false, true, false));
    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    assert_eq!(shown(&mut setup), (false, true, false, false));
    choose_in_sidebar(&mut setup, SidebarEvent::AuditRequested);
    assert_eq!(shown(&mut setup), (false, false, false, true));
    choose_in_sidebar(&mut setup, SidebarEvent::SettingsRequested);
    assert_eq!(shown(&mut setup), (true, false, false, false));
    choose_in_sidebar(&mut setup, SidebarEvent::AuditRequested);
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(1)));
    assert_eq!(shown(&mut setup), (false, false, false, false));
    assert_eq!(setup.active(), Some(PaneId(1)));
}

#[gpui::test]
fn the_sidebar_is_told_which_page_is_open_and_when_the_panes_are_back(cx: &mut TestAppContext) {
    use mimir_ui::sidebar::PageKind;
    let mut setup = open_two(cx);
    let open_page = |setup: &mut Setup| {
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            workspace.sidebar().read(cx).open_page()
        })
    };
    assert_eq!(open_page(&mut setup), None);

    // Each way to a page marks that page and no other.
    for (event, page) in [
        (SidebarEvent::OverviewRequested, PageKind::Overview),
        (SidebarEvent::SshRequested, PageKind::Ssh),
        (SidebarEvent::VaultRequested, PageKind::Vault),
        (SidebarEvent::AiRequested, PageKind::Ai),
        (SidebarEvent::HooksRequested, PageKind::Hooks),
        (SidebarEvent::AuditRequested, PageKind::Audit),
        (SidebarEvent::SettingsRequested, PageKind::Settings),
    ] {
        choose_in_sidebar(&mut setup, event);
        assert_eq!(open_page(&mut setup), Some(page), "{page:?}");
    }

    // Escape leaves the page: the panes are back, and nothing is marked.
    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();
    assert_eq!(open_page(&mut setup), None);

    // A pane that is chosen takes the place of a page as well.
    choose_in_sidebar(&mut setup, SidebarEvent::AuditRequested);
    assert_eq!(open_page(&mut setup), Some(PageKind::Audit));
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(1)));
    assert_eq!(open_page(&mut setup), None);
}

#[gpui::test]
fn the_agent_panel_is_put_away_until_its_key_brings_it_out_at_the_right_of_the_panes(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(100, "The fix is in."));

    // Put away, it is not there, and the core is asked nothing: Mimir does
    // not look at what agents say unless the user wants to see it.
    assert!(!panel_shown(&mut setup));
    assert_eq!(setup.cx.debug_bounds("agent-panel"), None);
    a_while(&mut setup);
    a_while(&mut setup);
    assert!(agent_questions(&setup.core.take()).is_empty());

    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    assert!(panel_shown(&mut setup));
    let window = setup.cx.update(|window, _| window.viewport_size());
    let panel = setup
        .cx
        .debug_bounds("agent-panel")
        .expect("the panel is shown");
    let pane = setup.pane_bounds(1);
    // At the right edge, as wide as a window of this width gives it, and
    // the pane ends where it begins.
    assert!(near(panel.right(), window.width), "{panel:?}");
    assert!(near(
        panel.size.width,
        px(workspace::agent_width(f32::from(window.width)))
    ));
    assert!(near(pane.right(), panel.left()), "{pane:?} {panel:?}");
    assert!(near(panel.size.height, pane.size.height), "{panel:?}");
    // The keyboard stays in the pane: the panel is read while one types.
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.cx.simulate_keystrokes("x");
    assert!(setup.core.take().contains(&input(1, b"x")));

    // The same key puts it away again.
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    assert!(!panel_shown(&mut setup));
    assert_eq!(setup.cx.debug_bounds("agent-panel"), None);
    assert!(near(setup.pane_bounds(1).right(), window.width));
}

#[gpui::test]
fn the_panel_shows_the_agent_of_the_active_pane_and_is_sent_only_what_is_new(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(100, "The fix is in."));
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();

    // Asked once, with nothing known.
    assert_eq!(agent_questions(&setup.core.take()), [(1, None)]);
    let content = panel_content(&mut setup).expect("the panel shows the agent");
    assert_eq!(content.agent, "Claude Code");
    assert_eq!(content.place, "/home/u/proj");
    assert_eq!(content.state, PanelState::Done);
    assert_eq!(content.skipped, 2);
    assert_eq!(content.turns.len(), 2);
    assert!(content.turns[0].from_user);
    assert_eq!(
        content.turns[0].parts,
        [PanelPart::Text("find the bug".to_owned())]
    );
    assert_eq!(
        content.turns[1].parts,
        [
            PanelPart::Tool {
                name: "Bash".to_owned(),
                on: "cargo test".to_owned()
            },
            PanelPart::Text("The fix is in.".to_owned()),
        ]
    );

    // The agent writes on: the core is asked again and again, each time
    // with what the panel shows already, and what is shown stays.
    a_while(&mut setup);
    assert_eq!(agent_questions(&setup.core.take()), [(1, Some(100))]);
    assert_eq!(panel_content(&mut setup), Some(content));

    // The session has grown: the panel shows the new answer.
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(200, "And the tests pass."));
    a_while(&mut setup);
    assert_eq!(agent_questions(&setup.core.take()), [(1, Some(100))]);
    let content = panel_content(&mut setup).expect("the panel shows the agent");
    assert_eq!(
        content.turns[1].parts[1],
        PanelPart::Text("And the tests pass.".to_owned())
    );
    a_while(&mut setup);
    assert_eq!(agent_questions(&setup.core.take()), [(1, Some(200))]);

    // The agent has ended: the panel says that there is none.
    setup.core.agents.borrow_mut().clear();
    a_while(&mut setup);
    assert_eq!(panel_content(&mut setup), None);
    assert!(setup.cx.debug_bounds("agent-panel-empty").is_some());
}

#[gpui::test]
fn putting_the_panel_away_ends_the_questions_and_gives_up_what_it_showed(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(100, "The fix is in."));
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    assert!(panel_content(&mut setup).is_some());
    setup.core.take();

    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    assert_eq!(panel_content(&mut setup), None);
    a_while(&mut setup);
    a_while(&mut setup);
    assert!(agent_questions(&setup.core.take()).is_empty());

    // Brought out again it starts with nothing known.
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    assert_eq!(agent_questions(&setup.core.take()), [(1, None)]);
    assert!(panel_content(&mut setup).is_some());

    // And it asks once in a round, not once for every time it was brought
    // out: what asked before it was put away is gone.
    a_while(&mut setup);
    assert_eq!(agent_questions(&setup.core.take()), [(1, Some(100))]);
}

#[gpui::test]
fn a_core_that_cannot_tell_what_runs_in_a_pane_leaves_the_panel_without_an_agent(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    setup.core.agents_unknown.set(true);
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    assert_eq!(panel_content(&mut setup), None);
    // It says that Mimir cannot tell, not that no agent runs there.
    assert!(setup.cx.debug_bounds("agent-panel-untold").is_some());
    assert!(setup.cx.debug_bounds("agent-panel-empty").is_none());
    // It is asked again all the same: the agent may start any moment.
    setup.core.take();
    a_while(&mut setup);
    assert_eq!(agent_questions(&setup.core.take()), [(1, None)]);

    // An agent that was shown does not stay shown once the core cannot
    // tell any more: what stands in the panel is what is true now.
    setup.core.agents_unknown.set(false);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(100, "The fix is in."));
    a_while(&mut setup);
    assert!(panel_content(&mut setup).is_some());
    setup.core.agents_unknown.set(true);
    a_while(&mut setup);
    assert_eq!(panel_content(&mut setup), None);
    assert!(setup.cx.debug_bounds("agent-panel-untold").is_some());
}

#[gpui::test]
fn a_page_takes_the_place_of_the_panel_too_and_gives_it_back(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    assert!(setup.cx.debug_bounds("agent-panel").is_some());

    setup.cx.dispatch_action(OpenSettings);
    setup.cx.run_until_parked();
    assert_eq!(setup.cx.debug_bounds("agent-panel"), None);

    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();
    assert!(setup.cx.debug_bounds("agent-panel").is_some());
    assert!(panel_shown(&mut setup));
}

#[gpui::test]
fn the_agent_panel_comes_back_shown_and_as_wide_as_the_user_left_it(cx: &mut TestAppContext) {
    let last_run = PanelPlace {
        shown: true,
        width: Some(600.),
    };
    let mut setup = open_with_panel(cx, core_with_agent(), last_run);

    // It is there from the start, without its key: at the right edge, as
    // wide as it was, and the pane ends where it begins.
    assert!(panel_shown(&mut setup));
    let window = window_width(&mut setup);
    let panel = panel_bounds(&mut setup);
    assert!(near(panel.right(), window), "{panel:?}");
    assert!(near(panel.size.width, px(600.)), "{panel:?}");
    assert!(near(setup.pane_bounds(1).right(), panel.left()));
    // And it is fed like a panel that was brought out: the core is asked
    // as soon as a pane has the keyboard, and again and again after that.
    assert_eq!(agent_questions(&setup.core.take()), [(1, None)]);
    assert!(panel_content(&mut setup).is_some());
    a_while(&mut setup);
    assert_eq!(agent_questions(&setup.core.take()), [(1, Some(100))]);
    // The keyboard is in the pane, as after the key.
    assert_eq!(setup.active(), Some(PaneId(1)));
    assert!(!panel_has_keyboard(&mut setup));
    setup.cx.simulate_keystrokes("x");
    assert!(setup.core.take().contains(&input(1, b"x")));
    // What the workspace says is to be kept is what it was given.
    assert_eq!(panel_place(&mut setup), last_run);

    // Its key puts it away as ever, and what is kept says so.
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    assert!(!panel_shown(&mut setup));
    assert_eq!(
        panel_place(&mut setup),
        PanelPlace {
            shown: false,
            width: Some(600.),
        }
    );
}

#[gpui::test]
fn an_agent_panel_that_was_left_put_away_stays_away_and_comes_out_as_wide_as_it_was(
    cx: &mut TestAppContext,
) {
    let last_run = PanelPlace {
        shown: false,
        width: Some(600.),
    };
    let mut setup = open_with_panel(cx, core_with_agent(), last_run);

    // Put away, and the core is asked nothing about what an agent said.
    assert!(!panel_shown(&mut setup));
    assert_eq!(setup.cx.debug_bounds("agent-panel"), None);
    a_while(&mut setup);
    a_while(&mut setup);
    assert!(agent_questions(&setup.core.take()).is_empty());
    assert_eq!(panel_place(&mut setup), last_run);

    bring_panel_out(&mut setup);
    assert!(near(panel_width(&mut setup), px(600.)));
}

#[gpui::test]
fn with_nothing_remembered_the_agent_panel_is_put_away_and_has_its_usual_width(
    cx: &mut TestAppContext,
) {
    // What a file without the panel is read as.
    let mut setup = open_with_panel(cx, core_with_agent(), PanelPlace::default());
    assert!(!panel_shown(&mut setup));
    // And what a workspace that was given nothing says is to be kept: no
    // width is the user's until they drag the edge.
    assert_eq!(panel_place(&mut setup), PanelPlace::default());

    bring_panel_out(&mut setup);
    let window = window_width(&mut setup);
    assert!(near(
        panel_width(&mut setup),
        px(workspace::agent_width(f32::from(window)))
    ));
    assert_eq!(
        panel_place(&mut setup),
        PanelPlace {
            shown: true,
            width: None,
        }
    );
}

#[gpui::test]
fn the_width_of_the_agent_panel_is_held_to_the_window_that_is_there_now(cx: &mut TestAppContext) {
    let last_run = PanelPlace {
        shown: true,
        width: Some(900.),
    };
    let mut setup = open_with_panel(cx, core_with_agent(), last_run);
    // The window of the test is wide enough for it.
    assert!(window_width(&mut setup) >= px(1800.));
    assert!(near(panel_width(&mut setup), px(900.)));

    // A smaller window: half of it, and the panes keep the other half
    // less the sidebar.
    setup.cx.simulate_resize(size(px(1000.), px(700.)));
    assert!(near(panel_width(&mut setup), px(500.)));
    assert!(near(setup.pane_bounds(1).right(), px(500.)));
    // Half of this one is less than the panel can be read at.
    setup.cx.simulate_resize(size(px(600.), px(700.)));
    assert!(near(panel_width(&mut setup), px(workspace::AGENT_LEAST)));

    // What is kept is still what the user chose: the window may grow
    // again, and then the panel is as wide as they left it.
    assert_eq!(panel_place(&mut setup), last_run);
    setup.cx.simulate_resize(size(px(1920.), px(1080.)));
    assert!(near(panel_width(&mut setup), px(900.)));
}

#[gpui::test]
fn the_edge_of_the_agent_panel_follows_the_pointer(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    bring_panel_out(&mut setup);
    let window = window_width(&mut setup);
    let start = panel_width(&mut setup);
    assert!(near(start, px(workspace::AGENT_WIDTH)));
    let edge = panel_edge(&mut setup);

    // To the left the panel grows, and the pane ends where it begins.
    setup.press(edge);
    setup.drag_to(point(edge.x - px(60.), edge.y));
    assert!(near(panel_width(&mut setup), start + px(60.)));
    let panel = panel_bounds(&mut setup);
    assert!(near(panel.right(), window), "{panel:?}");
    assert!(near(setup.pane_bounds(1).right(), panel.left()));

    let narrower = point(edge.x + px(40.), edge.y + px(90.));
    setup.drag_to(narrower);
    setup.release(narrower);
    assert!(near(panel_width(&mut setup), start - px(40.)));

    // Released, it stays where it is.
    setup.move_to(point(edge.x - px(200.), edge.y));
    assert!(near(panel_width(&mut setup), start - px(40.)));
    // The press on the edge was no click into the pane or into the panel:
    // the keyboard is where it was.
    assert!(!panel_has_keyboard(&mut setup));
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert!(setup.core.take().contains(&input(1, b"x")));
    // The width the edge was left at is the one to keep.
    let kept = panel_place(&mut setup);
    assert!(kept.shown);
    let width = kept.width.expect("a width the user chose");
    assert!(near(px(width), start - px(40.)), "{width}");
}

#[gpui::test]
fn the_agent_panel_keeps_a_least_width_and_takes_no_more_than_half_the_window(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    bring_panel_out(&mut setup);
    let window = window_width(&mut setup);
    let edge = panel_edge(&mut setup);

    setup.press(edge);
    setup.drag_to(point(window - px(3.), edge.y));
    assert!(near(panel_width(&mut setup), px(workspace::AGENT_LEAST)));

    // Far to the left, over the sidebar: the drag goes on there, and the
    // panes keep their half less the sidebar.
    setup.drag_to(point(px(5.), edge.y));
    assert!(near(panel_width(&mut setup), window / 2.));
    assert!(setup.pane_bounds(1).size.width > px(100.));
    setup.release(point(px(5.), edge.y));

    // What is kept is a width the panel had, not where the pointer went.
    let width = panel_place(&mut setup).width.expect("a width");
    assert!(near(px(width), window / 2.), "{width}");
}

#[gpui::test]
fn escape_puts_the_edge_of_the_agent_panel_back(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    bring_panel_out(&mut setup);
    let start = panel_width(&mut setup);
    let edge = panel_edge(&mut setup);
    setup.press(edge);
    setup.drag_to(point(edge.x - px(80.), edge.y));
    assert!(near(panel_width(&mut setup), start + px(80.)));
    setup.core.take();

    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();

    assert_eq!(panel_width(&mut setup), start);
    assert!(
        !typed_into_a_pane(&setup.core.take()),
        "the key was not input for the program"
    );
    // Only the drag is given up: the panel stays out, and nothing is kept
    // of a width the user did not leave it at.
    assert!(panel_shown(&mut setup));
    assert_eq!(panel_place(&mut setup).width, None);
    setup.drag_to(point(edge.x - px(120.), edge.y));
    assert_eq!(panel_width(&mut setup), start);
}

#[gpui::test]
fn a_drag_of_the_edge_of_the_agent_panel_ends_when_the_release_was_missed(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    bring_panel_out(&mut setup);
    let start = panel_width(&mut setup);
    let edge = panel_edge(&mut setup);
    setup.press(edge);
    setup.drag_to(point(edge.x - px(100.), edge.y));
    let dragged = panel_width(&mut setup);
    assert!(near(dragged, start + px(100.)));

    // A move without a button: it was released outside the window.
    setup.move_to(point(edge.x - px(150.), edge.y));
    setup.drag_to(point(edge.x - px(300.), edge.y));

    assert_eq!(
        panel_width(&mut setup),
        dragged,
        "the edge stays where it was"
    );
}

#[gpui::test]
fn the_edge_of_the_agent_panel_is_where_the_last_of_several_moves_before_a_frame_put_it(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    bring_panel_out(&mut setup);
    let window = window_width(&mut setup);
    let start = panel_width(&mut setup);
    let edge = panel_edge(&mut setup);
    let at = |left: f32| point(edge.x - px(left), edge.y);
    setup.press(edge);

    // Three moves before the window is drawn again. Each is worked out
    // from where the pointer is and from what was so when it took hold,
    // never from where the last frame had the edge: the edge does not run
    // ahead by the moves the frame has not shown yet.
    drag_through(&mut setup, &[at(30.), at(90.), at(150.)]);
    assert!(near(panel_width(&mut setup), start + px(150.)));
    assert!(near(
        setup.pane_bounds(1).right(),
        window - start - px(150.)
    ));

    // There and back within one frame.
    drag_through(&mut setup, &[at(-60.), at(20.), at(-40.)]);
    assert!(near(panel_width(&mut setup), start - px(40.)));

    // At the limits as well: to half the window and beyond it, and from
    // there to a place within the limits, all before one frame.
    let far_left = point(px(5.), edge.y);
    drag_through(&mut setup, &[at(200.), far_left]);
    assert!(near(panel_width(&mut setup), window / 2.));
    drag_through(&mut setup, &[far_left, at(300.), at(70.)]);
    assert!(near(panel_width(&mut setup), start + px(70.)));
    let far_right = point(window - px(2.), edge.y);
    drag_through(&mut setup, &[at(-20.), far_right, far_right]);
    assert!(near(panel_width(&mut setup), px(workspace::AGENT_LEAST)));
    drag_through(&mut setup, &[far_right, at(10.)]);
    assert!(near(panel_width(&mut setup), start + px(10.)));

    setup.release(at(10.));
    let width = panel_place(&mut setup).width.expect("a width");
    assert!(near(px(width), start + px(10.)), "{width}");
    // Released is released, however the moves come.
    drag_through(&mut setup, &[at(100.), at(200.)]);
    assert!(near(panel_width(&mut setup), start + px(10.)));
}

#[gpui::test]
fn an_agent_panel_that_is_put_away_has_no_edge_and_comes_back_as_wide_as_it_was(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    bring_panel_out(&mut setup);
    let window = window_width(&mut setup);
    let edge = panel_edge(&mut setup);
    let wider = point(edge.x - px(50.), edge.y);
    setup.press(edge);
    setup.drag_to(wider);
    setup.release(wider);
    let wide = panel_width(&mut setup);

    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    assert!(!panel_shown(&mut setup));
    assert!(near(setup.pane_bounds(1).right(), window));
    // Nothing to take hold of where the edge was.
    setup.press(wider);
    setup.drag_to(point(wider.x - px(100.), wider.y));
    setup.release(point(wider.x - px(100.), wider.y));
    assert!(!panel_shown(&mut setup));
    assert!(near(setup.pane_bounds(1).right(), window));

    bring_panel_out(&mut setup);
    assert_eq!(panel_width(&mut setup), wide);
}

#[gpui::test]
fn putting_the_agent_panel_away_gives_up_a_drag_of_its_edge(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    bring_panel_out(&mut setup);
    let start = panel_width(&mut setup);
    let edge = panel_edge(&mut setup);
    setup.press(edge);
    setup.drag_to(point(edge.x - px(80.), edge.y));

    // The key puts the panel away while the pointer still holds its edge.
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    assert!(!panel_shown(&mut setup));
    // The pointer holds nothing any more: a move does not bring the panel
    // back or change what is kept of it.
    setup.drag_to(point(edge.x - px(200.), edge.y));
    assert!(!panel_shown(&mut setup));
    assert_eq!(panel_place(&mut setup), PanelPlace::default());

    bring_panel_out(&mut setup);
    assert_eq!(panel_width(&mut setup), start);
}

#[gpui::test]
fn the_header_of_a_pane_has_the_action_for_the_agent_panel_left_of_its_buttons(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    with_agents(&mut setup, &[1]);
    let header = setup.header_bounds(1);
    let action =
        button(&mut setup, 1, HeaderButton::AgentPanel).expect("a wide header shows the action");
    let split = button(&mut setup, 1, HeaderButton::SplitRight).expect("and every button");

    // It stands where the buttons begin and is as high as the header.
    assert!(near(action.right(), split.left()), "{action:?} {split:?}");
    assert!(near(action.top(), header.top()) && near(action.bottom(), header.bottom()));
    // It says what it is in a word, in both languages, so it is wider
    // than a button that is a sign alone: a sign and the word have room.
    for locale in ["en", "de"] {
        let word = mimir_ui::text("pane.agent_panel", locale);
        assert_eq!(word, "Agent", "{locale}");
        let letters = word.chars().count() as f32;
        assert!(
            action.size.width >= split.size.width + px(letters * 8.43),
            "{locale}: {action:?}"
        );
    }
    // And it leaves the title its room.
    assert!(action.left() >= header.left() + px(60.), "{action:?}");
    // A pane that is not there has none.
    assert_eq!(button(&mut setup, 9, HeaderButton::AgentPanel), None);
}

#[gpui::test]
fn the_action_for_the_agent_panel_stands_only_where_an_agent_is(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let places = |setup: &mut Setup, pane: u64| {
        [
            HeaderButton::SplitRight,
            HeaderButton::SplitDown,
            HeaderButton::Zoom,
            HeaderButton::Minimize,
            HeaderButton::Close,
        ]
        .map(|which| button(setup, pane, which))
    };
    let before = places(&mut setup, 1);
    assert!(before.iter().all(Option::is_some));

    // A shell without an agent: no action.
    assert_eq!(button(&mut setup, 1, HeaderButton::AgentPanel), None);
    assert_eq!(button(&mut setup, 2, HeaderButton::AgentPanel), None);

    // An agent appears in pane 1: the action appears with the answer, at
    // pane 1 only, and the other buttons keep their places.
    with_agents(&mut setup, &[1]);
    let action = button(&mut setup, 1, HeaderButton::AgentPanel).expect("the action");
    let split = button(&mut setup, 1, HeaderButton::SplitRight).unwrap();
    assert!(near(action.right(), split.left()));
    assert_eq!(button(&mut setup, 2, HeaderButton::AgentPanel), None);
    assert_eq!(places(&mut setup, 1), before);

    // The agent goes: so does the action, with the next answer.
    with_agents(&mut setup, &[]);
    assert_eq!(button(&mut setup, 1, HeaderButton::AgentPanel), None);
    assert_eq!(places(&mut setup, 1), before);
}

#[gpui::test]
fn the_action_in_a_header_brings_the_agent_panel_out_for_its_pane_and_puts_it_away(
    cx: &mut TestAppContext,
) {
    // Panes 1 and 2; pane 2 has the keyboard and no agent, pane 1 has one.
    let mut setup = open_two(cx);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(100, "The fix is in."));
    // Both headers have the action: the core found an agent in each (that
    // of pane 2 has said nothing yet).
    with_agents(&mut setup, &[1, 2]);
    assert!(!shows_panel_out(&mut setup, 1));
    assert!(!shows_panel_out(&mut setup, 2));

    // Not the pane with the keyboard: the action is for its own pane. That
    // pane gets the keyboard, and the panel comes out with its agent.
    click_button(&mut setup, 1, HeaderButton::AgentPanel);
    setup.cx.run_until_parked();
    assert!(panel_shown(&mut setup));
    assert!(setup.cx.debug_bounds("agent-panel").is_some());
    assert_eq!(setup.active(), Some(PaneId(1)));
    assert_eq!(agent_questions(&setup.core.take()), [(1, None)]);
    assert!(panel_content(&mut setup).is_some());
    assert!(!panel_has_keyboard(&mut setup));
    setup.cx.simulate_keystrokes("x");
    assert!(setup.core.take().contains(&input(1, b"x")));
    // The action says that the panel is out, at the pane it is out for and
    // at no other.
    assert!(shows_panel_out(&mut setup, 1));
    assert!(!shows_panel_out(&mut setup, 2));

    // The action of the other pane brings the panel to that pane: it stays
    // out, and what pane 1 said is not left standing.
    click_button(&mut setup, 2, HeaderButton::AgentPanel);
    setup.cx.run_until_parked();
    assert!(panel_shown(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(2)));
    assert_eq!(agent_questions(&setup.core.take()), [(2, None)]);
    assert_eq!(panel_content(&mut setup), None);
    assert!(shows_panel_out(&mut setup, 2));
    assert!(!shows_panel_out(&mut setup, 1));

    // The action of the pane the panel is out for puts it away, and the
    // keyboard stays in that pane.
    click_button(&mut setup, 2, HeaderButton::AgentPanel);
    setup.cx.run_until_parked();
    assert!(!panel_shown(&mut setup));
    assert_eq!(setup.cx.debug_bounds("agent-panel"), None);
    assert!(!shows_panel_out(&mut setup, 1));
    assert!(!shows_panel_out(&mut setup, 2));
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.core.take();
    setup.cx.simulate_keystrokes("y");
    assert!(setup.core.take().contains(&input(2, b"y")));

    // The key and the action do the same to the same panel.
    bring_panel_out(&mut setup);
    assert!(shows_panel_out(&mut setup, 2));
    click_button(&mut setup, 2, HeaderButton::AgentPanel);
    setup.cx.run_until_parked();
    assert!(!panel_shown(&mut setup));
}

#[gpui::test]
fn the_focus_keys_lead_into_the_agent_panel_and_back_to_the_pane_they_came_from(
    cx: &mut TestAppContext,
) {
    // Pane 1 on the left, panes 2 and 3 above each other on the right;
    // pane 3 has the keyboard.
    let mut setup = open_one_beside_two(cx);
    bring_panel_out(&mut setup);
    assert!(!panel_has_keyboard(&mut setup));

    // No pane is further right than pane 3: the panel is what stands
    // there. The pane stays the one the panel is for.
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    assert!(panel_has_keyboard(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(3)));
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert!(
        !typed_into_a_pane(&setup.core.take()),
        "what is typed in the panel is no input for a program"
    );

    // Right of the panel, above it and below it there is nothing.
    for key in ["ctrl-shift-right", "ctrl-shift-up", "ctrl-shift-down"] {
        setup.cx.simulate_keystrokes(key);
        assert!(panel_has_keyboard(&mut setup), "{key}");
        assert_eq!(setup.active(), Some(PaneId(3)), "{key}");
    }

    // The key for the left leads back to the pane the keyboard came from.
    setup.cx.simulate_keystrokes("ctrl-shift-left");
    assert!(!panel_has_keyboard(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(3)));
    setup.core.take();
    setup.cx.simulate_keystrokes("y");
    assert!(setup.core.take().contains(&input(3, b"y")));
    assert!(panel_shown(&mut setup), "the panel stays out");

    // From there the keys move between the panes as ever: a pane on the
    // right comes before the panel.
    setup.cx.simulate_keystrokes("ctrl-shift-left");
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    assert_eq!(setup.active(), Some(PaneId(2)), "the upper of the two");
    assert!(!panel_has_keyboard(&mut setup));
    // And from pane 2 the way leads into the panel and back to pane 2,
    // not to the pane it led back to before.
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    assert!(panel_has_keyboard(&mut setup));
    setup.cx.simulate_keystrokes("ctrl-shift-left");
    assert!(!panel_has_keyboard(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.core.take();
    setup.cx.simulate_keystrokes("z");
    assert!(setup.core.take().contains(&input(2, b"z")));
}

#[gpui::test]
fn escape_in_the_agent_panel_puts_it_away_after_the_focus_key_led_there(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    bring_panel_out(&mut setup);
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    assert!(panel_has_keyboard(&mut setup));

    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();

    assert!(!panel_shown(&mut setup));
    setup.core.take();
    setup.cx.simulate_keystrokes("y");
    assert!(setup.core.take().contains(&input(1, b"y")));
}

#[gpui::test]
fn the_focus_key_leads_into_no_panel_that_is_put_away_or_behind_a_page(cx: &mut TestAppContext) {
    let mut setup = open(cx);

    // Put away: the key does nothing, as it did before there was a panel.
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    assert!(!panel_has_keyboard(&mut setup));
    assert_eq!(setup.core.take(), [], "nor is the key typed");

    // Out, and a page in the place of the panes and of the panel: nobody
    // could see where the keyboard went.
    bring_panel_out(&mut setup);
    setup.cx.dispatch_action(OpenSettings);
    setup.cx.run_until_parked();
    assert_eq!(setup.cx.debug_bounds("agent-panel"), None);
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    assert!(!panel_has_keyboard(&mut setup));
    assert!(settings_shown(&mut setup), "the page stays");

    // Back at the panes the key leads into the panel again.
    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();
    assert!(!settings_shown(&mut setup));
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    assert!(panel_has_keyboard(&mut setup));
}

#[gpui::test]
fn a_click_into_another_pane_asks_for_its_agent_at_once_and_a_late_answer_is_not_shown(
    cx: &mut TestAppContext,
) {
    // Panes 1 and 2; pane 2 has the keyboard and no agent, pane 1 has one.
    let mut setup = open_two(cx);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(100, "The fix is in."));
    bring_panel_out(&mut setup);
    assert_eq!(agent_questions(&setup.core.take()), [(2, None)]);
    assert_eq!(panel_content(&mut setup), None);

    // A click into pane 1 gives it the keyboard: its agent is asked for
    // at once, before the next round, and shown.
    click_into_grid(&mut setup, 1);
    assert_eq!(setup.active(), Some(PaneId(1)));
    assert_eq!(agent_questions(&setup.core.take()), [(1, None)]);
    assert_eq!(
        panel_answer(&mut setup),
        Some(PanelPart::Text("The fix is in.".to_owned()))
    );

    // The core is slow to tell what runs in pane 2. The keyboard goes
    // there and, before the answer is in, back to pane 1 with a click.
    setup.core.agent_hangs_for.set(Some(2));
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    setup.cx.run_until_parked();
    assert_eq!(setup.active(), Some(PaneId(2)));
    assert_eq!(agent_questions(&setup.core.take()), [(2, None)]);
    click_into_grid(&mut setup, 1);
    assert_eq!(setup.active(), Some(PaneId(1)));
    // The open question about pane 2 does not hold back the one about
    // pane 1.
    assert_eq!(agent_questions(&setup.core.take()), [(1, Some(100))]);

    // The answer about pane 2 comes late: the panel is for pane 1, and
    // what pane 2's agent said is not shown beside it.
    let held = setup
        .core
        .held_agent
        .borrow_mut()
        .take()
        .expect("the question about pane 2 is held");
    let _ = held.send(Response::Agent {
        agent: Some(agent_report(300, "Pane two speaks.")),
    });
    setup.cx.run_until_parked();
    assert_eq!(setup.active(), Some(PaneId(1)));
    assert_eq!(
        panel_answer(&mut setup),
        Some(PanelPart::Text("The fix is in.".to_owned()))
    );
}

#[gpui::test]
fn closing_a_pane_leaves_the_keyboard_in_the_agent_panel(cx: &mut TestAppContext) {
    // Panes 1, 2 and 3 side by side; pane 3 has the keyboard.
    let mut setup = open_three(cx);
    bring_panel_out(&mut setup);
    setup.cx.simulate_keystrokes("ctrl-shift-right");
    assert!(panel_has_keyboard(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(3)));

    // Another pane goes: nothing changes for the panel.
    setup.event(Event::PaneClosed { pane: PaneId(1) });
    assert!(panel_has_keyboard(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(3)));

    // The pane the panel is for goes: the panel keeps the keyboard and is
    // for the pane that takes its place, which is asked about at once.
    setup.core.take();
    setup.event(Event::PaneClosed { pane: PaneId(3) });
    assert!(panel_has_keyboard(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(2)));
    assert_eq!(agent_questions(&setup.core.take()), [(2, None)]);
    setup.cx.simulate_keystrokes("x");
    assert!(
        !typed_into_a_pane(&setup.core.take()),
        "what is typed in the panel is no input for a program"
    );

    // The key for the left leads to the pane the panel is for now.
    setup.cx.simulate_keystrokes("ctrl-shift-left");
    assert!(!panel_has_keyboard(&mut setup));
    setup.core.take();
    setup.cx.simulate_keystrokes("y");
    assert!(setup.core.take().contains(&input(2, b"y")));
}

#[gpui::test]
fn closing_a_pane_leaves_the_keyboard_in_the_sidebar(cx: &mut TestAppContext) {
    // Panes 1, 2 and 3 side by side; the keyboard goes into the sidebar.
    let mut setup = open_three(cx);
    let sidebar = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.sidebar().clone());
    setup
        .cx
        .update(|window, cx| gpui::Focusable::focus_handle(&sidebar, cx).focus(window, cx));
    setup.cx.run_until_parked();
    assert!(sidebar_has_keyboard(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(3)));

    // Another pane goes, then the active one: the sidebar keeps the
    // keyboard, and a neighbour is the active pane.
    setup.event(Event::PaneClosed { pane: PaneId(1) });
    assert!(sidebar_has_keyboard(&mut setup));
    setup.event(Event::PaneClosed { pane: PaneId(3) });
    let f = setup.cx.update(|window, cx| {
        let p = setup
            .workspace
            .read(cx)
            .pane_view(PaneId(2))
            .unwrap()
            .clone();
        (
            gpui::Focusable::focus_handle(p.read(cx), cx).is_focused(window),
            window.focused(cx).is_some(),
        )
    });
    eprintln!("DEBUG pane2 focused, any focused = {f:?}");
    assert!(sidebar_has_keyboard(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(2)));

    // A pane that has the keyboard and that the user closes still hands
    // it to a pane (one that ends by itself hands it to nobody, finding
    // GF-H1: `workspace_users_place.rs`). Its shell waits: the key closes.
    setup.split_right(4);
    assert_eq!(setup.active(), Some(PaneId(4)));
    assert!(!sidebar_has_keyboard(&mut setup));
    setup.core.shell_waits.set(Some(Some(true)));
    close_key(&mut setup);
    setup.event(Event::PaneClosed { pane: PaneId(4) });
    assert!(!sidebar_has_keyboard(&mut setup));
    assert_eq!(setup.active(), Some(PaneId(2)));
    setup.core.take();
    setup.cx.simulate_keystrokes("z");
    assert!(setup.core.take().contains(&input(2, b"z")));
}

#[gpui::test]
fn the_sidebar_says_which_agent_runs_in_a_pane_and_what_it_does_and_its_lamp_counts_who_waits(
    cx: &mut TestAppContext,
) {
    use mimir_ui::theme::{AgentKind as Kind, AgentState as State};
    let mut setup = open_three(cx);
    // No agent anywhere: the rows are bare and nobody waits.
    assert_eq!(
        rows_with_agents(&mut setup),
        [(1, None, None), (2, None, None), (3, None, None)]
    );
    assert_eq!(waiting_in_sidebar(&mut setup), 0);

    *setup.core.states.borrow_mut() = vec![
        pane_agent(1, AgentKind::ClaudeCode, AgentState::Waiting),
        pane_agent(3, AgentKind::OpenCode, AgentState::Working),
    ];
    a_round(&mut setup);
    assert_eq!(
        rows_with_agents(&mut setup),
        [
            (1, Some(Kind::ClaudeCode), Some(State::Waiting)),
            (2, None, None),
            (3, Some(Kind::OpenCode), Some(State::Working)),
        ]
    );
    assert_eq!(waiting_in_sidebar(&mut setup), 1);

    // What the agents do changes: the rows follow at the next round.
    *setup.core.states.borrow_mut() = vec![
        pane_agent(1, AgentKind::ClaudeCode, AgentState::Done),
        pane_agent(2, AgentKind::ClaudeCode, AgentState::Waiting),
        pane_agent(3, AgentKind::OpenCode, AgentState::Waiting),
    ];
    a_round(&mut setup);
    assert_eq!(
        rows_with_agents(&mut setup),
        [
            (1, Some(Kind::ClaudeCode), Some(State::Done)),
            (2, Some(Kind::ClaudeCode), Some(State::Waiting)),
            (3, Some(Kind::OpenCode), Some(State::Waiting)),
        ]
    );
    assert_eq!(waiting_in_sidebar(&mut setup), 2);

    // An agent whose state is not known is named without a state: no mark
    // says more than Mimir knows.
    *setup.core.states.borrow_mut() =
        vec![pane_agent(2, AgentKind::ClaudeCode, AgentState::Unknown)];
    a_round(&mut setup);
    assert_eq!(
        rows_with_agents(&mut setup),
        [
            (1, None, None),
            (2, Some(Kind::ClaudeCode), None),
            (3, None, None)
        ]
    );
    assert_eq!(waiting_in_sidebar(&mut setup), 0);
}

#[gpui::test]
fn a_core_that_cannot_say_what_the_agents_do_leaves_no_state_standing(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.states.borrow_mut() =
        vec![pane_agent(1, AgentKind::ClaudeCode, AgentState::Waiting)];
    a_round(&mut setup);
    assert_eq!(waiting_in_sidebar(&mut setup), 1);

    // The lamp says who waits now. An answer that is none says nothing
    // about any pane, and what stood there is not left standing as if it
    // were still true.
    setup.core.agents_unknown.set(true);
    a_round(&mut setup);
    assert_eq!(
        rows_with_agents(&mut setup),
        [(1, None, None), (2, None, None)]
    );
    assert_eq!(waiting_in_sidebar(&mut setup), 0);

    // And once the core can say again, the rows are back.
    setup.core.agents_unknown.set(false);
    a_round(&mut setup);
    assert_eq!(waiting_in_sidebar(&mut setup), 1);
}

#[gpui::test]
fn the_core_is_asked_what_the_agents_do_all_the_time_and_once_in_a_round(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    // From the start, without the agent panel and without anything the
    // user does: who waits is what Mimir is there to say.
    assert!(!panel_shown(&mut setup));
    let asked = setup.core.states_asked.get();
    assert!(asked >= 1);
    a_round(&mut setup);
    assert_eq!(setup.core.states_asked.get(), asked + 1);
    a_round(&mut setup);
    a_round(&mut setup);
    assert_eq!(setup.core.states_asked.get(), asked + 3);

    // The agent panel asks its own question beside it and changes nothing
    // about this one.
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    a_round(&mut setup);
    assert_eq!(setup.core.states_asked.get(), asked + 4);
}

#[gpui::test]
fn a_pane_without_an_agent_is_said_to_have_none_and_nothing_else(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(100, "The fix is in."));

    // The agent runs in pane 1. Pane 2 has none.
    let carried = carry(&mut setup, Tool::ReadAgent { pane: 2 });

    assert_eq!(
        carried,
        Ok(Carried::Agent {
            pane: 2,
            known: true,
            agent: None,
        })
    );
}

#[gpui::test]
fn the_directory_of_an_agent_is_cleaned_before_it_leaves_the_window(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    // A directory may hold characters that are no control characters and
    // still hide or turn the writing around; the core lets those through.
    let directory = "/home/u/\u{202e}desrever\u{200b}/proj";
    setup.core.agents.borrow_mut().insert(
        1,
        AgentReport {
            directory: Some(directory.to_owned()),
            ..agent_report(100, "The fix is in.")
        },
    );

    let agent = told_agent(&mut setup, 1);

    // As the agent panel cleans what it shows: each such character is
    // replaced by the sign for it.
    assert_eq!(agent.directory, Some(cleaned(directory)));
    assert_eq!(
        agent.directory.as_deref(),
        Some("/home/u/\u{fffd}desrever\u{fffd}/proj")
    );
}

#[gpui::test]
fn which_agent_runs_in_a_pane_stays_in_the_window_if_the_pane_is_isolated_before_the_core_answers(
    cx: &mut TestAppContext,
) {
    // Pane 2 has the keyboard, and an agent runs in it.
    let mut setup = open_two(cx);
    setup
        .core
        .agents
        .borrow_mut()
        .insert(2, agent_report(100, "The fix is in."));
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    let tool = Tool::ReadAgent { pane: 2 };

    // The window asks the core, and the user isolates the pane before the
    // window has taken up what the core answered.
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(Ask::CarryOut(tool, reply), window, cx)
        });
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    assert_eq!(isolated(&mut setup), [2]);

    // Refused as a pane that is not there, with nothing of the agent.
    let carried = answer.try_recv().expect("the window answered");
    assert!(refused_as_unknown(&carried), "{carried:?}");
    assert_eq!(carried, carry(&mut setup, Tool::ReadAgent { pane: 9 }));
    // Asked again, the core does not even hear of it.
    setup.core.take();
    assert_eq!(carried, carry(&mut setup, Tool::ReadAgent { pane: 2 }));
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn the_question_before_enter_shows_the_line_as_shown_with_keys_named(cx: &mut TestAppContext) {
    use mimir_core::access::{Check, Offer};
    let mut setup = open_two(cx);
    let check = Check {
        shown: Some("user@host:~$ make\u{1b}[2J".into()),
        ..Check::default()
    };
    let verdict = ask_with_check(
        &mut setup,
        1,
        Tool::SendEnter { pane: 1 },
        check,
        Offer::Once,
    );
    let asked = question(&mut setup).expect("the window asks");
    assert!(asked.contains("user@host:~$ make"), "{asked}");
    assert!(!asked.contains('\u{1b}'), "{asked}");
    drop(verdict);
}

#[gpui::test]
fn the_window_asks_the_core_whether_the_shell_waits_and_reads_the_cursor_line(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.core.take();
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(
                Ask::ShellWaits {
                    pane: 1,
                    answer: reply,
                },
                window,
                cx,
            )
        });
    setup.cx.run_until_parked();
    // The fake core says nothing that is an answer: nobody can tell.
    assert_eq!(answer.try_recv().ok(), Some(None));
    assert_eq!(setup.core.take(), [Request::ShellWaits { pane: PaneId(1) }]);

    // An isolated pane: not asked, and no line.
    setup.cx.dispatch_action(ToggleIsolation);
    let active = setup.active().unwrap().0;
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(
                Ask::ShellWaits {
                    pane: active,
                    answer: reply,
                },
                window,
                cx,
            )
        });
    setup.cx.run_until_parked();
    assert_eq!(answer.try_recv().ok(), Some(None));
    assert_eq!(setup.core.take(), []);
    let (reply, mut line) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(
                Ask::CursorLine {
                    pane: active,
                    answer: reply,
                },
                window,
                cx,
            )
        });
    setup.cx.run_until_parked();
    assert_eq!(line.try_recv().ok(), Some(None));
}

/// What the gate asks the window for text of level 3 (owner's decision
/// D5): whether the program of a pane took the paste marks, as the
/// terminal of the pane saw it, and the text as pasted text alone. An
/// isolated pane is told nothing and gets nothing.
#[gpui::test]
fn the_window_says_whether_a_program_takes_pasted_text_and_writes_text_only_as_a_paste(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    setup.event(Event::Output {
        pane: PaneId(1),
        bytes: b"\x1b[?2004h".to_vec(),
    });
    assert_eq!(bracketed(&mut setup, 1), Some(true));
    assert_eq!(bracketed(&mut setup, 2), Some(false));
    assert_eq!(bracketed(&mut setup, 9), None);

    // Finding Q4 of the sixth review: a shell with the keys of vi has the
    // marks on and takes pasted text as commands once Escape was typed.
    // Until the line ends the window does not vouch for it, and a command
    // is not written into it either. An arrow is no Escape.
    let pane = setup.active().unwrap().0;
    setup.event(Event::Output {
        pane: PaneId(pane),
        bytes: b"\x1b[?2004h".to_vec(),
    });
    for (keys, takes) in [
        ("l up", Some(true)),
        ("escape", Some(false)),
        ("k", Some(false)),
        ("enter", Some(true)),
        ("alt-b", Some(false)),
        ("ctrl-c", Some(true)),
    ] {
        setup.cx.simulate_keystrokes(keys);
        setup.cx.run_until_parked();
        assert_eq!(bracketed(&mut setup, pane), takes, "{keys}");
    }
    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();
    setup.core.take();
    let run = |setup: &mut Setup| {
        let tool = Tool::RunCommand {
            pane,
            command: "ls".to_owned(),
        };
        carry(setup, tool)
    };
    assert!(run(&mut setup).is_err());
    assert!(setup.core.take().is_empty(), "nothing was written");
    setup.cx.simulate_keystrokes("enter");
    setup.cx.run_until_parked();

    setup.core.take();
    let (reply, _answer) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(
                Ask::WriteAsPaste {
                    pane: 1,
                    text: "yes".to_owned(),
                    reply,
                },
                window,
                cx,
            )
        });
    setup.cx.run_until_parked();
    assert_eq!(
        setup.core.take(),
        [Request::PasteAsText {
            pane: PaneId(1),
            text: "yes".to_owned(),
        }]
    );

    // Pane 2 has the keyboard; the user isolates it.
    setup.cx.dispatch_action(ToggleIsolation);
    let active = setup.active().unwrap().0;
    setup.event(Event::Output {
        pane: PaneId(active),
        bytes: b"\x1b[?2004h".to_vec(),
    });
    assert_eq!(bracketed(&mut setup, active), None);
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    setup
        .workspace
        .update_in(setup.cx, |workspace, window, cx| {
            workspace.handle_ask(
                Ask::WriteAsPaste {
                    pane: active,
                    text: "yes".to_owned(),
                    reply,
                },
                window,
                cx,
            )
        });
    setup.cx.run_until_parked();
    assert!(
        matches!(answer.try_recv(), Ok(Err(refusal)) if refusal.code == RefusalCode::UnknownPane)
    );
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn the_lamp_brings_out_the_inbox_in_the_place_of_the_agent_panel(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    *setup.core.states.borrow_mut() =
        vec![pane_agent(1, AgentKind::ClaudeCode, AgentState::Waiting)];
    a_round(&mut setup);

    choose_in_sidebar(&mut setup, SidebarEvent::InboxRequested);

    let (inbox_shown, panel_out_for_2, listed) =
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            (
                workspace.inbox_shown(),
                workspace.agent_panel_out_for(PaneId(2)),
                workspace
                    .inbox()
                    .read(cx)
                    .entries()
                    .iter()
                    .map(|entry| entry.pane)
                    .collect::<Vec<_>>(),
            )
        });
    assert!(inbox_shown);
    // The side shows the inbox and no agent of a pane.
    assert!(!panel_out_for_2);
    assert_eq!(listed, [PaneId(1)]);
    assert!(setup.cx.debug_bounds("inbox").is_some());
    assert!(setup.cx.debug_bounds("agent-panel").is_none());
}

#[gpui::test]
fn the_rename_key_opens_a_field_in_the_header_and_enter_keeps_the_name(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    setup.event(Event::Title {
        pane: PaneId(1),
        title: Some("vim notes.txt".into()),
    });
    setup.core.take();

    setup.cx.simulate_keystrokes("ctrl-shift-r");

    // The field stands in the header, where the title stood, and is empty:
    // the pane has no name yet.
    assert_eq!(naming_of(&mut setup), Some((PaneId(1), String::new())));
    let field = setup
        .cx
        .debug_bounds("pane-name-field")
        .expect("the field is shown");
    let header = setup.header_bounds(1);
    assert!(header.contains(&field.center()), "{field:?} in {header:?}");

    setup.cx.simulate_input("build");
    setup.cx.simulate_keystrokes("enter");

    assert_eq!(naming_of(&mut setup), None, "Enter closes the field");
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("build"));
    assert_eq!(sidebar_of(&mut setup).0, [(1, "build".to_owned())]);
    // The title of the program follows the name, quieter.
    assert!(setup.cx.debug_bounds("pane-title-behind-name").is_some());
    // What is said to AI clients is still the title: the name is the
    // user's.
    let label = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.pane_label(PaneId(1)));
    assert_eq!(label.as_deref(), Some("vim notes.txt"));
    // Nothing typed into the field reached the program.
    assert!(
        !setup
            .core
            .take()
            .iter()
            .any(|request| matches!(request, Request::Input { .. })),
        "the name is no input"
    );
    // The pane has the keyboard again.
    setup.cx.simulate_keystrokes("x");
    assert!(setup.core.take().contains(&input(1, b"x")));
    // The name is kept with the session.
    assert_eq!(
        kept_name(directory.path(), &local("pane-1")).as_deref(),
        Some("build")
    );

    // The field opens again with the name the pane has.
    setup.cx.simulate_keystrokes("ctrl-shift-r");
    assert_eq!(naming_of(&mut setup), Some((PaneId(1), "build".to_owned())));
}

#[gpui::test]
fn escape_in_the_field_keeps_the_old_name(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    name_active_pane(&mut setup, "build");

    setup.cx.simulate_keystrokes("ctrl-shift-r");
    setup.cx.simulate_input("other");
    setup.cx.simulate_keystrokes("escape");

    assert_eq!(naming_of(&mut setup), None);
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("build"));
    assert_eq!(
        kept_name(directory.path(), &local("pane-1")).as_deref(),
        Some("build")
    );
}

#[gpui::test]
fn an_empty_name_removes_the_name(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    name_active_pane(&mut setup, "build");

    // The old name is selected: one key takes it away.
    setup.cx.simulate_keystrokes("ctrl-shift-r");
    setup.cx.simulate_keystrokes("backspace");
    setup.cx.simulate_keystrokes("enter");

    let name = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.pane_name(PaneId(1)).map(str::to_owned)
    });
    assert_eq!(name, None);
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("Shell"));
    assert_eq!(sidebar_of(&mut setup).0, [(1, "Shell".to_owned())]);
    assert_eq!(kept_name(directory.path(), &local("pane-1")), None);
    // Removed with a mark, not without a trace.
    let entries = name_entries(directory.path());
    assert_eq!(entries.len(), 1);
    assert!(entries[0].deleted.is_some());
}

#[gpui::test]
fn the_field_takes_no_character_a_name_may_not_have(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    setup.cx.write_to_clipboard(ClipboardItem::new_string(
        "  db\u{202e}-prod\u{200b}  ".into(),
    ));

    setup.cx.simulate_keystrokes("ctrl-shift-r");
    setup.cx.simulate_keystrokes("ctrl-v");
    assert_eq!(
        naming_of(&mut setup),
        Some((PaneId(1), "  db-prod  ".to_owned()))
    );
    setup.cx.simulate_keystrokes("enter");

    // Space at the edges falls away.
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("db-prod"));
}

#[gpui::test]
fn closing_a_pane_removes_its_name_from_the_disk(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    name_active_pane(&mut setup, "build");
    setup.split_right(2);
    name_active_pane(&mut setup, "logs");

    setup.event(Event::PaneClosed { pane: PaneId(1) });

    assert_eq!(kept_name(directory.path(), &local("pane-1")), None);
    assert_eq!(
        kept_name(directory.path(), &local("pane-2")).as_deref(),
        Some("logs")
    );
    let marks = name_entries(directory.path())
        .iter()
        .filter(|entry| entry.deleted.is_some())
        .count();
    assert_eq!(marks, 1, "the name of the closed pane leaves a mark");
    assert_eq!(sidebar_of(&mut setup).0, [(2, "logs".to_owned())]);
}

#[gpui::test]
fn the_context_menu_of_a_pane_opens_the_field_too(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    setup.split_right(2);
    let pane = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace
            .pane_view(PaneId(1))
            .expect("the pane exists")
            .clone()
    });

    pane.update(setup.cx, |_, cx| {
        cx.emit(mimir_ui::terminal::TerminalViewEvent::RenameRequested)
    });
    setup.cx.run_until_parked();

    // The field opens in the header of the pane whose menu it was, and
    // that pane is the active one.
    assert_eq!(naming_of(&mut setup), Some((PaneId(1), String::new())));
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.cx.simulate_input("left");
    setup.cx.simulate_keystrokes("enter");
    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("left"));
    assert_eq!(heading_of(&mut setup, 2).as_deref(), Some("Shell"));
}

#[gpui::test]
fn the_gate_is_told_the_name_the_user_gave_a_pane_beside_its_title(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.event(Event::Title {
        pane: PaneId(2),
        title: Some("vim notes.txt".into()),
    });

    name_active_pane(&mut setup, "build");
    let panes = panes_for_the_gate(&mut setup);

    assert_eq!(panes.len(), 2);
    assert_eq!(panes[0].pane, 1);
    // A pane without a name has none.
    assert_eq!(panes[0].name, None);
    assert_eq!(panes[1].pane, 2);
    assert_eq!(panes[1].name.as_deref(), Some("build"));
    // The title stays what the program set.
    assert_eq!(panes[1].title, "vim notes.txt");
    // Telling the gate is nothing for a program.
    setup.core.take();
    panes_for_the_gate(&mut setup);
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn list_panes_names_the_folder_of_a_pane_by_its_id(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let folder = setup
        .workspace
        .update(setup.cx, |workspace, cx| {
            workspace.create_folder("mimir", Some(PaneId(1)), cx)
        })
        .expect("a folder");

    let panes = panes_for_the_gate(&mut setup);

    assert_eq!(panes[0].pane, 1);
    assert_eq!(panes[0].folder.as_deref(), Some(folder.as_str()));
    assert_eq!(panes[1].folder, None);
    // The id is the one list_folders gives.
    match carry(&mut setup, Tool::ListFolders {}) {
        Ok(Carried::Folders(folders)) => assert_eq!(folders[0].folder, folder),
        other => panic!("not the folders: {other:?}"),
    }
}

#[gpui::test]
fn the_agent_panel_is_shown_for_a_pane_as_focus_pane_would_and_is_no_toggle(
    cx: &mut TestAppContext,
) {
    let mut setup = open_three(cx);
    assert_eq!(
        carry(&mut setup, Tool::MinimizePane { pane: 1 }),
        Ok(Carried::Changed(Change::Minimized { pane: 1 }))
    );
    assert_eq!(
        carry(&mut setup, Tool::ShowInbox {}),
        Ok(Carried::Changed(Change::InboxShown {}))
    );

    // Pane 1 is not the user's pane (pane 3 is): it comes back and is
    // pointed at, as with focus_pane; the panel and the keyboard stay as
    // the user has them, and the answer says that nothing was shown.
    assert_eq!(
        carry(&mut setup, Tool::ShowAgentPanel { pane: 1 }),
        Ok(Carried::Changed(Change::Nothing {}))
    );
    assert_eq!(minimised(&mut setup), Vec::<u64>::new());
    assert_eq!(setup.active(), Some(PaneId(3)));
    assert!(inbox_shown(&mut setup));
    let pointed = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.pointed_pane());
    assert_eq!(pointed, Some(PaneId(1)));
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert!(setup.core.take().contains(&input(3, b"x")));

    // For the user's own pane the panel shows its agent in the place of
    // the inbox.
    assert_eq!(
        carry(&mut setup, Tool::ShowAgentPanel { pane: 3 }),
        Ok(Carried::Changed(Change::AgentPanelShown { pane: 3 }))
    );
    assert!(panel_out_for(&mut setup, 3));
    assert!(!inbox_shown(&mut setup));
    // A second call leaves the panel out.
    assert_eq!(
        carry(&mut setup, Tool::ShowAgentPanel { pane: 3 }),
        Ok(Carried::Changed(Change::AgentPanelShown { pane: 3 }))
    );
    assert!(panel_out_for(&mut setup, 3));
    assert!(panel_shown(&mut setup));
    // The keyboard is where it was.
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert!(setup.core.take().contains(&input(3, b"x")));
}

#[gpui::test]
fn the_agent_panel_of_an_isolated_pane_is_refused_like_that_of_a_missing_one(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    // Pane 2 has the keyboard; the user isolates it.
    setup.cx.dispatch_action(ToggleIsolation);

    let isolated = carry(&mut setup, Tool::ShowAgentPanel { pane: 2 });
    let missing = carry(&mut setup, Tool::ShowAgentPanel { pane: 9 });

    assert!(refused_as_unknown(&isolated), "{isolated:?}");
    assert_eq!(isolated, missing);
    assert!(!panel_shown(&mut setup));
}

#[gpui::test]
fn a_pane_whose_shell_waits_closes_without_a_question(cx: &mut TestAppContext) {
    let mut setup = open_in_session(cx);
    setup.core.shell_waits.set(Some(Some(true)));

    close_key(&mut setup);

    assert_eq!(
        setup.core.take(),
        [
            Request::ShellWaits { pane: PaneId(1) },
            Request::ClosePane { pane: PaneId(1) }
        ]
    );
    assert_eq!(close_choice_of(&mut setup, 1), None);
    assert!(setup.cx.debug_bounds("close-question").is_none());
}

#[gpui::test]
fn a_pane_with_a_program_asks_and_closes_only_after_close(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.core.shell_waits.set(Some(Some(false)));

    close_key(&mut setup);

    // Nothing is closed while the question stands in the pane.
    assert_eq!(setup.core.take(), [Request::ShellWaits { pane: PaneId(1) }]);
    assert!(setup.cx.debug_bounds("close-question").is_some());
    assert_eq!(close_choice_of(&mut setup, 1), Some(CloseChoice::Cancel));
    // The key again asks nothing more while the question stands.
    close_key(&mut setup);
    assert_eq!(setup.core.take(), []);
    // Keys answer the question and do not reach the program.
    setup.cx.simulate_keystrokes("x left");
    assert_eq!(setup.core.take(), []);
    assert_eq!(close_choice_of(&mut setup, 1), Some(CloseChoice::Close));

    setup.cx.simulate_keystrokes("enter");
    setup.cx.run_until_parked();

    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(1) }]);
    assert_eq!(close_choice_of(&mut setup, 1), None);
}

#[gpui::test]
fn a_pane_whose_core_gives_no_answer_asks_too(cx: &mut TestAppContext) {
    asks_where_nobody_can_tell(cx, None);
}

#[gpui::test]
fn enter_on_the_fresh_question_closes_nothing(cx: &mut TestAppContext) {
    let mut setup = open_in_session(cx);
    setup.core.shell_waits.set(Some(Some(false)));
    close_key(&mut setup);
    setup.core.take();

    // Typing that was under way: Enter takes "Cancel".
    setup.cx.simulate_keystrokes("enter");
    setup.cx.run_until_parked();

    assert_eq!(setup.core.take(), []);
    assert_eq!(close_choice_of(&mut setup, 1), None);
    assert_eq!(setup.shape(), "1");
}

#[gpui::test]
fn escape_cancels_the_question_before_closing(cx: &mut TestAppContext) {
    let mut setup = open_in_session(cx);
    setup.core.shell_waits.set(Some(Some(false)));
    close_key(&mut setup);
    setup.core.take();
    setup.cx.simulate_keystrokes("left left");

    setup.cx.simulate_keystrokes("escape");
    setup.cx.run_until_parked();

    assert_eq!(setup.core.take(), []);
    assert_eq!(close_choice_of(&mut setup, 1), None);
    // Afterwards keys go to the program again.
    setup.cx.simulate_keystrokes("x");
    assert_eq!(
        setup.core.take(),
        [Request::Input {
            pane: PaneId(1),
            bytes: b"x".to_vec()
        }]
    );
}

#[gpui::test]
fn a_lost_pane_closes_without_a_question(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    lost_on_build_box(&mut setup);
    setup.core.shell_waits.set(Some(Some(false)));

    close_key(&mut setup);

    // Not even asked: its session is not ended by closing it.
    assert_eq!(setup.core.take(), [Request::ClosePane { pane: PaneId(3) }]);
    assert_eq!(close_choice_of(&mut setup, 3), None);
    assert!(!detachable(&mut setup, 3));
}

#[gpui::test]
fn the_close_button_asks_in_the_pane_when_a_program_runs(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.shell_waits.set(Some(Some(false)));

    click_button(&mut setup, 1, HeaderButton::Close);
    setup.cx.run_until_parked();

    assert_eq!(setup.core.take(), [Request::ShellWaits { pane: PaneId(1) }]);
    assert_eq!(close_choice_of(&mut setup, 1), Some(CloseChoice::Cancel));
    assert_eq!(close_choice_of(&mut setup, 2), None);
    // The answer is given in that pane: it has the keyboard.
    assert_eq!(setup.active(), Some(PaneId(1)));
}

#[gpui::test]
fn ctrl_over_a_pane_asks_for_its_remote_once_and_a_click_on_a_reference_opens_the_address(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    let opened = links_opened(&mut setup);
    *setup.core.remote.borrow_mut() = Some(GITLAB_REMOTE.to_owned());
    setup.event(Event::Output {
        pane: PaneId(1),
        bytes: b"see !243 now".to_vec(),
    });
    let view = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace
            .pane_view(PaneId(1))
            .expect("the pane exists")
            .clone()
    });
    let geometry = view
        .read_with(setup.cx, |view, _| view.geometry())
        .expect("the pane was painted");
    let on_it = geometry.cell_center(0, 5);
    setup.core.take();

    // Without Ctrl nothing is asked.
    setup
        .cx
        .simulate_mouse_move(on_it, None::<MouseButton>, Modifiers::none());
    setup.cx.run_until_parked();
    assert_eq!(remote_questions(&setup.core.take()), Vec::<u64>::new());

    // Ctrl over the pane asks the core, once.
    setup
        .cx
        .simulate_mouse_move(on_it, None::<MouseButton>, Modifiers::control());
    setup.cx.run_until_parked();
    assert_eq!(remote_questions(&setup.core.take()), [1]);
    assert_eq!(
        view.read_with(setup.cx, |view, _| view.remote().map(str::to_owned)),
        Some(GITLAB_REMOTE.to_owned())
    );
    let shown = view.read_with(setup.cx, |view, _| view.link_target_shown());
    assert_eq!(shown.map(|shown| shown.target).as_deref(), Some(GITLAB_MR));

    // The click opens the address made from the remote; the core is not
    // asked again while the answer is fresh, and hears nothing of it.
    setup.cx.simulate_click(on_it, Modifiers::control());
    setup.cx.run_until_parked();
    assert_eq!(*opened.urls.borrow(), [GITLAB_MR]);
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn the_panel_asks_for_the_remote_of_its_pane_where_an_answer_names_a_reference(
    cx: &mut TestAppContext,
) {
    let mut setup = open(cx);
    *setup.core.remote.borrow_mut() = Some(GITLAB_REMOTE.to_owned());
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(100, "The fix is in."));
    setup.cx.simulate_keystrokes("ctrl-shift-p");
    setup.cx.run_until_parked();
    // An answer without a reference needs no remote.
    assert_eq!(remote_questions(&setup.core.take()), Vec::<u64>::new());

    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(200, "Opened !243 for #17."));
    a_while(&mut setup);
    assert_eq!(remote_questions(&setup.core.take()), [1]);
    let panel = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.agent_panel().clone());
    assert_eq!(
        panel.read_with(setup.cx, |panel, _| panel.links()),
        [GITLAB_MR, GITLAB_ISSUE]
    );

    // A newer answer asks nothing while the remote is fresh.
    setup
        .core
        .agents
        .borrow_mut()
        .insert(1, agent_report(300, "Opened !243 for #17 and #18."));
    a_while(&mut setup);
    assert_eq!(remote_questions(&setup.core.take()), Vec::<u64>::new());
    assert_eq!(panel.read_with(setup.cx, |panel, _| panel.links()).len(), 3);
}

#[gpui::test]
fn a_click_on_the_name_in_the_header_names_the_pane_and_keeps_the_name(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    setup.split_right(2);
    setup.core.take();

    // The name of pane 1 stands at the left of its header.
    let spot = name_spot(&mut setup, 1);
    let header = setup.header_bounds(1);
    assert!(header.contains(&spot.center()), "{spot:?} in {header:?}");

    setup.press(spot.center());
    // Nothing opens while the button is down: it may become a drag.
    assert_eq!(naming_of(&mut setup), None);
    setup.release(spot.center());
    assert_eq!(naming_of(&mut setup), Some((PaneId(1), String::new())));
    assert_eq!(setup.active(), Some(PaneId(1)));
    // The field has the keyboard.
    setup.cx.simulate_input("deploy");
    setup.cx.simulate_keystrokes("enter");

    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("deploy"));
    assert_eq!(
        kept_name(directory.path(), &local("pane-1")).as_deref(),
        Some("deploy")
    );
    assert!(
        !setup
            .core
            .take()
            .iter()
            .any(|request| matches!(request, Request::Input { .. })),
        "the name is no input"
    );
}

#[gpui::test]
fn a_drag_that_starts_on_the_name_moves_the_pane_and_opens_no_field(cx: &mut TestAppContext) {
    let mut setup = open_three(cx);
    let spot = name_spot(&mut setup, 1);
    let zone = setup.zone(3, Edge::Right);

    setup.press(spot.center());
    setup.drag_to(zone);
    setup.release(zone);

    assert_eq!(naming_of(&mut setup), None);
    assert_eq!(setup.shape(), "[2 3 1]");
}

#[gpui::test]
fn a_double_click_beside_the_name_still_zooms(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let header = setup.header_bounds(1);
    // Far right of the name, left of the buttons.
    let beside = point(header.center().x, header.center().y);
    setup.cx.simulate_event(MouseDownEvent {
        position: beside,
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    setup.release(beside);
    let zoomed = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.zoomed_pane());
    assert_eq!(zoomed, Some(PaneId(1)));
    assert_eq!(naming_of(&mut setup), None);
}

#[gpui::test]
fn the_rename_key_works_while_the_terminal_has_the_keyboard_and_the_name_is_kept(
    cx: &mut TestAppContext,
) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_names(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    let view = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.pane_view(PaneId(1)).expect("the pane").clone()
    });
    setup
        .cx
        .update(|window, cx| gpui::Focusable::focus_handle(view.read(cx), cx).focus(window, cx));
    setup.cx.simulate_keystrokes("x");
    assert!(
        setup.core.take().contains(&input(1, b"x")),
        "the terminal has the keys"
    );

    setup.cx.simulate_keystrokes("ctrl-shift-r");
    assert_eq!(naming_of(&mut setup), Some((PaneId(1), String::new())));
    setup.cx.simulate_input("logs");
    setup.cx.simulate_keystrokes("enter");

    assert_eq!(heading_of(&mut setup, 1).as_deref(), Some("logs"));
    assert_eq!(sidebar_of(&mut setup).0, [(1, "logs".to_owned())]);
    assert_eq!(
        kept_name(directory.path(), &local("pane-1")).as_deref(),
        Some("logs")
    );
    assert!(!setup
        .core
        .take()
        .iter()
        .any(|request| matches!(request, Request::Input { bytes, .. } if bytes != b"x")));
}

#[gpui::test]
fn folders_are_made_named_and_filled_from_the_sidebar(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_folders(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    setup.split_right(2);
    setup.split_right(3);

    // "+ Folder", a name, Enter.
    let new = setup
        .cx
        .debug_bounds("sidebar-new-folder")
        .expect("the way to a new folder is shown");
    setup.cx.simulate_click(new.center(), Modifiers::none());
    setup.cx.simulate_input("mimir");
    setup.cx.simulate_keystrokes("enter");
    assert_eq!(folders_of(&mut setup), ["mimir"]);
    // An empty name makes nothing.
    setup.cx.simulate_click(new.center(), Modifiers::none());
    setup.cx.simulate_keystrokes("enter");
    assert_eq!(folders_of(&mut setup), ["mimir"]);

    let mimir = folder_id(&mut setup, "mimir");
    from_sidebar(
        &mut setup,
        SidebarEvent::PaneFolderRequested {
            pane: PaneId(3),
            folder: Some(mimir.clone()),
        },
    );
    assert_eq!(shown_folders(&mut setup), [("mimir".to_owned(), vec![3])]);
    // The pane is no longer under its host.
    assert_eq!(
        sidebar_of(&mut setup)
            .0
            .iter()
            .map(|(pane, _)| *pane)
            .collect::<Vec<_>>(),
        [1, 2]
    );
    // The digits run through the list as it shows it: pane 3 is first.
    setup.cx.simulate_keystrokes("alt-1");
    assert_eq!(setup.active(), Some(PaneId(3)));
    setup.cx.simulate_keystrokes("alt-2");
    assert_eq!(setup.active(), Some(PaneId(1)));

    // Renamed, and taken out again.
    from_sidebar(
        &mut setup,
        SidebarEvent::FolderRenameRequested {
            folder: mimir.clone(),
            name: "  proj  ".into(),
        },
    );
    assert_eq!(folders_of(&mut setup), ["proj"]);
    from_sidebar(
        &mut setup,
        SidebarEvent::PaneFolderRequested {
            pane: PaneId(3),
            folder: None,
        },
    );
    assert_eq!(shown_folders(&mut setup), [("proj".to_owned(), vec![])]);
    assert_eq!(sidebar_of(&mut setup).0.len(), 3);
}

#[gpui::test]
fn the_overview_from_the_sidebar_has_the_keyboard_and_a_row_leads_to_its_pane(
    cx: &mut TestAppContext,
) {
    use mimir_ui::overview_page::OverviewPageEvent;
    let mut setup = open_two(cx);
    assert_eq!(
        carry(&mut setup, Tool::MinimizePane { pane: 1 }),
        Ok(Carried::Changed(Change::Minimized { pane: 1 }))
    );
    choose_in_sidebar(&mut setup, SidebarEvent::OverviewRequested);
    assert!(overview_page(&mut setup).is_some());
    assert!(overview_has_keyboard(&mut setup));
    // The minimised pane is listed, and says so.
    let marks = overview_page(&mut setup)
        .expect("shown")
        .read_with(setup.cx, |page, _| {
            page.rows()
                .terminals
                .iter()
                .find(|row| row.pane == PaneId(1))
                .map(|row| row.marks.clone())
        });
    assert_eq!(
        marks,
        Some(vec![mimir_ui::overview_page::PaneMark::Minimized])
    );

    let page = overview_page(&mut setup).expect("shown");
    page.update(setup.cx, |_, cx| {
        cx.emit(OverviewPageEvent::Chosen(PaneId(1)))
    });
    setup.cx.run_until_parked();

    // The pane is back and has the keyboard; the page is gone.
    assert!(overview_page(&mut setup).is_none());
    assert_eq!(minimised(&mut setup), Vec::<u64>::new());
    assert_eq!(setup.active(), Some(PaneId(1)));
    setup.core.take();
    setup.cx.simulate_keystrokes("x");
    assert!(setup.core.take().contains(&input(1, b"x")));
}

#[gpui::test]
fn an_isolated_pane_is_listed_in_the_overview_and_marked(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    // Pane 2 has the keyboard; the user isolates it.
    setup.cx.dispatch_action(ToggleIsolation);
    assert_eq!(isolated(&mut setup), [2]);
    choose_in_sidebar(&mut setup, SidebarEvent::OverviewRequested);

    let marks = overview_page(&mut setup)
        .expect("shown")
        .read_with(setup.cx, |page, _| {
            page.rows()
                .terminals
                .iter()
                .map(|row| (row.pane.0, row.marks.clone()))
                .collect::<Vec<_>>()
        });
    assert_eq!(
        marks,
        [
            (1, Vec::new()),
            (2, vec![mimir_ui::overview_page::PaneMark::Isolated])
        ]
    );
}

#[gpui::test]
fn a_pane_dragged_onto_a_folder_in_the_sidebar_is_kept_there_after_a_restart(
    cx: &mut TestAppContext,
) {
    let directory = tempfile::tempdir().expect("a directory");
    {
        let mut setup = open_with_folders(cx, FirstPanes::Sessions(Vec::new()), directory.path());
        setup.announce(1);
        setup.split_right(2);
        let proj = setup
            .workspace
            .update(setup.cx, |workspace, cx| {
                workspace.create_folder("proj", None, cx)
            })
            .expect("made");
        setup.cx.run_until_parked();

        let from = pane_line(&mut setup, 1).center();
        let to = folder_line(&mut setup, &proj).center();
        drag_row(&mut setup, from, to);
        assert_eq!(shown_folders(&mut setup), [("proj".to_owned(), vec![1])]);
        let still = setup.workspace.read_with(setup.cx, |workspace, _| {
            workspace.pane_folder(PaneId(1)).map(str::to_owned)
        });
        assert_eq!(still, Some(proj.clone()));
        // It no longer stands under its host.
        assert_eq!(
            sidebar_of(&mut setup)
                .0
                .iter()
                .map(|(pane, _)| *pane)
                .collect::<Vec<_>>(),
            [2]
        );

        // A plain click on the row of the other pane gives it the keyboard
        // and moves nothing.
        let other = pane_line(&mut setup, 2).center();
        setup.cx.simulate_click(other, Modifiers::none());
        assert_eq!(setup.active(), Some(PaneId(2)));
        assert_eq!(shown_folders(&mut setup), [("proj".to_owned(), vec![1])]);

        // Out onto the host, and in once more.
        let from = pane_line(&mut setup, 1).center();
        let host = sidebar_line(&mut setup, |line| {
            matches!(line, mimir_ui::sidebar::Line::Host { .. })
        })
        .center();
        drag_row(&mut setup, from, host);
        assert_eq!(shown_folders(&mut setup), [("proj".to_owned(), vec![])]);
        let from = pane_line(&mut setup, 1).center();
        let to = folder_line(&mut setup, &proj).center();
        drag_row(&mut setup, from, to);
        assert_eq!(shown_folders(&mut setup), [("proj".to_owned(), vec![1])]);
    }

    let mut setup = open_with_folders(
        cx,
        FirstPanes::Sessions(vec!["pane-1".to_owned()]),
        directory.path(),
    );
    setup.announce(1);
    assert_eq!(shown_folders(&mut setup), [("proj".to_owned(), vec![1])]);
}

#[gpui::test]
fn a_folder_dragged_in_the_sidebar_takes_its_new_place_and_keeps_it(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_folders(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    let (a, _b, c) = setup.workspace.update(setup.cx, |workspace, cx| {
        (
            workspace.create_folder("a", None, cx).expect("made"),
            workspace.create_folder("b", None, cx).expect("made"),
            workspace.create_folder("c", None, cx).expect("made"),
        )
    });
    setup.cx.run_until_parked();

    // "a" by the end of its heading, down to the lower half of "c".
    let heading = folder_line(&mut setup, &a);
    let from = point(heading.right() - px(12.), heading.center().y);
    let to = point(from.x, folder_line(&mut setup, &c).bottom() - px(2.));
    drag_row(&mut setup, from, to);

    assert_eq!(folders_of(&mut setup), ["b", "c", "a"]);
    let kept = mimir_ui::pane_folders::PaneFolders::new(
        mimir_core::store::Store::open(directory.path()).expect("the store opens"),
    )
    .folders()
    .expect("read")
    .into_iter()
    .map(|folder| folder.name)
    .collect::<Vec<_>>();
    assert_eq!(kept, ["b", "c", "a"]);

    // The place a folder is given beyond the end is the end; a folder that
    // is not there is no folder.
    setup.workspace.update(setup.cx, |workspace, cx| {
        assert!(workspace.place_folder(&c, 9, cx));
        assert!(!workspace.place_folder(&"0".repeat(32), 0, cx));
    });
    assert_eq!(folders_of(&mut setup), ["b", "a", "c"]);
}

#[gpui::test]
fn escape_gives_up_a_drag_in_the_sidebar_and_does_not_reach_the_pane(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a directory");
    let mut setup = open_with_folders(cx, FirstPanes::Sessions(Vec::new()), directory.path());
    setup.announce(1);
    let folder = setup
        .workspace
        .update(setup.cx, |workspace, cx| {
            workspace.create_folder("mimir", None, cx)
        })
        .expect("made");
    setup.cx.run_until_parked();
    setup.core.take();

    let from = pane_line(&mut setup, 1).center();
    let to = folder_line(&mut setup, &folder).center();
    setup.press(from);
    setup.drag_through_within_a_frame(&[point(from.x, from.y - px(8.)), to]);
    setup.cx.run_until_parked();
    let held = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.sidebar().read(cx).drop_target()
    });
    assert_eq!(
        held,
        Some(mimir_ui::sidebar::DropTarget::Into(folder.clone()))
    );
    setup.cx.simulate_keystrokes("escape");
    setup.release(to);
    setup.cx.run_until_parked();

    assert_eq!(shown_folders(&mut setup), [("mimir".to_owned(), vec![])]);
    // The key was the drag's: the program in the pane got no Escape.
    assert!(!setup.core.take().iter().any(|request| matches!(
        request,
        Request::Input { bytes, .. } if bytes.contains(&0x1b)
    )));
}

#[gpui::test]
fn the_key_asks_the_core_to_let_simple_ai_commands_run_unasked_in_the_active_pane(
    cx: &mut TestAppContext,
) {
    use mimir_core::access::{DeveloperMode, PaneSite};
    use mimir_ui::workspace::ToggleSimpleCommands;
    let mut setup = open_two(cx);
    let events = told(&mut setup);

    setup.cx.dispatch_action(ToggleSimpleCommands);
    // Not at one key press: the window asks the user first (finding T2).
    assert_eq!(decided(&events), []);
    confirm_lift(&mut setup);

    // The window only asks; the core decides. No mark before it has.
    assert_eq!(
        decided(&events),
        [
            confirmed_by_click(mimir_core::access::Widening::SimpleCommandsUnasked { pane: 2 }),
            simple_commands_asked(2, true, PaneSite::Local)
        ]
    );
    assert!(painted_at(&mut setup, "pane-simple-2").is_none());

    // The core says it is on: header, sidebar and the line at the bottom
    // say so, for pane 2 only.
    gate_says(&mut setup, &[2], DeveloperMode::default());
    assert!(painted_at(&mut setup, "pane-simple-2").is_some());
    assert!(painted_at(&mut setup, "sidebar-simple-2").is_some());
    assert!(painted_at(&mut setup, "pane-simple-1").is_none());
    assert!(painted_at(&mut setup, "sidebar-simple-1").is_none());
    let unasked = setup.workspace.read_with(setup.cx, |workspace, _| {
        (
            workspace.simple_commands_unasked(PaneId(1)),
            workspace.simple_commands_unasked(PaneId(2)),
        )
    });
    assert_eq!(unasked, (false, true));
    let said = setup
        .workspace
        .read_with(setup.cx, |workspace, _| {
            workspace.notice().map(str::to_owned)
        })
        .expect("the window says it");
    assert!(said.contains('2'), "{said}");

    // The same key asks to switch it off again.
    setup.cx.dispatch_action(ToggleSimpleCommands);
    assert_eq!(
        events.borrow().last(),
        Some(&simple_commands_asked(2, false, PaneSite::Local))
    );
    gate_says(&mut setup, &[], DeveloperMode::default());
    assert!(painted_at(&mut setup, "pane-simple-2").is_none());
    assert!(painted_at(&mut setup, "sidebar-simple-2").is_none());
    // None of this is anything for a program.
    assert_eq!(setup.core.take(), []);
}

#[gpui::test]
fn the_context_menu_of_a_pane_switches_simple_ai_commands(cx: &mut TestAppContext) {
    use mimir_core::access::{DeveloperMode, PaneSite};
    let mut setup = open_two(cx);
    let events = told(&mut setup);
    let at = setup.grid(1).center();
    setup
        .cx
        .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    setup
        .cx
        .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    let entry = painted_at(&mut setup, "menu-simple-commands").expect("the entry");
    setup.cx.simulate_click(entry.center(), Modifiers::none());
    // Not at one click: the window asks the user first (finding T2).
    assert_eq!(decided(&events), []);
    confirm_lift(&mut setup);

    assert_eq!(
        decided(&events),
        [
            confirmed_by_click(mimir_core::access::Widening::SimpleCommandsUnasked { pane: 1 }),
            simple_commands_asked(1, true, PaneSite::Local)
        ]
    );
    // The pane's view knows what the core said, for the words of its menu.
    gate_says(&mut setup, &[1], DeveloperMode::default());
    let told_view = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .pane_view(PaneId(1))
            .expect("the pane")
            .read(cx)
            .simple_commands_unasked()
    });
    assert!(told_view);
}

#[gpui::test]
fn the_overview_shows_the_switch_and_its_key_switches_the_row_with_the_cursor(
    cx: &mut TestAppContext,
) {
    use mimir_core::access::{DeveloperMode, PaneSite};
    use mimir_ui::overview_page::PaneMark;
    let mut setup = open_two(cx);
    gate_says(&mut setup, &[2], DeveloperMode::default());
    let events = told(&mut setup);
    choose_in_sidebar(&mut setup, SidebarEvent::OverviewRequested);
    assert!(overview_has_keyboard(&mut setup));

    let marks = |setup: &mut Setup, pane: u64| {
        overview_page(setup)
            .expect("shown")
            .read_with(setup.cx, |page, _| {
                page.rows()
                    .terminals
                    .iter()
                    .find(|row| row.pane == PaneId(pane))
                    .map(|row| row.marks.clone())
            })
    };
    assert_eq!(marks(&mut setup, 1), Some(vec![]));
    assert_eq!(
        marks(&mut setup, 2),
        Some(vec![PaneMark::SimpleCommandsUnasked])
    );

    // The cursor stands on the first row: the key asks for pane 1, and
    // the window asks the user first (finding T2).
    setup.cx.simulate_keystrokes("ctrl-shift-x");
    assert_eq!(decided(&events), []);
    confirm_lift(&mut setup);
    assert_eq!(
        decided(&events),
        [
            confirmed_by_click(mimir_core::access::Widening::SimpleCommandsUnasked { pane: 1 }),
            simple_commands_asked(1, true, PaneSite::Local)
        ]
    );
    // The page stays, with the keyboard.
    assert!(overview_has_keyboard(&mut setup));
    // On the row of pane 2 it asks to switch it off.
    setup.cx.simulate_keystrokes("down ctrl-shift-x");
    assert_eq!(
        events.borrow().last(),
        Some(&simple_commands_asked(2, false, PaneSite::Local))
    );
}

#[gpui::test]
fn the_mark_stands_in_the_header_and_the_sidebar_at_text_size_14_and_20(cx: &mut TestAppContext) {
    use mimir_core::access::DeveloperMode;
    use mimir_ui::theme::TextSize;
    let mut setup = open_two(cx);
    // A long title, so that the header has to give way somewhere.
    setup.event(Event::Title {
        pane: PaneId(2),
        title: Some("a very long title ".repeat(4).trim().to_owned()),
    });
    gate_says(&mut setup, &[2], DeveloperMode::default());
    for pixels in [14, 20] {
        let size = TextSize::from_pixels(pixels).expect("a step");
        setup
            .workspace
            .update_in(setup.cx, |workspace, window, cx| {
                workspace.set_text_size(size, window, cx)
            });
        setup.cx.run_until_parked();

        let header = setup.header_bounds(2);
        let mark = painted_at(&mut setup, "pane-simple-2")
            .unwrap_or_else(|| panic!("no mark in the header at {pixels}"));
        let slack = px(0.5);
        assert!(
            mark.left() >= header.left() - slack
                && mark.right() <= header.right() + slack
                && mark.top() >= header.top() - slack
                && mark.bottom() <= header.bottom() + slack,
            "at {pixels}: {mark:?} not in {header:?}"
        );
        // It stands before the buttons, which are not covered.
        let close = button(&mut setup, 2, HeaderButton::Close).expect("the close button");
        assert!(mark.right() <= close.left() + slack, "at {pixels}");

        let sidebar = painted_at(&mut setup, "sidebar").expect("the sidebar");
        let row = painted_at(&mut setup, "sidebar-simple-2")
            .unwrap_or_else(|| panic!("no mark in the sidebar at {pixels}"));
        assert!(
            row.left() >= sidebar.left() - slack && row.right() <= sidebar.right() + slack,
            "at {pixels}: {row:?} not in {sidebar:?}"
        );
    }
}

#[gpui::test]
fn the_overview_says_server_before_isolated_and_the_sidebar_marks_a_server_without_a_pane(
    cx: &mut TestAppContext,
) {
    use mimir_ui::overview_page::PaneMark;
    let mut setup = open_two(cx);
    // A server without a pane: its row in the sidebar says what it is.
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
    let marked: Vec<(String, bool)> = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace
            .sidebar()
            .read(cx)
            .overview()
            .profiles
            .iter()
            .map(|profile| (profile.label.clone(), profile.server))
            .collect()
    });
    assert_eq!(
        marked,
        [
            ("Build box".to_owned(), true),
            ("deploy@staging.example.org".to_owned(), false),
        ]
    );

    // With a pane: the overview names it first in the state.
    press(&mut setup, "sidebar-profile-0");
    setup.announce(3);
    choose_in_sidebar(&mut setup, SidebarEvent::OverviewRequested);
    let page = overview_page(&mut setup).expect("the overview is shown");
    let marks = page.read_with(setup.cx, |page, _| {
        page.rows()
            .terminals
            .iter()
            .find(|row| row.pane == PaneId(3))
            .map(|row| row.marks.clone())
    });
    assert_eq!(marks, Some(vec![PaneMark::Server, PaneMark::Isolated]));
}

#[gpui::test]
fn the_pane_menu_writes_the_command_of_a_key_into_the_pane_without_enter(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.ssh_keys.borrow_mut().push(listed_key());

    insert_public_key(&mut setup, 1);
    // What the menu asked on its way (the remote of the pane) is not what
    // this test is about.
    setup.core.take();
    let picker = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.key_picker());
    assert_eq!(
        picker,
        Some((PaneId(1), vec![listed_key().id])),
        "the keys, for the pane the menu was opened in"
    );
    let into = painted_at(&mut setup, "key-picker-into-pane-0").expect("into the pane");
    setup.cx.simulate_click(into.center(), Modifiers::none());
    setup.cx.run_until_parked();

    // Exactly the command, as the user's own paste, and no Enter.
    let command = listed_key().install_command;
    assert!(!command.contains(['\n', '\r']));
    assert_eq!(
        setup.core.take(),
        [Request::Paste {
            pane: PaneId(1),
            text: command,
            confirmed: false,
        }]
    );
}

#[gpui::test]
fn the_pane_menu_copies_the_command_and_the_public_key(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.core.ssh_keys.borrow_mut().push(listed_key());
    insert_public_key(&mut setup, 2);
    setup.core.take();

    let command = painted_at(&mut setup, "key-picker-command-0").expect("copy the command");
    setup.cx.simulate_click(command.center(), Modifiers::none());
    let copied = setup.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied, Some(listed_key().install_command));
    let public = painted_at(&mut setup, "key-picker-public-0").expect("copy the public key");
    setup.cx.simulate_click(public.center(), Modifiers::none());
    let copied = setup.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied, Some(listed_key().public_key));
    // Copying sends nothing to any pane.
    assert_eq!(setup.core.take(), []);

    let close = painted_at(&mut setup, "key-picker-close").expect("close");
    setup.cx.simulate_click(close.center(), Modifiers::none());
    setup.cx.run_until_parked();
    assert!(painted_at(&mut setup, "key-picker").is_none());
}

#[gpui::test]
fn a_key_that_was_not_made_keeps_its_pane_and_the_page_stays_away(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let pane = make_stick_from_the_page(&mut setup);
    setup.event(Event::SshKeyMade {
        pane: PaneId(pane),
        outcome: mimir_proto::SshKeygenOutcome::Failed,
    });
    setup.event(Event::PaneExited {
        pane: PaneId(pane),
        exit: Exit::Code(1),
    });
    setup.cx.run_until_parked();

    // The words of ssh-keygen are read in the pane.
    assert!(!ssh_shown(&mut setup));
    assert!(setup.pane_bounds(pane).size.width > px(0.));
}

#[gpui::test]
fn server_never_gives_way_in_a_narrow_header_the_name_is_cut_at_text_sizes_12_14_and_20(
    cx: &mut TestAppContext,
) {
    let mut setup = a_server_pane_with_a_long_title(cx);
    let buttons = [
        HeaderButton::AgentPanel,
        HeaderButton::SplitRight,
        HeaderButton::SplitDown,
        HeaderButton::Zoom,
        HeaderButton::Minimize,
        HeaderButton::Close,
    ];
    for pixels in [12, 14, 20] {
        set_text_size_of(&mut setup, pixels);
        let scale = pixels as f32 / 14.;
        let mut checked = 0;
        for width in (300..=1800).rev().step_by(50) {
            setup.cx.simulate_resize(size(px(width as f32), px(700.)));
            redraw(&mut setup);
            let header = setup.header_bounds(3);
            // A header narrower than the room it keeps for a title before
            // it shows a single button has no room for a word at all.
            if f32::from(header.size.width) < 80. * scale {
                continue;
            }
            checked += 1;
            let at = format!("{width} px, text size {pixels}");
            let tags = header_tags_of(&mut setup, 3);
            assert_eq!(
                tags.first().map(|(text, _)| text.as_str()),
                Some(SERVER_TAG),
                "Server gave way at {at}: {tags:?}"
            );
            let chip = painted_at(&mut setup, "pane-tag-3-0")
                .unwrap_or_else(|| panic!("no Server in the header at {at}"));
            let slack = px(0.5);
            assert!(chip.left() >= header.left() - slack, "{at}");
            assert!(chip.right() <= header.right() + slack, "{at}");
            assert!(chip.top() >= header.top() - slack, "{at}");
            assert!(chip.bottom() <= header.bottom() + slack, "{at}");
            // Before every button that is there, which it does not cover.
            for button in buttons {
                let place = setup.workspace.read_with(setup.cx, |workspace, _| {
                    workspace.header_button_bounds(PaneId(3), button)
                });
                if let Some(place) = place {
                    assert!(
                        chip.right() <= place.left() + px(1.),
                        "{at}: over {button:?}"
                    );
                }
            }
            // The name is cut before it, never laid over it.
            let name = setup.workspace.read_with(setup.cx, |workspace, _| {
                workspace.header_name_bounds(PaneId(3))
            });
            if let Some(name) = name {
                assert!(name.right() <= chip.left() + px(1.), "{at}: over the name");
            }
        }
        assert!(checked > 5, "too few widths checked at text size {pixels}");
    }
}

#[gpui::test]
fn server_never_gives_way_in_the_row_of_the_sidebar_the_label_is_cut_at_text_sizes_12_14_and_20(
    cx: &mut TestAppContext,
) {
    let mut setup = a_server_pane_with_a_long_title(cx);
    for pixels in [12, 14, 20] {
        set_text_size_of(&mut setup, pixels);
        for width in [1800., 900.] {
            setup.cx.simulate_resize(size(px(width), px(700.)));
            redraw(&mut setup);
            let at = format!("{width} px, text size {pixels}");
            let sidebar = painted_at(&mut setup, "sidebar").expect("the sidebar");
            let chip = painted_at(&mut setup, "sidebar-server-3")
                .unwrap_or_else(|| panic!("no Server in the row at {at}"));
            let slack = px(0.5);
            assert!(
                chip.left() >= sidebar.left() - slack && chip.right() <= sidebar.right() + slack,
                "{at}: {chip:?} not in {sidebar:?}"
            );
        }
    }
}

#[gpui::test]
fn the_width_of_the_sidebar_follows_the_text_size_until_the_user_drags_it(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    for pixels in [12, 14, 16, 18, 20, 14] {
        set_text_size_of(&mut setup, pixels);
        redraw(&mut setup);
        assert!(
            (f32::from(sidebar_width(&mut setup)) - first_width(pixels)).abs() < 1.,
            "text size {pixels}: {:?}",
            sidebar_width(&mut setup)
        );
    }
    // What a restart keeps says that it has its width at first.
    assert_eq!(
        layout_of(&mut setup).sidebar_width,
        mimir_ui::theme::SIDEBAR_WIDTH
    );

    // Dragged at 20, the user's width holds at every other size and over
    // a restart.
    set_text_size_of(&mut setup, 20);
    redraw(&mut setup);
    let edge = sidebar_edge(&mut setup);
    setup.press(edge);
    setup.drag_to(point(edge.x + px(30.), edge.y));
    setup.release(point(edge.x + px(30.), edge.y));
    let made = sidebar_width(&mut setup);
    assert!(near(made, px(first_width(20) + 30.)), "{made:?}");
    for pixels in [12, 14, 20] {
        set_text_size_of(&mut setup, pixels);
        redraw(&mut setup);
        assert!(near(sidebar_width(&mut setup), made), "text size {pixels}");
    }
    assert!(near(px(layout_of(&mut setup).sidebar_width), made));
}

#[gpui::test]
fn server_and_isolated_stand_whole_in_the_sidebar_at_its_least_width_at_every_text_size(
    cx: &mut TestAppContext,
) {
    let mut setup = a_server_pane_with_a_long_title(cx);
    setup.cx.simulate_resize(size(px(1600.), px(700.)));
    for pixels in [12, 14, 16, 18, 20] {
        set_text_size_of(&mut setup, pixels);
        redraw(&mut setup);
        // Dragged as far to the left as it goes.
        let edge = sidebar_edge(&mut setup);
        setup.press(edge);
        setup.drag_to(point(px(0.), edge.y));
        setup.release(point(px(0.), edge.y));
        redraw(&mut setup);
        let at = format!("text size {pixels}");
        let least = setup.workspace.read_with(setup.cx, |workspace, cx| {
            workspace.sidebar().read(cx).least_width()
        });
        assert!(near(sidebar_width(&mut setup), px(least)), "{at}");
        // Narrower than at first, but never so narrow that a mark that
        // never gives way is cut.
        assert!(least < first_width(pixels), "{at}: {least}");
        let sidebar = painted_at(&mut setup, "sidebar").expect("the sidebar");
        for chip in ["sidebar-server-3", "sidebar-isolated-3"] {
            let drawn = painted_at(&mut setup, chip).unwrap_or_else(|| panic!("no {chip} at {at}"));
            assert!(
                drawn.left() >= sidebar.left() - px(0.5)
                    && drawn.right() <= sidebar.right() + px(0.5),
                "{chip} {drawn:?} in {sidebar:?} at {at}"
            );
        }
    }
    // The least width hangs on no pane: with nothing in the list it is the
    // same, at the largest text.
    let least = |setup: &mut Setup| {
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            workspace.sidebar().read(cx).least_width()
        })
    };
    let with_marks = least(&mut setup);
    let sidebar = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.sidebar().clone());
    sidebar.update(setup.cx, |sidebar, cx| {
        sidebar.set_overview(mimir_ui::sidebar::Overview::default(), cx)
    });
    assert_eq!(least(&mut setup), with_marks);
}

#[gpui::test]
fn the_line_of_a_pane_started_anew_takes_at_most_half_of_a_small_pane_and_keeps_its_title(
    cx: &mut TestAppContext,
) {
    let mut setup = open_after_restart(cx, &["pane-2"], layout_before_the_restart(), |_| {});
    setup.announce(1);
    setup.announce(2);
    assert!(restarted_words_of(&mut setup, 2).is_some());
    for (width, height) in [(640., 400.), (500., 320.)] {
        setup.cx.simulate_resize(gpui::size(px(width), px(height)));
        redraw(&mut setup);
        let pane = setup.pane_bounds(2);
        let line = setup
            .cx
            .debug_bounds("pane-restarted-2")
            .expect("the line is shown");
        assert!(
            f32::from(line.size.height) <= f32::from(pane.size.height) / 2. + 1.,
            "{width}x{height}: {line:?} in {pane:?}"
        );
        // Its title stands at its top, whole.
        let title = setup
            .cx
            .debug_bounds("pane-restarted-title-2")
            .expect("the title is shown");
        assert!(
            title.top() >= line.top() && title.bottom() <= line.bottom() + px(0.5),
            "{width}x{height}: {title:?} in {line:?}"
        );
    }
}

#[gpui::test]
fn a_pane_whose_shell_started_with_own_or_clean_settings_says_so_quietly_in_its_header(
    cx: &mut TestAppContext,
) {
    use mimir_proto::ssh::SshShell;
    for (shell, word) in [
        (SshShell::Own, "own shell"),
        (SshShell::Clean, "clean shell"),
    ] {
        let mut setup = open_two(cx);
        connect_to(&mut setup, build_box_with(shell));
        // Before the host said that the shell is there, nothing is said.
        assert!(!header_words(&mut setup, 3).iter().any(|tag| tag == word));

        in_a_new_session(&mut setup);

        let tags = header_tags_of(&mut setup, 3);
        let tag = tags
            .iter()
            .find(|(text, _)| text == word)
            .unwrap_or_else(|| panic!("{word} in {tags:?}"));
        assert_eq!(tag.1, mimir_ui::tags::TagLook::Quiet);
        // It is the header's: the row of the sidebar does not carry it.
        assert!(!row_tags(&mut setup, 3).iter().any(|tag| tag == word));
        // A pane of this machine has none.
        assert!(header_words(&mut setup, 1).is_empty());
    }

    // The host's own start says nothing, in a session or without one.
    let mut setup = open_two(cx);
    connect_to(&mut setup, build_box_with(SshShell::Host));
    in_a_new_session(&mut setup);
    assert!(!header_words(&mut setup, 3)
        .iter()
        .any(|tag| tag == "own shell" || tag == "clean shell"));
}

#[gpui::test]
fn the_shell_tag_gives_way_before_server_and_the_name_at_text_sizes_12_and_20(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    connect_to(
        &mut setup,
        SshProfile {
            shell: mimir_proto::ssh::SshShell::Own,
            ..mail_server()
        },
    );
    in_a_new_session(&mut setup);
    assert_eq!(isolated(&mut setup), [3]);

    for pixels in [12, 20] {
        let text = mimir_ui::theme::TextSize::from_pixels(pixels).expect("a step");
        setup
            .workspace
            .update_in(setup.cx, |workspace, window, cx| {
                workspace.set_text_size(text, window, cx)
            });
        // Room for every tag beside the name in a third of the window.
        setup.cx.simulate_resize(size(px(4000.), px(700.)));
        redraw(&mut setup);
        let wanted = header_words(&mut setup, 3);
        assert_eq!(
            wanted.first().map(String::as_str),
            Some(SERVER_TAG),
            "text size {pixels}"
        );
        assert_eq!(
            wanted.last().map(String::as_str),
            Some("own shell"),
            "text size {pixels}"
        );

        let mut server_alone = false;
        // Down to where the header of a third of the window still has room
        // for "Server" and "isolated", which never give way (its own test
        // goes narrower: `server_never_gives_way_in_a_narrow_header_...`).
        // Below this the header is narrower than both tags at this size
        // (at size 20 both take 196 pixels). Not down to 600 pixels, as
        // this test once went (docs/BLOCKED.md, "Kennzeichen, die nie
        // weichen, in einer schmalen Kopfzeile"): at 600 pixels a third of
        // the room beside the sidebar is about 110 pixels at size 20 and
        // 147 at size 12, and a header cannot be wider than its pane; the
        // two tags take 196 and 118 pixels. Mimir does not shorten a word
        // and keeps no least width of a pane. Since the sidebar at first
        // follows the text size (266 pixels at 20), the header at size 20
        // has 80 pixels less to share than before: 1120, not 1040.
        let lowest = if pixels > 14 { 1120 } else { 720 };
        for width in (lowest..=4000).rev().step_by(20) {
            setup.cx.simulate_resize(size(px(width as f32), px(700.)));
            redraw(&mut setup);
            // "isolated" as its sign where the header is very narrow (D9)
            // counts as the word.
            let shown: Vec<String> = header_words(&mut setup, 3)
                .into_iter()
                .map(|tag| {
                    if tag == "⊘" {
                        ISOLATED_TAG.to_owned()
                    } else {
                        tag
                    }
                })
                .collect();
            let at = format!("{width} px, text size {pixels}");
            // Whole tags from the front: the shell goes before "Server"
            // and every tag before it.
            assert!(wanted.starts_with(&shown), "{shown:?} at {at}");
            server_alone |= !shown.is_empty() && !shown.iter().any(|tag| tag == "own shell");
            // The header says "isolated" at every width, with the tag that
            // never gives way, right after "Server": as the word, or where
            // the name would have less than four cells as its sign with
            // the word on hover (owner's decision D9, docs/BLOCKED.md).
            assert!(
                matches!(shown.get(1).map(String::as_str), Some(ISOLATED_TAG | "⊘")),
                "{shown:?} at {at}"
            );
            // Drawn as counted, inside the header.
            let header = setup.header_bounds(3);
            const CHIPS: [&str; 6] = [
                "pane-tag-3-0",
                "pane-tag-3-1",
                "pane-tag-3-2",
                "pane-tag-3-3",
                "pane-tag-3-4",
                "pane-tag-3-5",
            ];
            for (place, chip) in CHIPS.into_iter().enumerate() {
                let drawn = setup.cx.debug_bounds(chip);
                assert_eq!(drawn.is_some(), place < shown.len(), "{chip} at {at}");
                if let Some(drawn) = drawn {
                    assert!(drawn.left() >= header.left() - px(0.5), "{chip} at {at}");
                    assert!(
                        drawn.right() <= header.right() + px(0.5),
                        "{chip} at {at}: {drawn:?} in {header:?}"
                    );
                }
            }
        }
        assert!(
            server_alone,
            "at some width \"Server\" stands and the shell has given way, text size {pixels}"
        );
    }
}

/// A pane that tests the login of the build box asks where its profile, whose
/// seal does not count, leads.
fn asks_about_its_way(setup: &mut Setup) {
    use mimir_proto::ssh::{KnownHostsCheck, UnconfirmedWay, WayHop};
    test_build_box(setup);
    setup.announce(3);
    setup.event(Event::PaneUnreached {
        pane: PaneId(3),
        failure: ConnectFailure::UnconfirmedWay {
            way: Box::new(UnconfirmedWay {
                host: WayHop {
                    user: "dev".to_owned(),
                    host: "10.6.6.6".to_owned(),
                    port: 22,
                },
                jumps: Vec::new(),
                why: mimir_proto::ProfileRestriction::VaultLocked,
                known_hosts: KnownHostsCheck::NotChecked,
                last: None,
                shell_settings: None,
                shell_diff: None,
            }),
        },
    });
    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Lost,
    });
    assert!(painted_at(setup, "way-question").is_some());
    assert!(painted_at(setup, "pane-unreached-3").is_none());
    setup.core.take();
}

/// The user's yes goes to the core for the pane that asked, of the same
/// kind (here a test), and that pane goes.
#[gpui::test]
fn a_yes_to_the_way_goes_to_the_core_for_the_pane_that_asked(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    asks_about_its_way(&mut setup);
    let_the_question_be_read(&mut setup);
    let connect = painted_at(&mut setup, "way-answer-connect").expect("the answer");
    setup.cx.simulate_click(connect.center(), Modifiers::none());
    setup.cx.run_until_parked();
    let asked = setup.core.take();
    assert!(
        asked.iter().any(|request| matches!(
            request,
            Request::ConnectUnconfirmed {
                pane: PaneId(3),
                test: true,
                ..
            }
        )),
        "{asked:?}"
    );
    assert!(
        asked.contains(&Request::ClosePane { pane: PaneId(3) }),
        "{asked:?}"
    );
}

/// "Cancel" connects nowhere and leaves the pane, with Mimir's line.
#[gpui::test]
fn cancel_at_the_question_about_the_way_connects_nowhere(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    asks_about_its_way(&mut setup);
    let cancel = painted_at(&mut setup, "way-answer-cancel").expect("the answer");
    setup.cx.simulate_click(cancel.center(), Modifiers::none());
    setup.cx.run_until_parked();
    let asked = setup.core.take();
    assert!(
        !asked
            .iter()
            .any(|request| matches!(request, Request::ConnectUnconfirmed { .. })),
        "{asked:?}"
    );
    assert!(painted_at(&mut setup, "pane-unreached-3").is_some());
}

#[gpui::test]
fn the_question_about_other_keys_is_answered_in_the_pane_and_the_test_names_the_key(
    cx: &mut TestAppContext,
) {
    let mut setup = open_two(cx);
    test_build_box(&mut setup);
    setup.announce(3);
    setup.event(Event::PaneUnreached {
        pane: PaneId(3),
        failure: ConnectFailure::OtherKeys {
            offered: vec!["/home/dev/.ssh/id_work".to_owned()],
            blocked: None,
            hops: Vec::new(),
        },
    });
    setup.event(Event::PaneExited {
        pane: PaneId(3),
        exit: Exit::Lost,
    });
    // The question stands in the pane instead of Mimir's line.
    assert!(painted_at(&mut setup, "keys-question").is_some());
    assert!(painted_at(&mut setup, "pane-unreached-3").is_none());
    let_the_question_be_read(&mut setup);
    setup.core.take();

    // "Always so", then "As OpenSSH is set up": kept with the profile,
    // and a new test logs in that way; the pane that asked goes.
    let always = painted_at(&mut setup, "keys-always").expect("always");
    setup.cx.simulate_click(always.center(), Modifiers::none());
    setup.cx.run_until_parked();
    let answer = painted_at(&mut setup, "keys-answer-as-configured").expect("the answer");
    setup.cx.simulate_click(answer.center(), Modifiers::none());
    setup.cx.run_until_parked();
    let asked = setup.core.take();
    assert!(
        asked.iter().any(|request| matches!(
            request,
            Request::SaveProfile { profile }
                if profile.id == build_box().id
                    && profile.other_keys == Some(OtherKeysAnswer::AsConfigured)
        )),
        "{asked:?}"
    );
    assert!(
        asked.iter().any(|request| matches!(
            request,
            Request::AnswerOtherKeys {
                pane: PaneId(3),
                answer: OtherKeysAnswer::AsConfigured,
                test: true,
                ..
            }
        )),
        "{asked:?}"
    );
    assert!(
        asked.contains(&Request::ClosePane { pane: PaneId(3) }),
        "{asked:?}"
    );

    // The new test pane logs in with another key: the pane and the test
    // say which, never that the chosen key was used.
    let pane = setup.core.panes_opened.get();
    setup.announce(pane);
    assert!(tests_connection(&mut setup, pane));
    let key = AcceptedKey::Key {
        fingerprint: "SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s".to_owned(),
        path: Some("/home/dev/.ssh/id_work".to_owned()),
        chosen: false,
    };
    setup.event(Event::PaneLoggedIn {
        pane: PaneId(pane),
        key: key.clone(),
    });
    let line = setup
        .workspace
        .read_with(setup.cx, |workspace, _| {
            workspace.logged_in_words(PaneId(pane))
        })
        .expect("the pane says which key");
    assert!(line.contains("/home/dev/.ssh/id_work"), "{line}");
    setup.event(Event::PaneExited {
        pane: PaneId(pane),
        exit: Exit::Code(0),
    });
    let said = notice_of(&mut setup).expect("the user is told");
    assert!(
        said.contains(&mimir_ui::connect_failure::accepted_words(&key, "en")),
        "{said}"
    );
}

// What an AI may do in each pane (docs/SPEC.md, "Was die KI in jedem Pane
// darf"), and how long the switch of a pane is kept (owner's decision D7).

fn pane_rows_of(setup: &mut Setup) -> Vec<(u64, mimir_ui::ai_page::PaneReach, bool)> {
    setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.ai_page().map_or_else(Vec::new, |page| {
            page.read(cx)
                .panes()
                .iter()
                .map(|row| (row.pane, row.reach, row.simple))
                .collect()
        })
    })
}

#[gpui::test]
fn the_page_about_ai_lists_the_panes_and_its_switches_do_what_the_keys_do(cx: &mut TestAppContext) {
    use mimir_core::access::{DeveloperMode, PaneSite};
    use mimir_ui::ai_page::PaneReach;
    let mut setup = open_two(cx);
    gate_says(&mut setup, &[2], DeveloperMode::default());
    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    // The page is long; the window is made tall enough for all of it.
    setup.cx.simulate_resize(gpui::size(px(1200.), px(14000.)));
    assert_eq!(
        pane_rows_of(&mut setup),
        [
            (1, PaneReach::Reached, false),
            (2, PaneReach::Reached, true)
        ]
    );
    let events = told(&mut setup);

    // The window isolates it itself and tells the gate; the row follows.
    press(&mut setup, "ai-pane-1-isolated");
    assert_eq!(isolated(&mut setup), [1]);
    assert_eq!(pane_rows_of(&mut setup)[0].1, PaneReach::Isolated);
    // The other switch only asks the gate, as the key does.
    press(&mut setup, "ai-pane-2-simple");
    assert_eq!(
        *events.borrow(),
        [
            WorkspaceEvent::Isolated {
                pane: PaneId(1),
                isolated: true,
            },
            simple_commands_asked(2, false, PaneSite::Local),
        ]
    );
    assert!(pane_rows_of(&mut setup)[1].2, "until the gate says it");
    gate_says(&mut setup, &[], DeveloperMode::default());
    assert!(!pane_rows_of(&mut setup)[1].2);

    // A pane that is gone is listed no longer.
    setup.event(Event::PaneClosed { pane: PaneId(1) });
    assert_eq!(pane_rows_of(&mut setup).len(), 1);
}

#[gpui::test]
fn a_locked_vault_is_said_where_simple_commands_would_be_switched_on(cx: &mut TestAppContext) {
    use mimir_ui::workspace::ToggleSimpleCommands;
    let mut setup = open_two(cx);
    let locked = mimir_ui::ai_page::AiState {
        seals: Some(mimir_core::seal::SealState::Locked),
        ..access_on()
    };
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_ai_state(locked, 1_766_160_000_000, cx)
    });
    let events = told(&mut setup);

    setup.cx.dispatch_action(ToggleSimpleCommands);

    assert_eq!(*events.borrow(), [], "the gate would refuse it");
    let said = setup
        .workspace
        .read_with(setup.cx, |workspace, _| {
            workspace.notice().map(str::to_owned)
        })
        .expect("the window says why");
    assert!(said.contains("vault"), "{said}");
}

// The highest level of a pane (docs/SPEC.md, "Höchste Stufe je Pane").

/// The owner tells the workspace the levels of panes as the gate says them,
/// with every level switched on.
fn gate_says_levels(
    setup: &mut Setup,
    levels: &[(u64, mimir_proto::control::Level)],
    seals: Option<mimir_core::seal::SealState>,
) {
    let state = mimir_ui::ai_page::AiState {
        levels: mimir_proto::control::Levels {
            read: true,
            navigate: true,
            write: true,
            run: true,
        },
        pane_levels: levels.iter().copied().collect(),
        seals,
        ..access_on()
    };
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_ai_state(state, 1_766_160_000_000, cx)
    });
    setup.cx.run_until_parked();
}

#[gpui::test]
fn a_pane_with_a_lower_level_is_marked_in_the_header_and_the_sidebar(cx: &mut TestAppContext) {
    use mimir_proto::control::Level;
    let mut setup = open_two(cx);
    // Wide enough for the tags of a header.
    setup.cx.simulate_resize(gpui::size(px(1800.), px(900.)));
    redraw(&mut setup);
    let before = row_tags(&mut setup, 2);

    gate_says_levels(&mut setup, &[(2, Level::Navigate)], None);

    let word = "AI up to 2 navigate".to_owned();
    assert_eq!(row_tags(&mut setup, 2)[0], word);
    assert_eq!(header_words(&mut setup, 2)[0], word);
    assert!(!row_tags(&mut setup, 1).contains(&word));

    // Behind "isolated", where no AI comes at all, a level says nothing.
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    assert_eq!(isolated(&mut setup), [2]);
    assert!(!row_tags(&mut setup, 2).contains(&word));
    assert!(!header_words(&mut setup, 2).contains(&word));
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    confirm_lift(&mut setup);

    // It goes when the gate takes the level away.
    gate_says_levels(&mut setup, &[], None);
    assert_eq!(row_tags(&mut setup, 2), before);
}

#[gpui::test]
fn a_level_chosen_on_the_page_is_the_gates_to_set_and_raising_one_needs_the_open_vault(
    cx: &mut TestAppContext,
) {
    use mimir_core::seal::SealState;
    use mimir_proto::control::Level;
    use mimir_ui::ai_page::AiPageEvent;
    let mut setup = open_two(cx);
    gate_says_levels(&mut setup, &[(2, Level::Navigate)], Some(SealState::Locked));
    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    setup.cx.simulate_resize(gpui::size(px(1200.), px(14000.)));
    let events = told(&mut setup);

    // Lowering never waits for the vault.
    press(&mut setup, "ai-pane-2-level-1");
    assert_eq!(
        *events.borrow(),
        [WorkspaceEvent::Ai(AiPageEvent::PaneLevelChosen(
            2,
            Level::Read
        ))]
    );
    // Raising does: the window says so and asks nothing.
    press(&mut setup, "ai-pane-2-level-3");
    assert_eq!(events.borrow().len(), 1, "the gate would refuse it");
    let said = setup
        .workspace
        .read_with(setup.cx, |workspace, _| {
            workspace.notice().map(str::to_owned)
        })
        .expect("the window says why");
    assert!(said.contains("vault"), "{said}");
}

/// The gate keeps the level of a pane by the name of its session: it is told
/// the name as soon as the window knows it, before it hears anything else of
/// the session.
#[gpui::test]
fn the_session_of_a_pane_is_named_before_the_host_is_asked_about_it(cx: &mut TestAppContext) {
    let mut setup = open_with_sessions(cx, &["pane-1"], false);
    setup.announce(1);
    let events = told(&mut setup);

    setup.cx.dispatch_action(SplitRight);
    setup.cx.run_until_parked();
    let pane = setup.core.panes_opened.get();
    setup.announce(pane);

    let named = events.borrow().iter().position(|event| {
        matches!(event, WorkspaceEvent::SessionNamed { pane: named, profile: None, .. }
            if named.0 == pane)
    });
    let shown = events
        .borrow()
        .iter()
        .position(|event| matches!(event, WorkspaceEvent::SessionShown { .. }));
    assert!(named.is_some() && named < shown, "{:?}", events.borrow());
}

#[gpui::test]
fn the_window_says_which_session_a_pane_shows_and_when_it_left_it(cx: &mut TestAppContext) {
    let mut setup = open_with_sessions(cx, &["pane-1"], false);
    setup.announce(1);
    let events = told(&mut setup);

    setup.cx.dispatch_action(SplitRight);
    setup.cx.run_until_parked();
    let pane = setup.core.panes_opened.get();
    setup.announce(pane);

    let shown: Vec<WorkspaceEvent> = events
        .borrow()
        .iter()
        .filter(|event| matches!(event, WorkspaceEvent::SessionShown { .. }))
        .cloned()
        .collect();
    let [WorkspaceEvent::SessionShown {
        pane: PaneId(told_pane),
        profile: None,
        session,
    }] = shown.as_slice()
    else {
        panic!("one session is told: {shown:?}");
    };
    assert_eq!(*told_pane, pane);
    assert_ne!(session, "pane-1");

    // The pane is closed for good: what was switched for it ends.
    setup.event(Event::PaneClosed { pane: PaneId(pane) });
    assert!(events.borrow().contains(&WorkspaceEvent::SessionLeft {
        pane: PaneId(pane),
        profile: None,
        session: session.clone(),
    }));
}

/// Seen in the built program on 23 December 2026, under an X server without
/// a window manager: no window is ever called the active one there, and the
/// question took no answer at all until its time was over. A key or a click
/// in the window shows that the user is there: the first starts the time,
/// and after it the question takes an answer.
#[gpui::test]
fn a_question_is_answered_where_no_window_is_ever_called_active(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let mut asked = ask_the_user(&mut setup, 1, Tool::SendEnter { pane: 1 });
    setup.cx.simulate_keystrokes("ctrl-shift-y");
    assert_eq!(answered(&mut asked), None, "the first try only starts it");
    setup
        .cx
        .executor()
        .advance_clock(mimir_ui::workspace::ANSWER_REST);
    setup.cx.run_until_parked();
    assert_eq!(answered(&mut asked), None, "nothing answers by itself");
    setup.cx.simulate_keystrokes("ctrl-shift-y");
    assert_eq!(answered(&mut asked), Some(true));
}
