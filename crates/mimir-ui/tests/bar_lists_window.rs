//! The user's own bar lists in the window (`docs/SPEC.md`, "Was der prüfende
//! Hook auf einem Host tut"): the page "Hooks" makes and changes them, a
//! profile on the page "SSH" names one, and no tool does either.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{px, size, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext};
use mimir_core::access::{BarStanding, ListedBar, LocalHookMode};
use mimir_core::audit::AuditLog;
use mimir_core::bar_sets::{destructive, LocalMode};
use mimir_core::claude_hooks;
use mimir_proto::ssh::{HookMode, SshProfile, SshPurpose};
use mimir_ui::hooks_page::{self, BarChange, BarsView, HooksPage, HooksPageEvent, HooksSetup};
use mimir_ui::ssh_page::{self, Offered, SshPage};
use mimir_ui::triggers::{self, Parity, Reason};

type Events = Rc<RefCell<Vec<HooksPageEvent>>>;

const LIST: &str = "aa11aa11aa11aa11aa11aa11aa11aa11";

fn rule(text: &str) -> Vec<String> {
    text.split(' ').map(str::to_owned).collect()
}

fn mine(standing: BarStanding) -> ListedBar {
    ListedBar {
        id: LIST.to_owned(),
        name: "Mine".to_owned(),
        rules: destructive(),
        standing,
    }
}

fn view(standing: BarStanding, waits: bool) -> BarsView {
    BarsView {
        known: true,
        waits,
        lists: vec![mine(standing)],
        ..BarsView::default()
    }
}

fn bounds_if_any(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    // `debug_bounds` wants a name that lives as long as the program.
    let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(selector)
}

fn shown(cx: &mut VisualTestContext, selector: &str) -> bool {
    bounds_if_any(cx, selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let middle = bounds_if_any(cx, selector)
        .unwrap_or_else(|| panic!("the page shows no {selector}"))
        .center();
    cx.simulate_click(middle, Modifiers::none());
}

fn open(
    cx: &mut TestAppContext,
    width: f32,
) -> (Entity<HooksPage>, &mut VisualTestContext, Events) {
    cx.update(hooks_page::init);
    let (page, cx) = cx.add_window_view(|_window, cx| HooksPage::new(HooksSetup::default(), cx));
    cx.simulate_resize(size(px(width), px(6000.)));
    let events = Events::default();
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&page, move |_, event: &HooksPageEvent, _| {
            events.borrow_mut().push(event.clone())
        })
        .detach();
    });
    cx.run_until_parked();
    (page, cx, events)
}

fn show(page: &Entity<HooksPage>, cx: &mut VisualTestContext, view: BarsView) {
    page.update(cx, |page, cx| page.set_bars(view, cx));
    cx.run_until_parked();
}

fn changes(events: &Events) -> Vec<BarChange> {
    let events = events.borrow();
    let changes = events.iter().filter_map(|event| match event {
        HooksPageEvent::Bars(change) => Some(change.clone()),
        _ => None,
    });
    changes.collect()
}

/// Fails if a click on a rule, or on "Delete list", takes it away before the
/// user answered the question that names it.
#[gpui::test]
fn taking_something_out_is_asked_and_putting_something_in_is_not(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, 1920.);
    assert!(!shown(cx, "hooks-bars"), "nothing without a gate");
    show(&page, cx, view(BarStanding::Stands, false));
    assert!(shown(cx, "hooks-bar-mimir"));
    assert!(!shown(cx, "hooks-bar-rule-0"), "closed until it is opened");
    click(cx, "hooks-bar-0-open");
    click(cx, "hooks-bar-rule-0");
    assert_eq!(changes(&events), []);
    click(cx, "hooks-bar-no");
    assert!(!shown(cx, "hooks-bar-asks"));
    click(cx, "hooks-bar-rule-0");
    click(cx, "hooks-bar-yes");
    let list = LIST.to_owned();
    let taken = BarChange::RuleRemoved {
        list: list.clone(),
        rule: destructive().remove(0),
    };
    assert_eq!(changes(&events), std::slice::from_ref(&taken));
    click(cx, "hooks-field-bar-rule");
    cx.simulate_input("make  clean");
    click(cx, "hooks-bar-rule-add");
    let put = BarChange::RuleAdded {
        list: list.clone(),
        rule: rule("make clean"),
    };
    assert_eq!(changes(&events), [taken.clone(), put.clone()]);
    click(cx, "hooks-bar-remove");
    assert_eq!(changes(&events).len(), 2);
    click(cx, "hooks-bar-yes");
    assert_eq!(changes(&events), [taken, put, BarChange::ListRemoved(list)]);
}

/// Findings M1.1 and M1.2 of the review of the fixes of 25 December 2026: the
/// thread that writes is busy, so the page shows what was before. A rule taken
/// out and put in again, and "only bar" followed by asking, both reach the
/// gate as they were clicked.
///
/// Fails if the page leaves out what it shows as so already.
#[gpui::test]
fn a_later_no_is_sent_whatever_the_page_still_shows(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, 1920.);
    show(&page, cx, view(BarStanding::Stands, false));
    let first = destructive().remove(0);
    click(cx, "hooks-bar-0-open");
    click(cx, "hooks-bar-rule-0");
    click(cx, "hooks-bar-yes");
    click(cx, "hooks-field-bar-rule");
    cx.simulate_input(&first.join(" "));
    click(cx, "hooks-bar-rule-add");
    let list = LIST.to_owned();
    let (taken, put) = (first.clone(), first);
    let expected = [
        BarChange::RuleRemoved {
            list: list.clone(),
            rule: taken,
        },
        BarChange::RuleAdded { list, rule: put },
    ];
    assert_eq!(changes(&events), expected);
    events.borrow_mut().clear();
    click(cx, "hooks-local-bar-mimir");
    click(cx, "hooks-local-asks");
    let expected = [BarChange::LocalOnlyBar(None), BarChange::LocalAsks];
    assert_eq!(changes(&events), expected);
}

/// Fails if a line that is no rule is sent, or if a name makes no list.
#[gpui::test]
fn a_line_that_is_no_rule_is_said_and_a_name_makes_a_list(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, 1920.);
    show(&page, cx, view(BarStanding::Stands, false));
    click(cx, "hooks-bar-0-open");
    click(cx, "hooks-field-bar-rule");
    cx.simulate_input("rm; ls");
    cx.simulate_keystrokes("enter");
    assert!(shown(cx, "hooks-bar-no-rule"));
    assert_eq!(changes(&events), []);
    click(cx, "hooks-field-bar-new");
    cx.simulate_input("Night");
    cx.simulate_keystrokes("enter");
    assert_eq!(changes(&events), [BarChange::ListAdded("Night".to_owned())]);
}

/// Fails if the page offers to take something out while the vault is locked
/// or before the list was confirmed.
#[gpui::test]
fn nothing_is_offered_that_the_gate_would_refuse(cx: &mut TestAppContext) {
    let (page, cx, _events) = open(cx, 1920.);
    show(&page, cx, view(BarStanding::Untold, true));
    click(cx, "hooks-bar-0-open");
    for gone in ["hooks-bar-rule-0", "hooks-bar-rename", "hooks-bar-remove"] {
        assert!(!shown(cx, gone), "{gone}");
    }
    assert!(shown(cx, "hooks-bar-rule-add"));
    show(&page, cx, view(BarStanding::Waits, false));
    assert!(shown(cx, "hooks-bar-0-waits"));
    // Deleting it needs the seal like taking a rule out (finding M2 of the
    // review of 25 December 2026; this asked for the control before).
    assert!(!shown(cx, "hooks-bar-rule-0") && !shown(cx, "hooks-bar-remove"));
}

/// Finding M2.1 of the review of the fixes of 25 December 2026: a sealed entry
/// that is no list can be deleted here, after the question, and nothing else.
///
/// Fails if `BarsPart::goes` asks for a list that stands.
#[gpui::test]
fn a_list_of_no_use_can_be_deleted(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, 1920.);
    show(&page, cx, view(BarStanding::Unusable, false));
    click(cx, "hooks-bar-0-open");
    assert!(!shown(cx, "hooks-bar-rule-0") && !shown(cx, "hooks-bar-rename"));
    click(cx, "hooks-bar-remove");
    click(cx, "hooks-bar-yes");
    let gone = BarChange::ListRemoved(LIST.to_owned());
    assert_eq!(changes(&events), [gone]);
}

/// Fails if the mode of this machine cannot be chosen, is chosen while the
/// vault is locked, or if the page shows one that does not count as one that
/// holds.
#[gpui::test]
fn the_hook_of_this_machine_is_set_to_only_bar_and_back(cx: &mut TestAppContext) {
    let (page, cx, events) = open(cx, 1920.);
    let mut state = view(BarStanding::Stands, false);
    show(&page, cx, state.clone());
    // Sent although it asks already (finding M1.2; this wanted no event before):
    // the page cannot know what still waits for its turn.
    click(cx, "hooks-local-asks");
    assert_eq!(changes(&events), [BarChange::LocalAsks]);
    events.borrow_mut().clear();
    click(cx, "hooks-local-bar-mimir");
    click(cx, "hooks-local-bar-0");
    let list = Some(LIST.to_owned());
    let chosen = [
        BarChange::LocalOnlyBar(None),
        BarChange::LocalOnlyBar(list.clone()),
    ];
    assert_eq!(changes(&events), chosen);
    assert!(!shown(cx, "hooks-local-bypass"));
    state.local = LocalHookMode {
        says: Some(LocalMode {
            hooks_mode: HookMode::OnlyBar,
            bar_set: list,
        }),
        counts: true,
        bar: destructive(),
    };
    state.local_bypassing = 1;
    show(&page, cx, state.clone());
    assert!(shown(cx, "hooks-local-bypass"));
    // Without its seal it does not hold: nothing to warn of.
    state.local.counts = false;
    show(&page, cx, state.clone());
    assert!(!shown(cx, "hooks-local-bypass"));
    state.waits = true;
    show(&page, cx, state);
    assert!(!shown(cx, "hooks-local-bar-mimir"));
    click(cx, "hooks-local-asks");
    assert_eq!(changes(&events).last(), Some(&BarChange::LocalAsks));
}

/// Fails if the page writes the entry of a file without the list that holds,
/// or does not say that an entry is for another mode.
#[gpui::test]
fn the_entry_of_a_file_is_the_one_of_the_mode_that_holds(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("settings.json");
    let program = home.path().join("mimir-hook");
    let asks = claude_hooks::check_command(&program);
    let hooks = claude_hooks::add_checking(&serde_json::Value::Null, &asks).unwrap();
    let text = serde_json::json!({ "hooks": hooks }).to_string();
    std::fs::write(&file, text).unwrap();
    let log = AuditLog::open(&home.path().join("log")).unwrap();
    let setup = HooksSetup {
        user_file: Some(file.clone()),
        hook_program: Some(program.clone()),
        audit: Some(Arc::new(log)),
        ..HooksSetup::default()
    };
    cx.update(hooks_page::init);
    let (page, cx) = cx.add_window_view(|_window, cx| HooksPage::new(setup, cx));
    cx.simulate_resize(size(px(1920.), px(6000.)));
    let mut state = view(BarStanding::Stands, false);
    show(&page, cx, state.clone());
    let which = claude_hooks::Which::User;
    page.read_with(cx, |page, _| {
        assert!(page.checking_on(which) && !page.checking_differs(which));
    });
    state.local = LocalHookMode {
        says: Some(LocalMode {
            hooks_mode: HookMode::OnlyBar,
            bar_set: None,
        }),
        counts: true,
        bar: destructive(),
    };
    show(&page, cx, state.clone());
    assert!(shown(cx, "hooks-user-checking-differs"));
    page.read_with(cx, |page, _| {
        assert!(!page.checking_on(which));
        // The entry that is there runs, so checking is not said to be off.
        // Fails if the row goes by `checking_on` alone.
        let (mark, said) = page.checking_text(which);
        assert_eq!(said, mimir_ui::text("hooks.checking_old_entry", "en"));
        assert_ne!(mark, hooks_page::ON_MARK);
        let bars = claude_hooks::check_command_with(&program, Some(&destructive()));
        assert_eq!(page.check_command(), bars);
        assert!(page.check_command().is_some());
    });
    // More rules than an entry holds (finding H2): nothing is written that
    // names fewer, and the entry that is there can still be taken out. Fails
    // if `check_command_with` shortens the list.
    let mut long = state.clone();
    for number in 0..20 {
        long.local.bar.push(vec![format!("tool{number}")]);
    }
    show(&page, cx, long);
    page.read_with(cx, |page, _| {
        assert_eq!(page.check_command(), None);
        assert!(page.checking_differs(which));
    });
    // And by the control of the page (finding H2.1). Fails if it only ever
    // asks for a setup that is refused.
    let entry = std::fs::read(&file).unwrap();
    assert!(shown(cx, "hooks-user-checking-only-goes"));
    click(cx, "hooks-user-checking");
    let left = std::fs::read_to_string(&file).unwrap();
    assert!(!left.contains("mimir-hook"), "{left}");
    assert!(!shown(cx, "hooks-user-checking-only-goes"));
    let (_, said) = page.read_with(cx, |page, _| page.checking_text(which));
    assert_eq!(said, mimir_ui::text("hooks.checking_off", "en"));
    // Back, for what follows.
    std::fs::write(&file, entry).unwrap();
    click(cx, "hooks-again");
    // Locked: the hook asks, and the mode comes back with the vault.
    state.local.counts = false;
    state.waits = true;
    show(&page, cx, state);
    assert!(!shown(cx, "hooks-user-checking-differs"));
}

/// Fails if the open list runs out of a narrow window.
#[gpui::test]
fn the_open_list_fits_a_narrow_window(cx: &mut TestAppContext) {
    const ROOM: f32 = 454.;
    let (page, cx, _events) = open(cx, ROOM);
    show(&page, cx, view(BarStanding::Stands, false));
    click(cx, "hooks-bar-0-open");
    for index in 0..destructive().len() {
        let selector = format!("hooks-bar-rule-{index}");
        let bounds = bounds_if_any(cx, &selector).expect("a rule");
        assert!(bounds.right() <= px(ROOM), "{selector}: {bounds:?}");
    }
    // A field there is wide enough to write in, whatever stands beside it.
    for selector in ["hooks-field-bar-new", "hooks-field-bar-rule"] {
        let bounds = bounds_if_any(cx, selector).expect("a field");
        assert!(bounds.size.width >= px(180.), "{selector}: {bounds:?}");
        assert!(bounds.right() <= px(ROOM), "{selector}: {bounds:?}");
    }
    for selector in ["hooks-bar-rule-add", "hooks-bar-add", "hooks-bar-says"] {
        let bounds = bounds_if_any(cx, selector).expect("shown");
        assert!(bounds.right() <= px(ROOM), "{selector}: {bounds:?}");
    }
}

/// Fails if the profile cannot name a list of the user's, or go back to the
/// one of Mimir.
#[gpui::test]
fn a_profile_that_only_bars_names_a_list_of_the_users(cx: &mut TestAppContext) {
    cx.update(ssh_page::init);
    let (page, cx) = cx.add_window_view(|_window, cx| SshPage::new(cx));
    cx.simulate_resize(size(px(1600.), px(6000.)));
    let profile = SshProfile {
        id: "p-vm".into(),
        name: "vm".into(),
        host: "10.0.0.5".into(),
        user: "dev".into(),
        purpose: Some(SshPurpose::AgentHost),
        hooks: true,
        hooks_check: true,
        hooks_mode: HookMode::OnlyBar,
        ..SshProfile::default()
    };
    page.update(cx, |page, cx| {
        page.set_profiles(vec![profile], Vec::new(), cx)
    });
    cx.update(|window, cx| page.update(cx, |page, cx| page.edit_profile("p-vm", window, cx)));
    cx.run_until_parked();
    let named = |cx: &mut VisualTestContext| {
        page.read_with(cx, |page, cx| page.draft(cx))
            .expect("the editor is open")
            .bar_set
    };
    assert!(shown(cx, "ssh-bar-make") && !shown(cx, "ssh-bar-mimir"));
    let offered = Offered {
        bars: vec![mine(BarStanding::Stands)],
        ..Offered::default()
    };
    page.update(cx, |page, cx| page.set_offered(offered, cx));
    cx.run_until_parked();
    click(cx, "ssh-bar-0");
    assert_eq!(named(cx).as_deref(), Some(LIST));
    // Gone meanwhile: said, and still to be changed.
    page.update(cx, |page, cx| page.set_offered(Offered::default(), cx));
    cx.run_until_parked();
    assert!(shown(cx, "ssh-bar-gone"));
    click(cx, "ssh-bar-mimir");
    assert_eq!(named(cx), None);
}

/// Finding H4.2 of the review of the fixes of 25 December 2026: a list nobody
/// sealed is not offered to a profile; one the profile names already stays to
/// be seen and taken off.
///
/// Fails if `bar_choice_blocks` offers every list there is.
#[gpui::test]
fn a_profile_is_not_offered_a_list_nobody_sealed(cx: &mut TestAppContext) {
    offers_a_waiting_list_only_where_it_is_named(cx, None);
}

#[gpui::test]
fn a_profile_that_names_a_list_nobody_sealed_shows_it(cx: &mut TestAppContext) {
    offers_a_waiting_list_only_where_it_is_named(cx, Some(LIST.to_owned()));
}

fn offers_a_waiting_list_only_where_it_is_named(cx: &mut TestAppContext, named: Option<String>) {
    cx.update(ssh_page::init);
    let (page, cx) = cx.add_window_view(|_window, cx| SshPage::new(cx));
    cx.simulate_resize(size(px(1600.), px(6000.)));
    let profile = SshProfile {
        id: "p-vm".into(),
        name: "vm".into(),
        host: "10.0.0.5".into(),
        user: "dev".into(),
        purpose: Some(SshPurpose::AgentHost),
        hooks: true,
        hooks_check: true,
        hooks_mode: HookMode::OnlyBar,
        bar_set: named.clone(),
        ..SshProfile::default()
    };
    let offered = Offered {
        bars: vec![mine(BarStanding::Waits)],
        ..Offered::default()
    };
    page.update(cx, |page, cx| {
        page.set_profiles(vec![profile], Vec::new(), cx);
        page.set_offered(offered, cx);
    });
    cx.update(|window, cx| page.update(cx, |page, cx| page.edit_profile("p-vm", window, cx)));
    cx.run_until_parked();
    assert!(shown(cx, "ssh-bar-mimir") && shown(cx, "ssh-bar-waits"));
    assert_eq!(shown(cx, "ssh-bar-0"), named.is_some());
}

/// Fails if a change of a bar list is given a tool or another reason.
#[test]
fn no_tool_changes_a_bar_list() {
    let list = LIST.to_owned();
    for change in [
        BarChange::LocalOnlyBar(None),
        BarChange::LocalAsks,
        BarChange::ListAdded("x".to_owned()),
        BarChange::ListRemoved(list.clone()),
        BarChange::ListNamed {
            list: list.clone(),
            name: "x".to_owned(),
        },
        BarChange::RuleAdded {
            list: list.clone(),
            rule: rule("make"),
        },
        BarChange::RuleRemoved {
            list,
            rule: rule("make"),
        },
    ] {
        let id = triggers::hooks_page_event(&HooksPageEvent::Bars(change));
        let entry = triggers::by_id(id).expect("on the list");
        assert!(
            matches!(entry.parity, Parity::Exception(Reason::ClientRights)),
            "{id}"
        );
    }
}

/// Fails if a rule of Mimir's own list is shown with a marker that is a word
/// of Mimir's and stands in no command (`@pipe_to_shell`, `@deleted_ref`).
#[test]
fn no_marker_of_mimirs_own_is_shown_in_a_rule() {
    for rule in destructive() {
        let text = mimir_ui::hooks_page::bar_rule_text(&rule);
        assert!(!text.contains('@') && !text.contains("hooks."), "{text}");
    }
}
