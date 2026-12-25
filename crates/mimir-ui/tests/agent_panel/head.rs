//! The head of the panel: which agent, where, and what it does.

use super::*;

// The panel under simulated input.

#[gpui::test]
fn without_an_agent_the_panel_says_so_and_shows_nothing_else(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);

    assert!(shown(cx, "agent-panel"));
    assert!(shown(cx, "agent-panel-band"));
    assert!(shown(cx, "agent-panel-close"));
    assert!(shown(cx, "agent-panel-empty"));
    for part in [
        "agent-panel-state",
        "agent-panel-turns",
        "agent-panel-newer",
        "agent-panel-skipped",
    ] {
        assert!(!shown(cx, part), "{part}");
    }
    assert!(panel.read_with(cx, |panel, _| panel.content().is_none()));
    // The sentence says what would make the panel show something.
    let sentence = mimir_ui::text("agent_panel.no_agent", "en");
    assert!(sentence.contains("Claude Code"), "{sentence}");

    // With an agent the sentence is gone, and back again without it.
    show(&panel, cx, answer("An answer."));
    assert!(!shown(cx, "agent-panel-empty"));
    assert!(shown(cx, "agent-panel-turns"));
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.content().cloned()),
        Some(answer("An answer."))
    );

    panel.update(cx, |panel, cx| panel.set_content(None, cx));
    cx.run_until_parked();
    assert!(shown(cx, "agent-panel-empty"));
    assert!(!shown(cx, "agent-panel-turns"));
    assert!(!shown(cx, "agent-panel-state"));
}

#[gpui::test]
fn when_the_core_cannot_tell_what_runs_the_panel_says_so(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);

    // Not that no agent runs: that Mimir cannot tell.
    panel.update(cx, |panel, cx| panel.set_untold(true, cx));
    cx.run_until_parked();
    assert!(shown(cx, "agent-panel-untold"));
    assert!(!shown(cx, "agent-panel-empty"));
    assert!(!shown(cx, "agent-panel-state"));

    // An agent to show: the sentence is gone.
    show(&panel, cx, answer("An answer."));
    assert!(!shown(cx, "agent-panel-untold"));
    assert!(shown(cx, "agent-panel-turns"));

    // No agent, and the core could tell: the sentence for no agent.
    panel.update(cx, |panel, cx| {
        panel.set_untold(false, cx);
        panel.set_content(None, cx);
    });
    cx.run_until_parked();
    assert!(shown(cx, "agent-panel-empty"));
    assert!(!shown(cx, "agent-panel-untold"));

    for locale in ["de", "en"] {
        let text = mimir_ui::text("agent_panel.cannot_tell", locale);
        assert_ne!(text, "agent_panel.cannot_tell", "{locale}");
        assert_ne!(
            text,
            mimir_ui::text("agent_panel.no_agent", locale),
            "{locale}"
        );
    }
}

#[gpui::test]
fn the_band_says_which_agent_where_and_what_it_does(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(&panel, cx, answer("An answer."));

    let band = bounds(cx, "agent-panel-band");
    let whole = bounds(cx, "agent-panel");
    for part in [
        "agent-panel-agent",
        "agent-panel-close",
        "agent-panel-state",
        "agent-panel-place",
    ] {
        let place = bounds(cx, part);
        assert!(inside(place, band), "{part}: {place:?} in {band:?}");
    }
    // The band is at the top of the panel and as wide; the turns start
    // under it, so it is never scrolled away.
    assert!(near(band.top(), whole.top()));
    assert!(near(band.right(), whole.right()));
    assert!(bounds(cx, "agent-panel-turns").top() >= band.bottom() - px(0.5));
    // The way out is the last thing in the first row.
    let close = bounds(cx, "agent-panel-close");
    assert!(bounds(cx, "agent-panel-agent").right() <= close.left());
    // What it does stands under which agent it is.
    assert!(bounds(cx, "agent-panel-state").top() >= close.bottom() - px(0.5));
}

#[gpui::test]
fn only_an_agent_that_waits_lights_the_lamp(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);

    for (state, waits) in [
        (PanelState::Working, false),
        (PanelState::Waiting, true),
        (PanelState::Done, false),
        (PanelState::Unknown, false),
    ] {
        show(
            &panel,
            cx,
            PanelContent {
                state,
                ..answer("An answer.")
            },
        );
        assert!(shown(cx, "agent-panel-state"), "{state:?}");
        // The lit tile, and behind it the surface of that lamp across the
        // panel: nobody overlooks it, and nothing else has a colour.
        assert_eq!(lit(cx, WAITING), usize::from(waits), "{state:?}");
        assert_eq!(lit(cx, WAITING_SURFACE), usize::from(waits), "{state:?}");
        assert_eq!(lit(cx, FAILED), 0, "{state:?}");
    }
}

#[gpui::test]
fn the_strip_of_a_waiting_agent_reaches_across_the_panel(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(
        &panel,
        cx,
        PanelContent {
            state: PanelState::Waiting,
            ..answer("Shall I run the migration?")
        },
    );

    let strip = bounds(cx, "agent-panel-strip");
    let whole = bounds(cx, "agent-panel");
    assert!(strip.size.width >= whole.size.width - px(2.), "{strip:?}");
    assert!(inside(bounds(cx, "agent-panel-state"), strip));
}

#[gpui::test]
fn a_session_without_turns_says_what_will_stand_there(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(&panel, cx, session(Vec::new()));

    assert!(shown(cx, "agent-panel-no-turns"));
    assert!(shown(cx, "agent-panel-state"));
    assert!(!shown(cx, "agent-panel-empty"));
    assert!(!shown(cx, "agent-panel-turn-0"));
    assert!(!shown(cx, "agent-panel-newer"));

    show(&panel, cx, session(vec![user("Hello")]));
    assert!(!shown(cx, "agent-panel-no-turns"));
    assert!(shown(cx, "agent-panel-turn-0"));
}

#[gpui::test]
fn entries_that_could_not_be_read_are_counted_above_the_turns(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(&panel, cx, answer("An answer."));
    assert!(!shown(cx, "agent-panel-skipped"), "nothing is said at zero");

    show(
        &panel,
        cx,
        PanelContent {
            skipped: 3,
            ..answer("An answer.")
        },
    );
    let said = bounds(cx, "agent-panel-skipped");
    let turns = bounds(cx, "agent-panel-turns");
    // It says how complete the list is, so it stands with the list, above
    // it, and does not scroll away with it.
    assert!(said.top() >= bounds(cx, "agent-panel-band").bottom() - px(0.5));
    assert!(said.bottom() <= turns.top() + px(0.5));
}

// A manager: how many subagents it runs and what it waits for.

#[test]
fn what_the_agent_waits_for_comes_before_what_its_file_says() {
    let waits_for = |waits_for| Manager {
        subagents: 2,
        waits_for,
    };
    for file in [
        PanelState::Working,
        PanelState::Waiting,
        PanelState::Done,
        PanelState::Unknown,
    ] {
        // Nothing to wait for: the file says it.
        assert_eq!(shown_state(file, waits_for(None)), file);
        // A manager that waits for its subagents works, also after its
        // turn ended in the file.
        assert_eq!(
            shown_state(file, waits_for(Some(WaitsFor::Subagents))),
            PanelState::Working
        );
        // A permission or an input: it waits for the user.
        for asked in [WaitsFor::Permission, WaitsFor::Input] {
            assert_eq!(
                shown_state(file, waits_for(Some(asked))),
                PanelState::Waiting
            );
        }
    }
}

#[gpui::test]
fn the_head_says_how_many_subagents_run_and_what_the_agent_waits_for(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(
        &panel,
        cx,
        PanelContent {
            state: PanelState::Done,
            ..answer("I started three subagents.")
        },
    );
    // Nothing to say: no words.
    assert!(!shown(cx, "agent-panel-manager"));

    // Its turn is over, its subagents run: it works, and no lamp is lit.
    let manager = Manager {
        subagents: 3,
        waits_for: Some(WaitsFor::Subagents),
    };
    panel.update(cx, |panel, cx| panel.set_manager(manager, cx));
    cx.run_until_parked();
    assert_eq!(panel.read_with(cx, |panel, _| panel.manager()), manager);
    let strip = bounds(cx, "agent-panel-strip");
    assert!(inside(bounds(cx, "agent-panel-manager"), strip));
    assert!(shown(cx, "agent-panel-state"));
    assert_eq!(lit(cx, WAITING), 0);
    assert_eq!(lit(cx, WAITING_SURFACE), 0);
    assert_eq!(manager.words().as_deref(), Some("waits for 3 subagents"));

    // A subagent asks for a permission: the user is waited for.
    let asks = Manager {
        subagents: 3,
        waits_for: Some(WaitsFor::Permission),
    };
    panel.update(cx, |panel, cx| panel.set_manager(asks, cx));
    cx.run_until_parked();
    assert!(shown(cx, "agent-panel-manager"));
    assert_eq!(lit(cx, WAITING), 1);

    // Back to nothing: the words go.
    panel.update(cx, |panel, cx| panel.set_manager(Manager::default(), cx));
    cx.run_until_parked();
    assert!(!shown(cx, "agent-panel-manager"));
    assert_eq!(lit(cx, WAITING), 0);
}

/// The head takes what the hooks told of the agent before what its session
/// file says (docs/SPEC.md, "Manager mit Unteragenten", "Hooks über SSH"):
/// over SSH the file may say nothing known while the hooks say it waits.
#[gpui::test]
fn the_head_takes_the_state_the_hooks_told_before_that_of_the_file(cx: &mut TestAppContext) {
    let (panel, cx, _events) = open(cx);
    show(
        &panel,
        cx,
        PanelContent {
            state: PanelState::Unknown,
            ..answer("Which one do you mean?")
        },
    );
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.shown_state()),
        Some(PanelState::Unknown)
    );
    assert_eq!(lit(cx, WAITING), 0);

    // The hooks tell that it waits: the head says so, with the lamp.
    panel.update(cx, |panel, cx| {
        panel.set_told(Some(PanelState::Waiting), cx)
    });
    cx.run_until_parked();
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.shown_state()),
        Some(PanelState::Waiting)
    );
    assert_eq!(lit(cx, WAITING), 1);

    // Done by the hooks, while the file still says nothing known.
    panel.update(cx, |panel, cx| panel.set_told(Some(PanelState::Done), cx));
    cx.run_until_parked();
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.shown_state()),
        Some(PanelState::Done)
    );
    assert_eq!(lit(cx, WAITING), 0);

    // Nothing told any more: the file's state again.
    panel.update(cx, |panel, cx| panel.set_told(None, cx));
    cx.run_until_parked();
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.shown_state()),
        Some(PanelState::Unknown)
    );
}
