//! The JSON form of what stands on a host against its profile, and of the
//! inventory of a removal (findings H1 and M2 of the audit of the hooks on
//! hosts, 25 December 2026).

use mimir_proto::ssh::{HookMode, HostAgents};
use mimir_proto::{
    CheckState, HostChecking, HostFileRead, HostInventory, HostStanding, HostThing, HostThingRow,
    KeptRules, KeptRulesWhy, PartStanding, RecordLevel, StaysWhy,
};
use serde_json::{json, Value};

fn as_json<T: serde::Serialize>(message: &T) -> Value {
    serde_json::to_value(message).unwrap()
}

fn checking(standing: HostStanding) -> HostChecking {
    HostChecking {
        profile: "p".into(),
        state: CheckState::Off,
        problem: None,
        connected: true,
        checker: None,
        agents: HostAgents::Personal,
        mode: HookMode::AskAtDangers,
        entry: Default::default(),
        standing,
    }
}

/// Guards the field `standing` of `HostChecking`: a message without it
/// reads as "not read" with every part unknown, never as "as the profile
/// says", and a core of before stays readable. With `PartStanding::AsWanted`
/// as the default, the assertion `!nothing.differs()` still holds but
/// `nothing.parts()` is no longer all `Unknown`.
#[test]
fn what_stands_on_a_host_has_exactly_this_form_and_nothing_known_is_left_out() {
    let base = json!({"profile": "p", "state": "off", "connected": true});
    assert_eq!(as_json(&checking(HostStanding::default())), base);
    let nothing = serde_json::from_value::<HostChecking>(base.clone())
        .unwrap()
        .standing;
    assert_eq!(nothing.read, HostFileRead::NotRead);
    assert_eq!(nothing.parts(), [PartStanding::Unknown; 4]);
    assert!(!nothing.differs() && !nothing.has_mimirs());

    let read = HostStanding {
        read: HostFileRead::Read,
        read_at: None,
        writing: false,
        switched_off: false,
        reporting: PartStanding::OnHostNotWanted,
        reporting_on: 14,
        reporting_all: 14,
        checking: PartStanding::OnHostNotWanted,
        checking_mode: Some(HookMode::OnlyBar),
        checking_agents: Some(HostAgents::Autonomous),
        recording: PartStanding::Other,
        recorded: Some(RecordLevel::Prompts),
        deny: PartStanding::WantedNotOnHost,
        deny_rules: 0,
        deny_all: 16,
        other_version: 2,
        foreign: 1,
    };
    let mut form = base.clone();
    form["standing"] = json!({
        "read": "read",
        "reporting": "on_host_not_wanted",
        "reporting_on": 14,
        "reporting_all": 14,
        "checking": "on_host_not_wanted",
        "checking_mode": "only_bar",
        "checking_agents": "autonomous",
        "recording": "other",
        "recorded": "prompts",
        "deny": "wanted_not_on_host",
        "deny_rules": 0,
        "deny_all": 16,
        "other_version": 2,
        "foreign": 1,
    });
    assert_eq!(as_json(&checking(read.clone())), form);
    assert_eq!(
        serde_json::from_value::<HostChecking>(form).unwrap(),
        checking(read.clone())
    );
    assert!(read.differs() && read.has_mimirs());
    // A file that cannot be read says nothing of its parts.
    let unreadable = HostStanding {
        read: HostFileRead::CannotBeRead,
        ..HostStanding::default()
    };
    assert_eq!(as_json(&unreadable)["read"], "cannot_be_read");
    assert!(!unreadable.differs() && !unreadable.has_mimirs());
    // Only the three ways of standing otherwise count as differing.
    assert!(!PartStanding::Unknown.differs() && !PartStanding::AsWanted.differs());
    for part in [
        PartStanding::WantedNotOnHost,
        PartStanding::OnHostNotWanted,
        PartStanding::Other,
    ] {
        assert!(part.differs(), "{part:?}");
    }
}

/// Guards `HostInventory` and `KeptRules`: what goes has no reason, what
/// stays has one of the fixed words.
#[test]
fn the_inventory_of_a_removal_has_exactly_this_form() {
    let inventory = HostInventory {
        rows: vec![
            HostThingRow {
                thing: HostThing::OtherSocket,
                count: 1,
                name: Some("hook-a.sock".to_owned()),
                stays: None,
            },
            HostThingRow {
                thing: HostThing::Sessions,
                count: 2,
                name: None,
                stays: Some(StaysWhy::RunningWork),
            },
        ],
        more: false,
    };
    let form = json!({"rows": [
        {"thing": "other_socket", "count": 1, "name": "hook-a.sock"},
        {"thing": "sessions", "count": 2, "stays": "running_work"},
    ]});
    assert_eq!(as_json(&inventory), form);
    assert_eq!(
        serde_json::from_value::<HostInventory>(form).unwrap(),
        inventory
    );
    assert!(inventory.leaves_something());
    let clean = HostInventory {
        rows: vec![inventory.rows[0].clone()],
        more: false,
    };
    assert!(!clean.leaves_something());
    let kept = KeptRules {
        rules: vec!["Read(~/.ssh/**)".to_owned()],
        why: KeptRulesWhy::NotKnown,
    };
    assert_eq!(
        as_json(&kept),
        json!({"rules": ["Read(~/.ssh/**)"], "why": "not_known"})
    );
}
