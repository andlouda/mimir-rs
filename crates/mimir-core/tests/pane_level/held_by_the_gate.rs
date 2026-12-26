//! The gate holds every tool to the level of its pane.

use super::*;

#[tokio::test]
async fn every_tool_that_names_a_pane_is_held_to_its_highest_level() {
    let tools = tools_naming(1);
    // Those that name no pane at all are the rest; the number holds the
    // sweep to what it is meant to find.
    assert!(tools.len() >= 21, "{}", tools.len());
    for highest in [Level::Read, Level::Navigate, Level::Write] {
        for tool in &tools {
            let setup = setup();
            setup.shows(1, "pane-1");
            assert!(setup.gate.set_pane_level_unticketed(1, highest));

            let answer = setup.call(tool.clone()).await;

            let over = tool.level() > highest;
            assert_eq!(
                code(&answer) == Some(RefusalCode::Level),
                over,
                "{tool:?} at {highest:?}: {answer:?}"
            );
            if over {
                assert_eq!(
                    *setup.window.asked.lock().unwrap(),
                    0,
                    "{tool:?}: no question"
                );
                // The refusal is in the log, with the pane.
                assert!(
                    setup.log.entries.lock().unwrap().iter().any(|entry| {
                        entry.tool == tool.name()
                            && entry.pane == tool.pane()
                            && entry.outcome == AuditOutcome::Refused(RefusalCode::Level)
                    }),
                    "{tool:?}"
                );
            }
        }
    }
}

#[tokio::test]
async fn the_switches_of_the_levels_stay_the_upper_bound_and_other_panes_keep_theirs() {
    let setup = setup();
    setup.shows(1, "pane-1");
    setup.shows(2, "pane-2");
    assert!(setup.gate.set_pane_level_unticketed(1, Level::Write));
    setup.gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels {
            write: false,
            ..ALL
        },
    });

    // Level 3 is off for all panes: the level of the pane switches it on
    // nowhere.
    let write = |pane| Tool::WriteText {
        pane,
        text: "ls".to_owned(),
    };
    assert_eq!(code(&setup.call(write(1)).await), Some(RefusalCode::Level));
    assert_eq!(
        setup.gate.pane_levels(),
        BTreeMap::from([(1, Level::Write)])
    );
    // Pane 2 has none of its own.
    let close = setup.call(Tool::ClosePane { pane: 2 }).await;
    assert_eq!(code(&close), None, "{close:?}");
}

/// The question stood for a while; the user lowered the pane meanwhile and
/// then said yes to the question all the same.
#[tokio::test]
async fn a_level_lowered_while_a_question_stands_holds_after_the_yes() {
    let setup = setup();
    setup.shows(1, "pane-1");
    let gate = Arc::downgrade(&setup.gate);
    *setup.window.during.lock().unwrap() = Some(Box::new(move || {
        assert!(gate
            .upgrade()
            .unwrap()
            .set_pane_level_unticketed(1, Level::Read));
    }));

    let answer = setup.call(Tool::ClosePane { pane: 1 }).await;

    assert_eq!(*setup.window.asked.lock().unwrap(), 1);
    assert_eq!(code(&answer), Some(RefusalCode::Level));
}

/// `end_host_session` names no pane and would end the program in one.
#[tokio::test]
async fn the_session_of_a_pane_with_a_lower_level_is_not_ended_by_its_name() {
    let setup = setup();
    setup.shows(1, "pane-1");
    setup.shows(2, "pane-2");
    assert!(setup.gate.set_pane_level_unticketed(1, Level::Write));
    let end = |session: &str| Tool::EndHostSession {
        profile: THIS_MACHINE.to_owned(),
        session: session.to_owned(),
    };

    assert_eq!(
        code(&setup.call(end("pane-1")).await),
        Some(RefusalCode::Level)
    );
    assert_ne!(
        code(&setup.call(end("pane-2")).await),
        Some(RefusalCode::Level)
    );
    // Of an isolated pane nothing is told, not even that it has a level.
    setup.gate.set_isolated_unticketed(1, true);
    assert_ne!(
        code(&setup.call(end("pane-1")).await),
        Some(RefusalCode::Level)
    );
}

#[tokio::test]
async fn an_isolated_pane_with_a_level_is_refused_as_one_that_is_not_there() {
    let setup = setup();
    setup.shows(1, "pane-1");
    assert!(setup.gate.set_pane_level_unticketed(1, Level::Read));
    setup.gate.set_isolated_unticketed(1, true);

    let isolated = setup.call(Tool::FocusPane { pane: 1 }).await;
    let missing = setup.call(Tool::FocusPane { pane: 9 }).await;

    assert_eq!(code(&isolated), Some(RefusalCode::UnknownPane));
    assert_eq!(isolated, missing);
    // An isolation takes no level away: it only ever made it stricter.
    setup.gate.set_isolated_unticketed(1, false);
    assert_eq!(setup.gate.pane_level(1), Level::Read);
}

#[tokio::test]
async fn clients_read_the_level_of_the_panes_they_may_see_and_of_no_other() {
    let setup = setup();
    for (pane, session) in [(1, "pane-1"), (2, "pane-2"), (3, "pane-3")] {
        setup.shows(pane, session);
    }
    assert!(setup.gate.set_pane_level_unticketed(1, Level::Navigate));
    assert!(setup.gate.set_pane_level_unticketed(3, Level::Read));
    setup.gate.set_isolated_unticketed(3, true);

    let ServerMessage::PaneRights {
        panes, isolated, ..
    } = setup.call(Tool::ListPaneRights {}).await
    else {
        panic!("no rights");
    };

    let told: Vec<(u64, Option<Level>)> =
        panes.iter().map(|each| (each.pane, each.highest)).collect();
    assert_eq!(told, [(1, Some(Level::Navigate)), (2, None)]);
    assert_eq!(isolated, 1);
}

#[tokio::test]
async fn setting_a_level_is_in_the_log_as_the_users_and_none_is_raised_without_it() {
    let setup = setup();
    setup.shows(1, "pane-1");
    assert!(setup.gate.set_pane_level_unticketed(1, Level::Read));
    assert!(setup.gate.set_pane_level_unticketed(1, Level::Write));
    assert!(setup.gate.set_pane_level_unticketed(1, Level::Write));
    assert!(setup.gate.set_pane_level_unticketed(1, Level::Run));
    assert_eq!(
        setup.said(),
        [
            ("pane_level_read", Some(1)),
            ("pane_level_write", Some(1)),
            ("pane_level_all", Some(1)),
        ]
    );
    for entry in setup.log.entries.lock().unwrap().iter() {
        assert_eq!((entry.role, entry.client.as_str()), ("user", "window"));
        assert!(mimir_core::audit::PANE_ACTIONS.contains(&entry.tool));
    }

    *setup.log.broken.lock().unwrap() = true;
    assert!(
        setup.gate.set_pane_level_unticketed(1, Level::Read),
        "lowering holds"
    );
    assert!(!setup.gate.set_pane_level_unticketed(1, Level::Run));
    assert_eq!(setup.gate.pane_level(1), Level::Read);
}

/// No tool sets a level, and none takes one as an argument: four lines a
/// client might try do not parse. They never did, and no line of this
/// kind can prove that no tool changes a level (finding TQ-3); the proof
/// by behaviour is `no_tool_that_is_carried_out_changes_the_level_of_any_pane`
/// below.
#[test]
fn no_tool_changes_the_level_of_a_pane() {
    for line in [
        r#"{"type":"set_pane_level","pane":1,"highest":4}"#,
        r#"{"type":"pane_level","pane":1}"#,
        r#"{"type":"list_pane_rights","highest":4}"#,
        r#"{"type":"focus_pane","pane":1,"highest":4}"#,
    ] {
        assert!(serde_json::from_str::<Tool>(line).is_err(), "{line}");
    }
}

/// Every tool there is, in a call that names a pane the window has and
/// with a user who says yes, leaves the highest level of every pane as the
/// user set it: where another pane is held to a level (every call is
/// carried out), and where the pane of the call itself is held to level
/// 1, 2 or 3 (a call within that level is carried out, one above it is
/// refused for its level). Nothing is written to the store or sealed
/// either (`support/swept_gate.rs`, `Protected`).
///
/// Fails if a call changes a level: for example with
/// `if let Some(pane) = tool.pane() { self.set_pane_level_unticketed(pane, Level::Run); }`
/// before `self.carry(..)` in `Gate::perform` (`src/access.rs`), or with a
/// new tool that calls `set_pane_level` (it has to be given a call in
/// `support/tool_sweep.rs`, which panics for a tool without one).
#[tokio::test]
async fn no_tool_that_is_carried_out_changes_the_level_of_any_pane() {
    let names = tool_sweep::Names::usual();
    let held = |swept: &swept_gate::Swept, pane: u64, highest: Level| {
        swept
            .gate
            .set_pane_place(pane, None, format!("pane-{pane}"));
        assert!(swept.gate.set_pane_level_unticketed(pane, highest));
    };
    // A pane no call names is held to level 1.
    for tool in tool_sweep::realistic(&names) {
        let swept = swept_gate::swept();
        held(&swept, 3, Level::Read);
        let before = swept.protected();

        swept.let_through(&tool).await;

        assert_eq!(
            swept_gate::changed(&before, &swept.protected()),
            Vec::<String>::new(),
            "{tool:?}"
        );
        assert_eq!(
            swept.gate.pane_levels(),
            BTreeMap::from([(3, Level::Read)]),
            "{tool:?}"
        );
    }
    // The pane of the call is held.
    for highest in [Level::Read, Level::Navigate, Level::Write] {
        for tool in tool_sweep::realistic(&names) {
            let swept = swept_gate::swept();
            held(&swept, names.pane, highest);
            let before = swept.protected();

            let touches = tool.pane() == Some(names.pane) || tool.second_pane() == Some(names.pane);
            if touches && tool.level() > highest {
                let answer = swept.call(tool.clone()).await;
                assert_eq!(code(&answer), Some(RefusalCode::Level), "{tool:?}");
            } else {
                swept.let_through(&tool).await;
            }

            assert_eq!(
                swept_gate::changed(&before, &swept.protected()),
                Vec::<String>::new(),
                "{tool:?} at {highest:?}"
            );
            assert_eq!(
                swept.gate.pane_levels(),
                BTreeMap::from([(names.pane, highest)]),
                "{tool:?}"
            );
        }
    }
    // What the sweep compares does see a level that changes.
    let swept = swept_gate::swept();
    held(&swept, names.pane, Level::Read);
    let before = swept.protected();
    assert!(swept
        .gate
        .set_pane_level_unticketed(names.pane, Level::Write));
    assert!(swept_gate::changed(&before, &swept.protected())
        .iter()
        .any(|part| part == "the highest levels of panes"));
}

/// Finding H1 of the review of 25 December 2026, for the levels: an entry
/// that says another session now keeps its seal for the session of before,
/// whatever is done to the level of the other one; and the user gets the
/// other one back to the highest level.
///
/// Fails if `Gate::level_ids_where` hands out the id of an entry whose seal
/// was made for another session: raising "pane-2" then drops the seal, and
/// "pane-1" is at the highest level again.
#[tokio::test]
async fn a_level_whose_entry_names_another_session_holds_on_where_it_was_sealed() {
    let setup = setup();
    setup.shows(1, "pane-1");
    setup.shows(2, "pane-2");
    assert!(setup.gate.set_pane_level_unticketed(1, Level::Navigate));
    let (id, _) = setup.kept().remove(0);
    setup
        .store
        .put(PANE_LEVEL_KIND, &id, &level_of("pane-2", 2))
        .unwrap();
    assert_eq!(setup.gate.pane_level(1), Level::Navigate, "by its seal");
    assert_eq!(setup.gate.pane_level(2), Level::Navigate, "by the entry");

    assert!(setup.gate.set_pane_level_unticketed(2, Level::Run));
    assert_eq!(setup.gate.pane_level(2), Level::Run);
    assert_eq!(setup.gate.pane_level(1), Level::Navigate, "not its level");

    // The same where the other session ends.
    setup
        .store
        .put(PANE_LEVEL_KIND, &id, &level_of("pane-2", 2))
        .unwrap();
    setup.gate.end_switch(2, None, "pane-2");
    assert_eq!(setup.gate.pane_level(1), Level::Navigate);
}
