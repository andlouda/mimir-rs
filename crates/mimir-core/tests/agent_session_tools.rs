//! The two tools for the earlier sessions of an agent at the gate
//! (`docs/SPEC.md`, "Werkzeuge für frühere Sitzungen" and
//! "`resume_agent_session` ist für Clients zurückgehalten"): that no way
//! lets a client resume a session, the level and the form of the list, and
//! what the log holds. What of the list is kept from clients is
//! `tests/agent_sessions_kept.rs`.
//!
//! The window behind the gate is a small one that remembers what it was
//! asked (`support/session_window.rs`). Above each test stands the line of
//! the program to revert to see it fail.

use std::sync::Arc;

use mimir_core::access::{Allows, Carried, DeveloperMode, Verdict, RULE_KIND};
use mimir_core::audit::AuditOutcome;
use mimir_core::store::Store;
use mimir_proto::control::{Level, Levels, RefusalCode, ServerMessage, Tool, THIS_MACHINE};

#[path = "support/session_window.rs"]
mod window;
use window::{
    call, code_of, list, resume, setup, two_sessions, Setup, ALL, ID, OPENED, PROFILE, PROJECT,
    SESSION,
};

/// What every call of `resume_agent_session` is told.
const HELD_BACK: &str = "resume_agent_session is not available until sessions of isolated \
     panes can be marked: the user resumes a session on Mimir's page of sessions.";

/// Every form a call to resume can take: a host and this machine, with a
/// name and without, a session that is there, one that is not, and names
/// that are no session at all.
fn every_resume() -> Vec<Tool> {
    let mut calls = Vec::new();
    for profile in [PROFILE, THIS_MACHINE] {
        calls.push(resume(profile, PROJECT, SESSION));
        calls.push(resume(profile, PROJECT, "ffffffff-0000-4000-8000-000000000000"));
        calls.push(resume(profile, "../x", "0b7d1c9e;reboot"));
        calls.push(Tool::ResumeAgentSession {
            profile: profile.to_owned(),
            project: PROJECT.to_owned(),
            session: SESSION.to_owned(),
            name: Some("resumed".to_owned()),
        });
    }
    calls
}

/// The call is refused as held back, and nothing of it went anywhere.
async fn refused_as_held_back(setup: &Setup, tool: Tool, way: &str) {
    let answer = call(setup, tool.clone()).await;
    assert_eq!(
        answer,
        ServerMessage::Refused {
            id: Some(ID),
            code: RefusalCode::Barred,
            message: HELD_BACK.to_owned(),
            level: None,
        },
        "{way}: {tool:?}"
    );
    // The window heard of nothing: no question, no look at its list, and
    // least of all the call.
    assert_eq!(setup.window.carried(), Vec::<Tool>::new(), "{way}");
    assert!(setup.window.questions().is_empty(), "{way}");
}

// Fails if `held_back` in `src/access/past_sessions.rs` lets
// `Tool::ResumeAgentSession` pass, or if `Gate::decide` in `src/access.rs`
// no longer asks it before `valid`, the log entry "allowed" and the
// question (take the line `past_sessions::held_back(&tool)` out of
// `decide`).
#[tokio::test]
async fn no_way_lets_a_client_resume_a_session() {
    // Every level on, and a user who would say yes to anything, in every
    // form a yes has; a window that would answer that it resumed.
    for says in [Verdict::Once, Verdict::ForPane, Verdict::Always] {
        let setup = setup(ALL);
        *setup.window.says.lock().unwrap() = says;
        *setup.window.resumed.lock().unwrap() = Carried::Resumed {
            pane: OPENED,
            typed: true,
            was_open: false,
        };
        for tool in every_resume() {
            refused_as_held_back(&setup, tool, "a yes").await;
        }
    }

    // The developer mode with its switch SSH, a rule the user tries to
    // give, and a rule that somebody wrote into the store by hand.
    let setup = setup(ALL);
    let data = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(data.path()).unwrap());
    let by_hand = serde_json::json!({"tool": "resume_agent_session"});
    store
        .put(RULE_KIND, "0123456789abcdef0123456789abcdee", &by_hand)
        .unwrap();
    setup.gate.use_store(store, data.path().to_owned());
    setup.gate.set_developer(DeveloperMode {
        on: true,
        ssh: true,
        off_at_start: false,
    });
    let kept = setup
        .gate
        .add_rule(&Allows::Tool("resume_agent_session".to_owned()));
    assert!(!kept);
    assert!(setup.gate.rules().is_empty());
    for tool in every_resume() {
        refused_as_held_back(&setup, tool, "mode and rules").await;
    }

    // Only the level for running on, and only that level off.
    let only_run = Levels {
        read: false,
        navigate: false,
        write: false,
        run: true,
    };
    let setup = self::setup(only_run);
    for tool in every_resume() {
        refused_as_held_back(&setup, tool, "only level 4").await;
    }
    let without_run = self::setup(Levels { run: false, ..ALL });
    let answer = call(&without_run, resume(PROFILE, PROJECT, SESSION)).await;
    assert_eq!(code_of(&answer), RefusalCode::Level);
    assert_eq!(without_run.window.carried(), Vec::<Tool>::new());
}

// Fails if the refusal of `held_back` is returned from `Gate::decide`
// without `self.note(&record, AuditOutcome::Refused(..))`, or if an entry
// "allowed" is written before it.
#[tokio::test]
async fn the_log_says_that_resuming_was_refused_and_never_that_it_was_allowed() {
    let setup = setup(ALL);
    let calls = every_resume();
    let count = calls.len();
    for tool in calls {
        call(&setup, tool).await;
    }

    let entries = setup.log.entries();
    assert_eq!(
        setup.log.outcomes(),
        vec![AuditOutcome::Refused(RefusalCode::Barred); count]
    );
    for entry in &entries {
        assert_eq!(entry.tool, "resume_agent_session");
        assert_eq!(entry.level, Some(4));
        assert_eq!(entry.pane, None);
        // A call that is refused names no new pane.
        assert!(!entry.named);
        let printed = format!("{entry:?}");
        for kept_out in [PROJECT, SESSION, "reboot", "resumed"] {
            assert!(!printed.contains(kept_out), "{kept_out}: {printed}");
        }
    }
    // A host is named by its profile, this machine by none.
    assert_eq!(entries[0].profile.as_deref(), Some(PROFILE));
    assert_eq!(entries[count - 1].profile, None);

    // And where the log cannot be written the call is refused all the same.
    *setup.log.fails.lock().unwrap() = true;
    refused_as_held_back(&setup, resume(THIS_MACHINE, PROJECT, SESSION), "no log").await;
}

// Fails if `Tool::level` in mimir-proto gives `list_agent_sessions`
// another level than read.
#[tokio::test]
async fn the_list_needs_the_level_for_reading_and_says_so() {
    let without = setup(Levels { read: false, ..ALL });
    let answer = call(&without, list(PROFILE)).await;
    match answer {
        ServerMessage::Refused { code, level, .. } => {
            assert_eq!(code, RefusalCode::Level);
            assert_eq!(level, Some(Level::Read));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(without.window.carried(), Vec::<Tool>::new());
}

// Fails if `Gate::not_a_server` in `src/access.rs` no longer names
// `Tool::ListAgentSessions` and `Tool::ResumeAgentSession`.
#[tokio::test]
async fn a_server_profile_is_barred_for_both_and_nobody_is_asked() {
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

        assert_eq!(code_of(&answer), RefusalCode::Barred, "{tool:?}");
        assert_eq!(setup.window.carried(), Vec::<Tool>::new(), "{tool:?}");
        assert!(setup.window.questions().is_empty(), "{tool:?}");
        let entries = setup.log.entries();
        let last = entries.last().expect("an entry");
        assert_eq!(last.outcome, AuditOutcome::Refused(RefusalCode::Barred));
        assert_eq!(last.profile.as_deref(), Some(PROFILE));
    }
}

// Fails if the arm for `Tool::ListAgentSessions` is taken out of `valid`
// in `src/access.rs`, or if `wrong_in` in `src/access/past_sessions.rs`
// no longer checks the profile of the list.
#[tokio::test]
async fn a_list_for_what_is_no_profile_is_refused_before_anyone_hears_of_it() {
    let setup = setup(ALL);
    let wrong = ["Build box", "", "../local", "$(id)", "local\n"];
    for profile in wrong {
        let answer = call(&setup, list(profile)).await;
        assert_eq!(code_of(&answer), RefusalCode::Invalid, "{profile:?}");
        let wire = serde_json::to_string(&answer).unwrap();
        assert!(!wire.contains("$(id)") && !wire.contains("Build"), "{wire}");
    }
    assert_eq!(setup.window.carried(), Vec::<Tool>::new());
    assert_eq!(
        setup.log.outcomes(),
        vec![AuditOutcome::Refused(RefusalCode::Invalid); wrong.len()]
    );
}

// Fails if `Record::of` in `src/access.rs` no longer takes the profile of
// `Tool::ListAgentSessions`, or if anything of an answer but its fixed
// words is put into an entry.
#[tokio::test]
async fn the_log_holds_the_profile_of_a_list_and_nothing_of_a_session() {
    let setup = setup(ALL);

    call(&setup, list(PROFILE)).await;
    call(&setup, list(THIS_MACHINE)).await;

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
    let (allowed, done) = (AuditOutcome::Allowed, AuditOutcome::Done);
    assert_eq!(
        told,
        [
            ("list_agent_sessions", Some(1), Some(PROFILE), allowed),
            ("list_agent_sessions", Some(1), Some(PROFILE), done),
            // This machine is no profile.
            ("list_agent_sessions", Some(1), None, allowed),
            ("list_agent_sessions", Some(1), None, done),
        ]
    );
    for entry in &entries {
        assert_eq!(entry.pane, None);
        let printed = format!("{entry:?}");
        for kept_out in [PROJECT, SESSION, "home-u"] {
            assert!(!printed.contains(kept_out), "{kept_out}: {printed}");
        }
    }
    // Nor does printing what the window answered say which sessions.
    let printed = format!("{:?}", two_sessions());
    assert!(
        !printed.contains(PROJECT) && !printed.contains(SESSION),
        "{printed}"
    );
}
