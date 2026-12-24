//! The user's own bar lists in the window (`docs/SPEC.md`, "Was der prüfende
//! Hook auf einem Host tut"): the page "Hooks" makes and changes them, a
//! profile on the page "SSH" names one, and no tool does either.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{px, size, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext};
use mimir_core::access::{BarStanding, ListedBar};
use mimir_core::bar_sets::destructive;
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
    assert_eq!(changes(&events), [taken.clone()]);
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
    assert!(!shown(cx, "hooks-bar-rule-0") && shown(cx, "hooks-bar-remove"));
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

/// Fails if a change of a bar list is given a tool or another reason.
#[test]
fn no_tool_changes_a_bar_list() {
    let list = LIST.to_owned();
    for change in [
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
