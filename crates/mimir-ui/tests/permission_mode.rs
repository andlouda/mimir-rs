//! The permission mode of an agent in the window (`docs/SPEC.md`, "Der Modus
//! des Agenten"): in the overview, in the record, and on the page "Hooks"
//! where a hook that only bars meets an agent nobody asks anything.

use gpui::{px, size, TestAppContext};
use mimir_proto::ssh::{HookMode, HostAgents};
use mimir_proto::{
    CheckState, HookSenderKind, HostChecking, HostHooks, HostHooksForward, PaneChecks, PaneId,
    PermissionMode, RecordEntry,
};
use mimir_ui::hooks_page::{self, HooksPage, HooksSetup, HostView};
use mimir_ui::overview_page::waits_and_checks;
use mimir_ui::record_page::{result_text, row_of, RecordFilter};
use mimir_ui::sidebar::Manager;

/// Fails if the overview leaves the mode out, or says one nobody named.
#[test]
fn the_overview_says_the_mode_beside_what_the_hook_decided() {
    let mut checks = PaneChecks {
        pane: PaneId(1),
        denied: 2,
        asked: 0,
        rule: Some("bar".into()),
        asking: None,
        permission_mode: None,
        lost_lines: 0,
    };
    let said = |checks: &PaneChecks| waits_and_checks(Manager::default(), Some(checks));
    let decided = said(&checks).expect("a denial");
    assert!(!decided.contains("mode"), "{decided}");
    checks.permission_mode = Some(PermissionMode::BypassPermissions);
    let both = said(&checks).expect("both");
    assert!(both.starts_with(&decided) && both.contains("bypassPermissions"));
    checks.denied = 0;
    checks.permission_mode = Some(PermissionMode::Plan);
    assert_eq!(said(&checks).as_deref(), Some("mode plan"));
}

/// Fails if an entry about a mode shows its raw event, or if a word from a
/// file is shown as one Mimir knows.
#[test]
fn the_record_says_in_words_when_a_mode_begins() {
    let entry = |source: &str| RecordEntry {
        time: 1,
        pane: 1,
        event: "PermissionMode".into(),
        source: Some(source.into()),
        ..RecordEntry::default()
    };
    let plan = entry("plan");
    assert_eq!(result_text(&plan), "Mode of the agent");
    assert_eq!(row_of(&plan, None).what, "mode plan");
    assert_eq!(row_of(&entry("x\u{1b}"), None).what, "x\\u{1b}");
    assert!(RecordFilter::Sessions.takes(&plan) && !RecordFilter::Checks.takes(&plan));
}

fn host(mode: HookMode, bypassing: usize) -> HostView {
    let hooks = HostHooks {
        profile: "p-vm".into(),
        switched_on: true,
        declined: false,
        connected: true,
        active: true,
        forward: HostHooksForward::Up,
        sender: Some(HookSenderKind::Python3),
        dropped: 0,
        lines: Default::default(),
        forwards_agent: false,
    };
    let mut view = HostView::new("vm".into(), hooks);
    view.checking = Some(HostChecking {
        profile: "p-vm".into(),
        state: CheckState::On,
        problem: None,
        connected: true,
        checker: Some(HookSenderKind::Python3),
        agents: HostAgents::Autonomous,
        mode,
        entry: mimir_proto::HostCheckEntry::AsProfile,
        standing: mimir_proto::HostStanding {
            read: mimir_proto::HostFileRead::Read,
            checking: mimir_proto::PartStanding::AsWanted,
            ..mimir_proto::HostStanding::default()
        },
    });
    view.bypassing = bypassing;
    view
}

/// Fails if the page does not warn where both meet, or warns where they do
/// not.
#[gpui::test]
fn the_page_hooks_warns_where_only_bar_meets_bypassed_permissions(cx: &mut TestAppContext) {
    cx.update(hooks_page::init);
    let (page, cx) = cx.add_window_view(|_window, cx| HooksPage::new(HooksSetup::default(), cx));
    cx.simulate_resize(size(px(1400.), px(4000.)));
    for (mode, bypassing, warns) in [
        (HookMode::OnlyBar, 0, false),
        (HookMode::AskAtDangers, 1, false),
        (HookMode::OnlyBar, 1, true),
    ] {
        page.update(cx, |page, cx| {
            page.set_hosts(vec![host(mode, bypassing)], cx)
        });
        cx.run_until_parked();
        let shown = cx.debug_bounds("hooks-host-0-bypass").is_some();
        assert_eq!(shown, warns, "{mode:?} {bypassing}");
    }
}
