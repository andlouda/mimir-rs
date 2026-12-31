//! The workspace: the one question before a settings preset opens anything
//! (docs/SPEC.md, "Einstellungsvorlagen", "Anwenden"; `docs/VORLAGEN-BAUPLAN.md`,
//! V9). It names everything, takes a click and no key, waits for its rest, for
//! the last line to be seen and for the question of a client, and leaves the
//! rest to the gate by its ticket.
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

use mimir_core::access::{
    Allows, AnswerWay, Approval, AskedAbout, PresetNarrowed, PresetNext, PresetOpened,
    StandingList, Widening,
};
use mimir_core::presets::plan::Opening;
use mimir_core::presets::{BuiltIn, PresetId};
use mimir_ui::settings_page::PresetRequest;

/// What "Everyday" opens from "Production", with this many rules at rest.
fn everyday(rules: usize) -> PresetNarrowed {
    use mimir_proto::control::Level;
    let rule = |number| {
        let words = vec!["make".to_owned(), format!("target-{number}")];
        Approval::Rule(Allows::Command(words))
    };
    let list = StandingList::of((0..rules).map(rule).collect());
    PresetNarrowed {
        taken: Vec::new(),
        next: PresetNext::Ask(AskedAbout {
            id: PresetId::BuiltIn(BuiltIn::Everyday),
            opens: vec![Opening::StandingCounts, Opening::LevelOn(Level::Write)],
            widenings: vec![
                Widening::StandingCounts(list),
                Widening::LevelOn(Level::Write),
            ],
        }),
    }
}

fn ask_to_open(setup: &mut Setup, rules: usize) {
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.preset_narrowed(everyday(rules), cx)
    });
    setup.cx.run_until_parked();
}

fn stands(setup: &mut Setup) -> bool {
    setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.preset_question().is_some()
    })
}

fn rest(setup: &mut Setup) {
    setup.cx.update(|window, _| window.activate_window());
    setup.cx.run_until_parked();
    let rest = mimir_ui::workspace::ANSWER_REST;
    setup.cx.executor().advance_clock(rest);
    setup.cx.run_until_parked();
}

/// The tickets the window told its owner of: asked, confirmed, dropped.
fn tickets(events: &Rc<RefCell<Vec<WorkspaceEvent>>>) -> [Vec<u64>; 3] {
    let mut found = [Vec::new(), Vec::new(), Vec::new()];
    for event in events.borrow().iter() {
        match event {
            WorkspaceEvent::PresetAsked { ticket, .. } => found[0].push(*ticket),
            WorkspaceEvent::PresetConfirmed { ticket, way } => {
                assert_eq!(*way, AnswerWay::Click);
                found[1].push(*ticket);
            }
            WorkspaceEvent::WideningDropped { ticket } => found[2].push(*ticket),
            _ => {}
        }
    }
    found
}

/// Fails if a click on the heels of the one before confirms, or if a key does.
#[gpui::test]
fn the_yes_is_a_click_after_the_rest_and_never_a_key(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let events = told(&mut setup);
    ask_to_open(&mut setup, 2);
    // A line for each opening, the number of the approvals and each of them.
    for line in 0..5 {
        let name: &'static str = Box::leak(format!("preset-question-{line}").into_boxed_str());
        assert!(setup.cx.debug_bounds(name).is_some(), "{line}");
    }
    press(&mut setup, "preset-confirm");
    press(&mut setup, "preset-confirm");
    assert!(stands(&mut setup), "it has not stood");
    rest(&mut setup);
    setup.cx.simulate_keystrokes("ctrl-shift-y enter space");
    setup.cx.run_until_parked();
    assert!(stands(&mut setup), "no key answers it");
    assert_eq!(tickets(&events)[1], Vec::<u64>::new());

    press(&mut setup, "preset-confirm");
    assert!(!stands(&mut setup));
    let [asked, confirmed, dropped] = tickets(&events);
    assert_eq!(asked.len(), 1);
    assert_eq!(confirmed, asked);
    assert_eq!(dropped, Vec::<u64>::new());
}

/// The page "AI" said "Commands ask you" of every pane while the user let AI
/// clients work and commands ran there unasked (seen on 1 January 2027).
///
/// Fails if `pane_rows` does not hand on which panes are in auto mode, or
/// says so while the approvals rest or of a pane held to a lower level.
#[gpui::test]
fn a_pane_says_that_commands_run_unasked_while_ai_may_work(cx: &mut TestAppContext) {
    use mimir_proto::control::Level;
    let mut setup = open(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    let mut said = |auto_rests: bool, highest: Option<Level>| {
        let state = mimir_ui::ai_page::AiState {
            auto_mode: [1].into(),
            auto_rests,
            pane_levels: highest.map(|highest| (1, highest)).into_iter().collect(),
            ..access_on()
        };
        setup.workspace.update(setup.cx, |workspace, cx| {
            workspace.set_ai_state(state, 1_766_160_000_000, cx)
        });
        setup.cx.run_until_parked();
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            workspace.ai_page().expect("the page AI").read(cx).panes()[0].words()
        })
    };
    let text = |key: &str| mimir_ui::text(key, "en");
    assert_eq!(said(false, None), text("ai.pane_unasked"));
    assert_eq!(said(true, None), text("ai.pane_asks"));
    assert_eq!(said(false, Some(Level::Write)), text("ai.pane_level_write"));
}

/// The page "AI" said "Simple commands run unasked" from the switch of the
/// pane alone, while under "Production" every command asks.
///
/// Fails if `pane_rows` does not hand on that the approvals rest.
#[gpui::test]
fn a_pane_is_not_said_to_run_commands_unasked_while_the_approvals_rest(cx: &mut TestAppContext) {
    use mimir_core::access::DeveloperMode;
    use mimir_core::presets::plan::{Gives, HookEntry, Posture};
    use mimir_core::presets::Standing;
    let mut setup = open(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::AiRequested);
    let said = |setup: &mut Setup, standing: Option<Standing>| {
        let posture = Posture {
            levels: Some(BuiltIn::Everyday.preset().levels),
            standing,
            developer: Some(DeveloperMode::LEAST),
            hook_asks: true,
            hook_entry: HookEntry::Fits,
            record: mimir_proto::RecordLevel::Actions,
            vault_lock: None,
            gives: Gives::Possible,
        };
        let state = mimir_ui::ai_page::AiState {
            simple_commands_unasked: [1].into(),
            presets: Some(mimir_ui::preset_view::PresetsState {
                chosen: None,
                own: Vec::new(),
                posture,
                comes_back: StandingList::of(Vec::new()),
                unasked_on_hosts: 0,
            }),
            ..access_on()
        };
        setup.workspace.update(setup.cx, |workspace, cx| {
            workspace.set_ai_state(state, 1_766_160_000_000, cx)
        });
        setup.cx.run_until_parked();
        setup.workspace.read_with(setup.cx, |workspace, cx| {
            workspace.ai_page().expect("the page AI").read(cx).panes()[0].words()
        })
    };
    let unasked = mimir_ui::text("ai.pane_simple", "en");
    let asks = mimir_ui::text("ai.pane_asks", "en");
    assert_eq!(said(&mut setup, Some(Standing::Counts)), unasked);
    assert_eq!(said(&mut setup, Some(Standing::Held)), asks);
    // Nothing could be read since the start: level 1 at most, and it asks.
    assert_eq!(said(&mut setup, None), asks);

    // The owner has not said how the approvals stand: the strict words, not
    // a claim. Fails if `pane_rows` takes "not known" for "they count".
    assert_eq!(said(&mut setup, Some(Standing::Counts)), unasked);
    let not_known = mimir_ui::ai_page::AiState {
        simple_commands_unasked: [1].into(),
        presets: None,
        ..access_on()
    };
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.set_ai_state(not_known, 1_766_160_000_000, cx)
    });
    setup.cx.run_until_parked();
    let words = setup.workspace.read_with(setup.cx, |workspace, cx| {
        workspace.ai_page().expect("the page AI").read(cx).panes()[0].words()
    });
    assert_eq!(words, asks);
}

/// Fails if "leave it so" waits, or if the time passes for a yes.
#[gpui::test]
fn a_no_and_the_time_end_it_without_a_yes(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    let events = told(&mut setup);
    ask_to_open(&mut setup, 1);
    press(&mut setup, "preset-keep");
    assert!(!stands(&mut setup));
    ask_to_open(&mut setup, 1);
    setup
        .cx
        .executor()
        .advance_clock(std::time::Duration::from_secs(61));
    setup.cx.run_until_parked();
    assert!(!stands(&mut setup));
    let [asked, confirmed, dropped] = tickets(&events);
    assert_eq!(asked.len(), 2);
    assert_eq!(confirmed, Vec::<u64>::new());
    assert_eq!(dropped, asked);
}

/// A list longer than its room. Fails if the yes is offered before the last
/// line was in view.
#[gpui::test]
fn the_yes_comes_only_once_the_last_line_was_seen(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    setup.cx.simulate_resize(size(px(700.), px(400.)));
    setup.cx.run_until_parked();
    ask_to_open(&mut setup, 120);
    rest(&mut setup);
    assert!(setup.cx.debug_bounds("preset-confirm").is_none());
    assert!(setup.cx.debug_bounds("preset-keep").is_some());

    let list = setup
        .cx
        .debug_bounds("preset-question-list")
        .expect("a list");
    setup.cx.simulate_event(gpui::ScrollEvent {
        position: list.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-100_000.))),
        ..Default::default()
    });
    setup.cx.run_until_parked();
    assert!(setup.cx.debug_bounds("preset-confirm").is_some());
    press(&mut setup, "preset-confirm");
    assert!(stands(&mut setup), "it rests from then on");
    rest(&mut setup);
    press(&mut setup, "preset-confirm");
    assert!(!stands(&mut setup));
}

/// Fails if the yes is offered beside the question of a client.
#[gpui::test]
fn the_question_of_a_client_holds_the_yes_back(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    ask_to_open(&mut setup, 1);
    rest(&mut setup);
    let mut verdict = ask_the_user(&mut setup, 1, Tool::SendEnter { pane: 1 });
    let_the_question_be_read(&mut setup);
    assert!(setup.cx.debug_bounds("preset-confirm").is_none());
    setup.cx.simulate_keystrokes("ctrl-shift-y");
    setup.cx.run_until_parked();
    assert_eq!(
        answered(&mut verdict),
        None,
        "nor does a key answer that one"
    );
    press(&mut setup, "ai-question-refuse");
    press(&mut setup, "preset-confirm");
    assert!(stands(&mut setup), "it rests anew");
}

/// Never two bars. Fails if a yes to the older one can still come.
#[gpui::test]
fn another_bar_takes_its_place(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    let events = told(&mut setup);
    setup.cx.dispatch_action(ToggleIsolation);
    ask_to_open(&mut setup, 1);
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    assert!(!stands(&mut setup));
    assert!(setup.cx.debug_bounds("lift").is_some());
    ask_to_open(&mut setup, 1);
    assert!(setup.cx.debug_bounds("lift").is_none());
    assert!(stands(&mut setup));
    assert_eq!(tickets(&events)[2].len(), 2);
}

/// The page asks, the workspace passes it on, and what came of it is said on
/// the page, or as a notice where the user has left it.
#[gpui::test]
fn what_the_page_asks_reaches_the_owner_and_the_answer_the_user(cx: &mut TestAppContext) {
    let mut setup = open(cx);
    choose_in_sidebar(&mut setup, SidebarEvent::SettingsRequested);
    let events = told(&mut setup);
    let page = setup
        .workspace
        .read_with(setup.cx, |workspace, _| workspace.settings_page().cloned())
        .expect("the page is shown");
    let request = PresetRequest::Delete {
        id: "aa11aa11aa11aa11aa11aa11aa11aa11".to_owned(),
    };
    page.update(setup.cx, |_, cx| cx.emit(request.clone()));
    setup.cx.run_until_parked();
    assert!(events.borrow().contains(&WorkspaceEvent::Preset(request)));

    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.preset_opened(&PresetOpened::All, None, cx)
    });
    let said = page.read_with(setup.cx, |page, _| page.presets_said().to_vec());
    assert_eq!(said, [mimir_ui::text("preset.opened", "en")]);
}
