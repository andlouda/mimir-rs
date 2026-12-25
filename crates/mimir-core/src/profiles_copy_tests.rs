//! What a copy of a profile from another instance carries and what it never
//! does ([`super::copies_from`]).

use mimir_proto::ssh::{HookMode, HostAgents, SshProfile, SshPurpose};

use super::{copies_from, KIND};
use crate::store::Store;

const THERE: &str = "0123456789abcdef0123456789abcdef";

/// Finding S6 of the second review of 24 December 2026: a copy kept the way
/// its original's checking hook decides. "Only bar" is the word of the user
/// of the other instance for hooks that instance set up; a later "check as
/// well" here would start in the laxer way nobody chose here.
///
/// Guards the line `hooks_mode: HookMode::default()` of `copies_from`:
/// without it the copy says `OnlyBar` and the first assertion fails.
#[test]
fn a_copy_begins_in_the_usual_way_of_the_checking_hook() {
    let directory = tempfile::tempdir().unwrap();
    let elsewhere = Store::open(directory.path()).unwrap();
    let original = SshProfile {
        name: "Runner".to_owned(),
        host: "10.0.0.7".to_owned(),
        user: "agent".to_owned(),
        agent_host: true,
        purpose: Some(SshPurpose::AgentHost),
        agents: HostAgents::Autonomous,
        hooks: true,
        hooks_check: true,
        hooks_mode: HookMode::OnlyBar,
        bar_set: Some("aa11aa11aa11aa11aa11aa11aa11aa11".to_owned()),
        ..SshProfile::default()
    };
    elsewhere.put(KIND, THERE, &original).unwrap();

    let (copies, damaged) = copies_from(directory.path()).unwrap();
    assert_eq!(damaged, 0);
    assert_eq!(copies.len(), 1);
    let (copy, left_behind) = &copies[0];
    assert_eq!(copy.hooks_mode, HookMode::AskAtDangers);
    // With everything else of the hooks that belongs to the other instance.
    assert!(!copy.hooks && !copy.hooks_check);
    assert_eq!(copy.bar_set, None);
    // And the page that copies says what was left behind.
    assert!(left_behind.hooks && left_behind.sets);
    // The way and what the host is for travel.
    assert_eq!(copy.host, "10.0.0.7");
    assert_eq!(copy.agents, HostAgents::Autonomous);
}
