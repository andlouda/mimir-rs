//! The two tools for the earlier sessions of an agent at the gate
//! (`docs/SPEC.md`, "Werkzeuge für frühere Sitzungen"): both are held back.
//! `list_agent_sessions` and `resume_agent_session` are in the protocol,
//! and the gate refuses every call of either with one fixed sentence,
//! after the checks every call passes and before anybody is asked
//! anything. Nothing about earlier sessions reaches a client.
//!
//! The window behind the gate is a small one that would oblige and
//! remembers what it was asked (`support/session_window.rs`). Above each
//! test stands the line of the program to revert to see it fail.

use std::sync::Arc;

use mimir_core::access::{Allows, DeveloperMode, Verdict, RULE_KIND};
use mimir_core::audit::AuditOutcome;
use mimir_core::store::Store;
use mimir_proto::control::{Level, Levels, RefusalCode, ServerMessage, Tool, THIS_MACHINE};

#[path = "support/session_window.rs"]
mod window;
use window::{
    call, list, refusal_of, resume, setup, Setup, ALL, NO_PROFILE, PROFILE, PROJECT, SESSION,
};

/// The words of the one refusal, as a client reads them.
const HELD_BACK: &str = "Earlier sessions are not available to clients yet: \
     list_panes, read_agent, read_inbox and wait_for tell the agents that run now, \
     and the user resumes a session on Mimir's page of sessions.";

/// Every way a call may be let through today, each as a gate of its own:
/// all levels; only the level a call of this tool needs; and the developer
/// mode with its switch SSH together with rules for both tools, the ones
/// the user tries to give and the ones somebody wrote into the store by
/// hand. The directory of a store lives as long as its gate.
fn every_way(needed: Level) -> Vec<(&'static str, Setup, Option<tempfile::TempDir>)> {
    let only_needed = Levels {
        read: needed == Level::Read,
        navigate: false,
        write: false,
        run: needed == Level::Run,
    };
    let ruled = setup(ALL);
    let data = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(data.path()).unwrap());
    for (id, tool) in [
        ("0123456789abcdef0123456789abcde0", "list_agent_sessions"),
        ("0123456789abcdef0123456789abcde1", "resume_agent_session"),
    ] {
        let by_hand = serde_json::json!({ "tool": tool });
        store.put(RULE_KIND, id, &by_hand).unwrap();
    }
    ruled.gate.use_store(store, data.path().to_owned());
    ruled.gate.set_developer_unticketed(DeveloperMode {
        on: true,
        ssh: true,
        off_at_start: false,
    });
    // Whatever the gate makes of the user's own rules: neither opens a tool.
    for tool in ["list_agent_sessions", "resume_agent_session"] {
        let _ = ruled.gate.add_rule(&Allows::Tool(tool.to_owned()));
    }
    vec![
        ("every level", setup(ALL), None),
        ("only its level", setup(only_needed), None),
        ("mode and rules", ruled, Some(data)),
    ]
}

/// A call of `list_agent_sessions` in every form a call has: this
/// machine, a profile, a profile nobody stored, and what is no profile.
fn every_list() -> Vec<Tool> {
    [
        THIS_MACHINE,
        PROFILE,
        NO_PROFILE,
        "",
        "somewhere",
        "local; reboot",
    ]
    .into_iter()
    .map(list)
    .collect()
}

/// A call of `resume_agent_session` in every form a call has: on this
/// machine and on a host, with a name for the new pane and without, and
/// with names that are no session.
fn every_resume() -> Vec<Tool> {
    let mut calls = Vec::new();
    for profile in [THIS_MACHINE, PROFILE, NO_PROFILE, "somewhere"] {
        for (project, session) in [
            (PROJECT, SESSION),
            ("../x", SESSION),
            (PROJECT, "--dangerously-skip-permissions"),
            ("", ""),
        ] {
            for name in [None, Some("resumed work".to_owned())] {
                calls.push(Tool::ResumeAgentSession {
                    profile: profile.to_owned(),
                    project: project.to_owned(),
                    session: session.to_owned(),
                    name,
                });
            }
        }
    }
    calls
}

/// Walks every way with every call and every answer of the user, and
/// holds that each call is refused with the one sentence, that the window
/// was told to carry out nothing and to ask nothing, and that the log
/// holds a refusal for every call and nothing else.
async fn no_way_lets_through(needed: Level, calls: fn() -> Vec<Tool>) {
    for says in [
        Verdict::Once,
        Verdict::ForPane,
        Verdict::Always,
        Verdict::Refuse,
    ] {
        for (way, setup, _data) in every_way(needed) {
            *setup.window.says.lock().unwrap() = says;
            // What the user switched for this way is in the log as theirs.
            let before = setup.log.outcomes().len();
            let calls = calls();
            let asked = calls.len();
            for tool in calls {
                let answer = call(&setup, tool.clone()).await;
                let (code, words) = refusal_of(&answer);
                assert_eq!(code, RefusalCode::Barred, "{way} {says:?} {tool:?}");
                assert_eq!(words, HELD_BACK, "{way} {says:?} {tool:?}");
                // The answer names the call it answers and nothing else
                // of it.
                assert!(
                    matches!(
                        answer,
                        ServerMessage::Refused {
                            id: Some(7),
                            level: None,
                            ..
                        }
                    ),
                    "{way} {says:?} {tool:?}: {answer:?}"
                );
            }
            assert!(setup.window.questions().is_empty(), "{way} {says:?}");
            assert_eq!(setup.window.carried(), Vec::<Tool>::new(), "{way} {says:?}");
            assert_eq!(
                setup.log.outcomes()[before..],
                vec![AuditOutcome::Refused(RefusalCode::Barred); asked],
                "{way} {says:?}"
            );
        }
    }
}

// Fails if `held_back` in `src/access/past_sessions.rs` lets
// `Tool::ListAgentSessions` pass (take it out of the pattern), or if the
// call of `past_sessions::held_back` is taken out of `Gate::decide` in
// `src/access.rs`: a client would be told the earlier sessions of a
// machine, among them those that ran in an isolated pane.
#[tokio::test]
async fn no_way_lets_a_client_list_earlier_sessions() {
    no_way_lets_through(Level::Read, every_list).await;
}

// Fails if `held_back` in `src/access/past_sessions.rs` lets
// `Tool::ResumeAgentSession` pass, or if the call of
// `past_sessions::held_back` is taken out of `Gate::decide` in
// `src/access.rs`: a client could resume a session that ran in an isolated
// pane, into a pane it may read.
#[tokio::test]
async fn no_way_lets_a_client_resume_an_earlier_session() {
    no_way_lets_through(Level::Run, every_resume).await;
}

// Fails if the refusal of `list_agent_sessions` depends on what it names
// (if `held_back` is asked after `valid` in `Gate::decide`, a call that
// names no profile hears another sentence; if the gate asked the window, a
// machine without a connection would answer otherwise): the answer for this
// machine, a profile, a profile nobody has and a name that is none is the
// same, byte for byte.
#[tokio::test]
async fn the_refusal_says_nothing_of_the_machine_that_was_named() {
    let setup = setup(ALL);
    let mut answers = Vec::new();
    for tool in every_list() {
        answers.push(serde_json::to_string(&call(&setup, tool).await).unwrap());
    }
    answers.dedup();
    assert_eq!(answers.len(), 1, "{answers:?}");
    // And it is the answer a call that resumes gets.
    let resumed = call(&setup, resume(THIS_MACHINE, PROJECT, SESSION)).await;
    assert_eq!(answers[0], serde_json::to_string(&resumed).unwrap());
    assert_eq!(setup.window.carried(), Vec::<Tool>::new());
}

// Fails if `held_back` is asked before `Gate::check` in `Gate::decide`
// (`src/access.rs`): who lacks the level hears that, with the level, as for
// every tool; and with access off the call is refused as every call is.
#[tokio::test]
async fn each_of_the_two_still_needs_access_and_its_level() {
    let without_read = Levels { read: false, ..ALL };
    let without_run = Levels { run: false, ..ALL };
    for (levels, tool, level) in [
        (without_read, list(THIS_MACHINE), Level::Read),
        (
            without_run,
            resume(THIS_MACHINE, PROJECT, SESSION),
            Level::Run,
        ),
    ] {
        let setup = setup(levels);
        let answer = call(&setup, tool.clone()).await;
        assert!(
            matches!(
                answer,
                ServerMessage::Refused { code: RefusalCode::Level, level: Some(needed), .. }
                    if needed == level
            ),
            "{tool:?}: {answer:?}"
        );
        assert_eq!(setup.window.carried(), Vec::<Tool>::new());
    }
    for tool in [list(THIS_MACHINE), resume(THIS_MACHINE, PROJECT, SESSION)] {
        let setup = setup(ALL);
        let mut settings = setup.gate.settings();
        settings.enabled = false;
        setup.gate.set_settings_unticketed(settings);
        let answer = call(&setup, tool.clone()).await;
        assert_eq!(refusal_of(&answer).0, RefusalCode::Disabled, "{tool:?}");
    }
}

// Fails if `Gate::not_a_server` in `src/access.rs` no longer names the two
// tools: a server profile is barred for them as for every tool that names a
// profile, with the sentence for servers, and nobody is asked.
#[tokio::test]
async fn a_server_profile_is_barred_for_both_as_for_every_tool() {
    for tool in [list(PROFILE), resume(PROFILE, PROJECT, SESSION)] {
        let setup = setup(ALL);
        let data = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(data.path()).unwrap());
        let profile = mimir_proto::ssh::SshProfile {
            name: "Build box".to_owned(),
            host: "10.0.0.5".to_owned(),
            user: "dev".to_owned(),
            purpose: Some(mimir_proto::ssh::SshPurpose::Server),
            ..mimir_proto::ssh::SshProfile::default()
        };
        store.put("ssh_profile", PROFILE, &profile).unwrap();
        setup.gate.use_store(store, data.path().to_owned());

        let answer = call(&setup, tool.clone()).await;

        let (code, words) = refusal_of(&answer);
        assert_eq!(code, RefusalCode::Barred, "{tool:?}");
        assert_ne!(words, HELD_BACK, "{tool:?}");
        assert_eq!(setup.window.carried(), Vec::<Tool>::new(), "{tool:?}");
        assert!(setup.window.questions().is_empty(), "{tool:?}");
        let entries = setup.log.entries();
        let last = entries.last().expect("an entry");
        assert_eq!(last.outcome, AuditOutcome::Refused(RefusalCode::Barred));
        assert_eq!(last.profile.as_deref(), Some(PROFILE));
    }
}

// Fails if `Record::of` in `src/access.rs` no longer takes the profile of
// the two tools, if a refusal of the one guard is not logged, or if
// anything of a call but its fixed words is put into an entry.
#[tokio::test]
async fn the_log_holds_the_refusal_with_the_profile_and_nothing_of_the_session() {
    let setup = setup(ALL);

    call(&setup, list(PROFILE)).await;
    call(&setup, list(THIS_MACHINE)).await;
    call(&setup, resume(PROFILE, PROJECT, SESSION)).await;
    call(
        &setup,
        Tool::ResumeAgentSession {
            profile: THIS_MACHINE.to_owned(),
            project: PROJECT.to_owned(),
            session: SESSION.to_owned(),
            name: Some("resumed work".to_owned()),
        },
    )
    .await;

    let entries = setup.log.entries();
    let told: Vec<_> = entries
        .iter()
        .map(|entry| {
            (
                entry.tool,
                entry.level,
                entry.profile.as_deref(),
                entry.outcome,
            )
        })
        .collect();
    let refused = AuditOutcome::Refused(RefusalCode::Barred);
    assert_eq!(
        told,
        [
            ("list_agent_sessions", Some(1), Some(PROFILE), refused),
            // This machine is no profile.
            ("list_agent_sessions", Some(1), None, refused),
            ("resume_agent_session", Some(4), Some(PROFILE), refused),
            ("resume_agent_session", Some(4), None, refused),
        ]
    );
    for entry in &entries {
        assert_eq!(entry.pane, None);
        let printed = format!("{entry:?}");
        for kept_out in [PROJECT, SESSION, "resumed work", "home-u"] {
            assert!(!printed.contains(kept_out), "{kept_out}: {printed}");
        }
    }
}

// Fails if a refusal of the one guard waits for the log, or turns into
// anything else where the log cannot be written: a call of either tool is
// refused with the one sentence all the same, and the window hears nothing.
#[tokio::test]
async fn without_the_log_both_are_refused_all_the_same() {
    for tool in [list(THIS_MACHINE), resume(THIS_MACHINE, PROJECT, SESSION)] {
        let setup = setup(ALL);
        *setup.log.fails.lock().unwrap() = true;

        let answer = call(&setup, tool.clone()).await;

        let (code, words) = refusal_of(&answer);
        assert_eq!((code, words), (RefusalCode::Barred, HELD_BACK), "{tool:?}");
        assert_eq!(setup.window.carried(), Vec::<Tool>::new(), "{tool:?}");
        assert!(setup.window.questions().is_empty(), "{tool:?}");
    }
}
