//! The JSON form of how the checking entry on a host stands against its
//! profile, and of the mode a plan names (finding S4 of the second review of
//! 24 December 2026).

use mimir_proto::ssh::{HookMode, HostAgents};
use mimir_proto::{
    CheckState, HostCheckEntry, HostChecking, HostFileAfter, HostHooksChange, HostHooksPlan,
};
use serde_json::{json, Value};

fn as_json<T: serde::Serialize>(message: &T) -> Value {
    serde_json::to_value(message).unwrap()
}

fn checking(entry: HostCheckEntry) -> HostChecking {
    HostChecking {
        profile: "p".into(),
        state: CheckState::On,
        problem: None,
        connected: true,
        checker: None,
        agents: HostAgents::Personal,
        mode: HookMode::OnlyBar,
        entry,
        standing: Default::default(),
    }
}

/// Guards the field `entry` of `HostChecking` and the words of
/// `HostCheckEntry`: a message without the field reads as "nothing known"
/// (never as "as the profile says"), and each state has its own word.
#[test]
fn how_the_entry_on_a_host_stands_has_exactly_this_form() {
    let base = json!({
        "profile": "p",
        "state": "on",
        "connected": true,
        "mode": "only_bar",
    });
    assert_eq!(as_json(&checking(HostCheckEntry::Unknown)), base);
    assert_eq!(
        serde_json::from_value::<HostChecking>(base.clone())
            .unwrap()
            .entry,
        HostCheckEntry::Unknown
    );
    for (entry, word) in [
        (HostCheckEntry::AsProfile, "as_profile"),
        (HostCheckEntry::Missing, "missing"),
        (HostCheckEntry::Other, "other"),
    ] {
        let mut form = base.clone();
        form["entry"] = json!(word);
        assert_eq!(as_json(&checking(entry)), form);
        assert_eq!(
            serde_json::from_value::<HostChecking>(form).unwrap(),
            checking(entry)
        );
    }
    assert!(!HostCheckEntry::Unknown.differs() && !HostCheckEntry::AsProfile.differs());
    assert!(HostCheckEntry::Missing.differs() && HostCheckEntry::Other.differs());
}

/// Guards the fields `checking_mode` and `bar_rules` of `HostHooksPlan`:
/// left out where the plan writes no checking hook, so that a plan of before
/// reads as it did.
#[test]
fn a_plan_names_the_mode_and_the_list_it_writes() {
    let plan = HostHooksPlan {
        profile: "p".into(),
        token: "t".into(),
        change: HostHooksChange::SetUp,
        path: "/home/dev/.claude/settings.json".into(),
        socket_directory: "/home/dev/.mimir-rs".into(),
        hooks_before: None,
        hooks_after: Some("{}".into()),
        file_after: HostFileAfter::Written,
        checking: true,
        checking_mode: Some(HookMode::OnlyBar),
        bar_rules: Some(31),
        permissions_before: None,
        permissions_after: None,
        recording: None,
        recording_impossible: false,
        kept_rules: None,
        inventory: None,
    };
    let form = json!({
        "profile": "p",
        "token": "t",
        "change": "set_up",
        "path": "/home/dev/.claude/settings.json",
        "socket_directory": "/home/dev/.mimir-rs",
        "hooks_after": "{}",
        "file_after": "written",
        "checking": true,
        "checking_mode": "only_bar",
        "bar_rules": 31,
    });
    assert_eq!(as_json(&plan), form);
    assert_eq!(serde_json::from_value::<HostHooksPlan>(form).unwrap(), plan);
}
