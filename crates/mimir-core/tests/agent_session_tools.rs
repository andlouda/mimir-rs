//! The two tools for the earlier sessions of an agent at the gate
//! (`docs/SPEC.md`, "Werkzeuge für frühere Sitzungen"): their levels, the
//! form of a call, the question before resuming, and what the log holds.
//! What is kept from clients is `tests/agent_sessions_kept.rs`.
//!
//! `resume_agent_session` is held back: the gate the program makes refuses
//! every call of it, and the first tests here hold that against that gate
//! (`shipped`). The tests of what stands behind the one guard run against
//! a gate a test has opened (`setup`), so that the open design stays what
//! it was reviewed as.
//!
//! The window behind the gate is a small one that remembers what it was
//! asked (`support/session_window.rs`). Above each test stands the line of
//! the program to revert to see it fail.

use std::sync::Arc;

use mimir_core::access::{
    Allows, Carried, DeveloperMode, Offer, Refusal, Verdict, RULE_KIND,
};
use mimir_core::audit::AuditOutcome;
use mimir_core::store::Store;
use mimir_proto::control::{Level, Levels, RefusalCode, ServerMessage, Tool, THIS_MACHINE};

#[path = "support/session_window.rs"]
mod window;
use window::{
    call, code_of, info, list, listing, listing_with, refusal_for_a_missing_session, resume,
    setup, shipped, two_sessions, Setup, ALL, ID, OPENED, OTHER_PROJECT, PROFILE, PROJECT,
    SESSION, SHOWN_SESSION,
};

/// Every way a call may be let through without a question today, each as
/// a gate of its own: all levels; only the level a call of this tool
/// needs; and the developer mode with its switch SSH, a rule the user
/// tries to give and a rule somebody wrote into the store by hand. The
/// directory of a store lives as long as its gate. The gates are opened
/// for the test (`setup`).
fn every_way() -> Vec<(&'static str, Setup, Option<tempfile::TempDir>)> {
    every_way_of(setup)
}

/// The same with gates made by `make`.
fn every_way_of(make: fn(Levels) -> Setup) -> Vec<(&'static str, Setup, Option<tempfile::TempDir>)> {
    let only_run = Levels {
        read: false,
        navigate: false,
        write: false,
        run: true,
    };
    let ruled = make(ALL);
    let data = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(data.path()).unwrap());
    let by_hand = serde_json::json!({"tool": "resume_agent_session"});
    store
        .put(RULE_KIND, "0123456789abcdef0123456789abcdee", &by_hand)
        .unwrap();
    ruled.gate.use_store(store, data.path().to_owned());
    ruled.gate.set_developer(DeveloperMode {
        on: true,
        ssh: true,
        off_at_start: false,
    });
    let kept = ruled
        .gate
        .add_rule(&Allows::Tool("resume_agent_session".to_owned()));
    assert!(!kept);
    assert!(ruled.gate.rules().is_empty());
    vec![
        ("every level", make(ALL), None),
        ("only level 4", make(only_run), None),
        ("mode and rules", ruled, Some(data)),
    ]
}

/// A call that resumes this session, in every form a call has: on this
/// machine and on a host, with a name for the new pane and without.
fn every_resume(project: &str, session: &str) -> Vec<Tool> {
    let mut calls = Vec::new();
    for profile in [THIS_MACHINE, PROFILE] {
        for name in [None, Some("resumed work".to_owned())] {
            calls.push(Tool::ResumeAgentSession {
                profile: profile.to_owned(),
                project: project.to_owned(),
                session: session.to_owned(),
                name,
            });
        }
    }
    calls
}

fn resumes(carried: &[Tool]) -> usize {
    carried
        .iter()
        .filter(|tool| matches!(tool, Tool::ResumeAgentSession { .. }))
        .count()
}

/// The words of the one refusal, as a client reads them.
const HELD_BACK: &str = "resume_agent_session is not available yet: \
     the user resumes a session on Mimir's page of sessions.";

// Fails if `Gate::held_back` in `src/access/past_sessions.rs` lets
// `Tool::ResumeAgentSession` pass (answer `Ok(())`), if the gate the
// program makes starts with the tool open (`ResumeSwitch` defaulting to
// on), or if `held_back` is taken out of `Gate::decide` in `src/access.rs`:
// a session that ran in an isolated pane could be resumed by a client,
// because the record of such panes does not hold yet what the tool rests
// on (R3-H1, R3-H2, R3-H3).
#[tokio::test]
async fn no_way_lets_a_client_resume_while_the_tool_is_held_back() {
    for says in [Verdict::Once, Verdict::ForPane, Verdict::Always] {
        for (way, setup, _data) in every_way_of(shipped) {
            // A user who would say yes in every form a yes has, a window
            // that lists the session, can show its line and would answer
            // that it resumed.
            *setup.window.says.lock().unwrap() = says;
            setup
                .window
                .lists(Ok(listing(vec![info(PROJECT, SESSION, None)])));
            let mut calls = every_resume(PROJECT, SESSION);
            // Calls that are wrong in themselves hear the same.
            calls.extend(every_resume("../x", SESSION));
            calls.extend(every_resume(PROJECT, "--dangerously-skip-permissions"));
            let asked = calls.len();
            for tool in calls {
                let answer = call(&setup, tool.clone()).await;
                let ServerMessage::Refused { code, message, .. } = &answer else {
                    panic!("{way} {says:?} {tool:?}: {answer:?}");
                };
                assert_eq!(*code, RefusalCode::Barred, "{way} {says:?} {tool:?}");
                assert_eq!(message, HELD_BACK, "{way} {says:?} {tool:?}");
            }
            // Nobody was asked, the window heard of nothing (not the call,
            // not the list, not the line), and the log holds a refusal for
            // every call and nothing else.
            assert!(setup.window.questions().is_empty(), "{way} {says:?}");
            assert_eq!(setup.window.carried(), Vec::<Tool>::new(), "{way} {says:?}");
            assert_eq!(setup.window.looks(), 0, "{way} {says:?}");
            assert!(setup.window.lines_asked.lock().unwrap().is_empty());
            assert_eq!(
                setup.log.outcomes(),
                vec![AuditOutcome::Refused(RefusalCode::Barred); asked],
                "{way} {says:?}"
            );
        }
    }
}

// Fails if `held_back` is asked before `Gate::check` in `Gate::decide`
// (`src/access.rs`): who lacks the level hears that, as for every tool, and
// the list beside it is not held back.
#[tokio::test]
async fn a_tool_held_back_still_needs_its_level_and_the_list_is_not_held_back() {
    let without_run = Levels { run: false, ..ALL };
    let setup = shipped(without_run);

    let answer = call(&setup, resume(THIS_MACHINE, PROJECT, SESSION)).await;
    assert_eq!(code_of(&answer), RefusalCode::Level);

    setup.window.lists(Ok(two_sessions()));
    let answer = call(&setup, list(THIS_MACHINE)).await;
    assert!(matches!(answer, ServerMessage::AgentSessions { .. }), "{answer:?}");
}

/// Every `.rs` file below a directory, with what is in it.
fn sources_below(directory: &std::path::Path, found: &mut Vec<(std::path::PathBuf, String)>) {
    for entry in std::fs::read_dir(directory).expect("a directory of sources") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            sources_below(&path, found);
        } else if path.extension().is_some_and(|ending| ending == "rs") {
            let text = std::fs::read_to_string(&path).expect("a source file");
            found.push((path, text));
        }
    }
}

// Fails if anything in the program calls `Gate::open_resume_for_tests`
// (add a call anywhere under `crates/*/src`): the switch that opens the
// tool is for tests alone, and no window, setting or file reaches it.
#[test]
fn nothing_in_the_program_opens_the_tool() {
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the directory of the crates");
    let mut sources = Vec::new();
    for member in std::fs::read_dir(crates).expect("the crates") {
        let source = member.expect("a crate").path().join("src");
        if source.is_dir() {
            sources_below(&source, &mut sources);
        }
    }
    assert!(sources.len() > 50, "{}", sources.len());
    let mut named = Vec::new();
    for (path, text) in &sources {
        let times = text.matches("open_resume_for_tests(").count();
        if times > 0 {
            named.push((path.clone(), times));
        }
    }
    // Its one definition, and no call.
    assert_eq!(named.len(), 1, "{named:?}");
    assert!(named[0].0.ends_with("mimir-core/src/access/past_sessions.rs"));
    assert_eq!(named[0].1, 1, "{named:?}");
    let definition = &sources
        .iter()
        .find(|(path, _)| *path == named[0].0)
        .expect("the file")
        .1;
    assert!(definition.contains("pub fn open_resume_for_tests(&self)"));
}

// Fails if `past_session_there` (`src/access/past_sessions.rs`) is taken
// out of `Gate::decide` in `src/access.rs` (step 4a), or resumes a session
// the list of the window, as a client is told it, does not hold: a session
// that ran in an isolated pane is one the core leaves out of that list, and
// one that a pane kept from clients shows is one the gate leaves out.
#[tokio::test]
async fn no_way_lets_a_client_resume_a_marked_session_or_one_of_a_hidden_pane() {
    let missing = refusal_for_a_missing_session().await;
    for says in [Verdict::Once, Verdict::ForPane, Verdict::Always] {
        for (way, setup, _data) in every_way() {
            // A user who would say yes in every form a yes has, and a
            // window that would answer that it resumed.
            *setup.window.says.lock().unwrap() = says;
            // The session ran isolated: the list a client gets lacks it.
            setup
                .window
                .lists(Ok(listing(vec![info(OTHER_PROJECT, SHOWN_SESSION, Some(2))])));
            for tool in every_resume(PROJECT, SESSION) {
                let answer = call(&setup, tool.clone()).await;
                assert_eq!(answer, missing, "{way} {says:?} {tool:?}");
            }
            // The vault is locked: no session can be decided.
            let all = vec![info(PROJECT, SESSION, None)];
            setup.window.lists(Ok(listing_with(all, 0, true)));
            for tool in every_resume(PROJECT, SESSION) {
                let answer = call(&setup, tool.clone()).await;
                assert_eq!(answer, missing, "{way} {says:?} {tool:?}");
            }
            // The pane that shows the session is isolated.
            setup.window.lists(Ok(two_sessions()));
            setup.gate.set_isolated(2, true);
            for tool in every_resume(OTHER_PROJECT, SHOWN_SESSION) {
                let answer = call(&setup, tool.clone()).await;
                assert_eq!(answer, missing, "{way} {says:?} {tool:?}");
            }
            // Nobody was asked, nothing reached the window, and the log
            // holds a refusal for every call and nothing else.
            assert!(setup.window.questions().is_empty(), "{way} {says:?}");
            assert_eq!(resumes(&setup.window.carried()), 0, "{way} {says:?}");
            assert_eq!(
                setup.log.outcomes(),
                vec![AuditOutcome::Refused(RefusalCode::Invalid); 12],
                "{way} {says:?}"
            );
        }
    }
}

// Fails if anything lets `Tool::ResumeAgentSession` through without the
// user's yes in that very call: `reaches_machine` or the exceptions of
// `is_ruleable` in `src/access.rs` no longer name it, `Gate::permission_for`
// takes the developer mode for it, or a yes that the question did not
// offer counts.
#[tokio::test]
async fn no_way_resumes_a_session_without_the_users_yes_in_that_very_call() {
    for (way, setup, _data) in every_way() {
        let calls = every_resume(PROJECT, SESSION);
        // No, and every answer the question does not offer.
        for says in [Verdict::Refuse, Verdict::ForPane, Verdict::Always] {
            *setup.window.says.lock().unwrap() = says;
            for tool in &calls {
                let answer = call(&setup, tool.clone()).await;
                assert_eq!(code_of(&answer), RefusalCode::NotConfirmed, "{way} {says:?}");
            }
        }
        assert_eq!(resumes(&setup.window.carried()), 0, "{way}");
        // Each of those calls was put to the user, with once and no.
        let asked = setup.window.questions();
        assert_eq!(asked.len(), 3 * calls.len(), "{way}");
        assert!(asked.iter().all(|(_, offer)| *offer == Offer::Once), "{way}");

        // A yes resumes once, and the next call is asked again.
        *setup.window.says.lock().unwrap() = Verdict::Once;
        for tool in &calls {
            for _ in 0..2 {
                let answer = call(&setup, tool.clone()).await;
                assert!(matches!(answer, ServerMessage::Resumed { .. }), "{way} {answer:?}");
            }
        }
        assert_eq!(setup.window.questions().len(), 5 * calls.len(), "{way}");
        assert_eq!(resumes(&setup.window.carried()), 2 * calls.len(), "{way}");
        // No entry of the log names a rule, a permission or a mode.
        assert!(
            setup.log.entries().iter().all(|entry| entry.allowed_by.is_none()),
            "{way}"
        );
    }
}

// Fails if `Tool::level` in mimir-proto gives `list_agent_sessions`
// another level than read, or `resume_agent_session` another than run.
#[tokio::test]
async fn each_of_the_two_needs_its_level_and_says_which() {
    for (tool, needs) in [
        (list(PROFILE), Level::Read),
        (resume(PROFILE, PROJECT, SESSION), Level::Run),
    ] {
        let without = setup(Levels {
            read: needs != Level::Read,
            navigate: true,
            write: true,
            run: needs != Level::Run,
        });
        let answer = call(&without, tool.clone()).await;
        match answer {
            ServerMessage::Refused { code, level, .. } => {
                assert_eq!(code, RefusalCode::Level, "{tool:?}");
                assert_eq!(level, Some(needs), "{tool:?}");
            }
            other => panic!("{tool:?}: {other:?}"),
        }
        // Nothing reached the window, not even the look at the sessions.
        assert_eq!(without.window.carried(), Vec::<Tool>::new());
        assert_eq!(without.window.looks(), 0);
        assert!(without.window.questions().is_empty());
    }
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
        assert_eq!(setup.window.looks(), 0, "{tool:?}");
        assert!(setup.window.questions().is_empty(), "{tool:?}");
        let entries = setup.log.entries();
        let last = entries.last().expect("an entry");
        assert_eq!(last.outcome, AuditOutcome::Refused(RefusalCode::Barred));
        assert_eq!(last.profile.as_deref(), Some(PROFILE));
    }
}

// Fails if the arm for `Tool::ListAgentSessions | Tool::ResumeAgentSession`
// is taken out of `valid` in `src/access.rs`, or if `wrong_in` in
// `src/access/past_sessions.rs` drops one of its checks.
#[tokio::test]
async fn a_call_that_names_no_session_in_its_form_is_refused_before_anyone_hears_of_it() {
    let long = "a".repeat(300);
    let long = long.as_str();
    let mut wrong = vec![
        // The profile: an id or the word for this machine.
        list("Build box"),
        list(""),
        list("../local"),
        resume("somewhere", PROJECT, SESSION),
    ];
    for project in ["", ".", "..", "../x", "a/b", "a;b", "$(id)", "a b", "a\nb", long] {
        wrong.push(resume(THIS_MACHINE, project, SESSION));
    }
    for session in [
        "",
        "short",
        "-0b7d1c9e",
        "--dangerously-skip-permissions",
        "0b7d1c9e;reboot",
        "0b7d1c9e\nreboot",
        "0b7d1c9e\rreboot",
        "$(id)-0000",
        "0b7d1c9e/../x",
        "0b7d1c9e.jsonl",
        long,
    ] {
        wrong.push(resume(THIS_MACHINE, PROJECT, session));
    }
    // A name no pane may have.
    wrong.push(Tool::ResumeAgentSession {
        profile: THIS_MACHINE.to_owned(),
        project: PROJECT.to_owned(),
        session: SESSION.to_owned(),
        name: Some("n".repeat(200)),
    });
    let calls = wrong.len();

    let setup = setup(ALL);
    for tool in wrong {
        let answer = call(&setup, tool.clone()).await;
        assert_eq!(code_of(&answer), RefusalCode::Invalid, "{tool:?}");
        // Nothing a client wrote is said back.
        let wire = serde_json::to_string(&answer).unwrap();
        assert!(!wire.contains("reboot") && !wire.contains("$(id)"), "{wire}");
    }

    assert_eq!(setup.window.carried(), Vec::<Tool>::new());
    assert_eq!(setup.window.looks(), 0);
    assert!(setup.window.questions().is_empty());
    assert_eq!(
        setup.log.outcomes(),
        vec![AuditOutcome::Refused(RefusalCode::Invalid); calls]
    );
}

// Fails if `Tool::ResumeAgentSession` is taken out of `reaches_machine` in
// `src/access.rs` (the question would offer "for this pane" and "always",
// and a yes could last), or out of `is_ruleable`'s list of exceptions.
#[tokio::test]
async fn resuming_is_asked_every_time_with_once_and_no_on_a_host_and_here() {
    for profile in [PROFILE, THIS_MACHINE] {
        let setup = setup(ALL);
        let tool = resume(profile, PROJECT, SESSION);

        let first = call(&setup, tool.clone()).await;
        let second = call(&setup, tool.clone()).await;

        let expected = ServerMessage::Resumed {
            id: ID,
            pane: OPENED,
            typed: true,
            was_open: false,
        };
        assert_eq!(first, expected, "{profile}");
        assert_eq!(second, expected, "{profile}");
        // A yes holds for one call.
        let questions = setup.window.questions();
        assert_eq!(questions.len(), 2, "{profile}");
        for (question, offer) in &questions {
            assert_eq!(question.tool, tool, "{profile}");
            assert_eq!(*offer, Offer::Once, "{profile}");
        }
        assert_eq!(setup.window.carried(), [tool.clone(), tool], "{profile}");

        // An answer the question did not offer is no.
        for lasting in [Verdict::ForPane, Verdict::Always] {
            let setup = self::setup(ALL);
            *setup.window.says.lock().unwrap() = lasting;
            let answer = call(&setup, resume(profile, PROJECT, SESSION)).await;
            assert_eq!(code_of(&answer), RefusalCode::NotConfirmed, "{lasting:?}");
            assert_eq!(setup.window.carried(), Vec::<Tool>::new(), "{lasting:?}");
        }
    }
}

// Fails if `Gate::permission_for` in `src/access.rs` lets
// `Tool::ResumeAgentSession` through with the switch SSH of the developer
// mode, or if `is_ruleable` takes `resume_agent_session`.
#[tokio::test]
async fn no_rule_and_no_mode_resumes_a_session_without_the_users_yes() {
    let setup = setup(ALL);
    let data = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(data.path()).unwrap());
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
    *setup.window.says.lock().unwrap() = Verdict::Refuse;

    for profile in [PROFILE, THIS_MACHINE] {
        let answer = call(&setup, resume(profile, PROJECT, SESSION)).await;
        assert_eq!(code_of(&answer), RefusalCode::NotConfirmed, "{profile}");
    }

    assert_eq!(setup.window.questions().len(), 2);
    assert_eq!(setup.window.carried(), Vec::<Tool>::new());
    assert!(setup
        .log
        .entries()
        .iter()
        .all(|entry| entry.allowed_by.is_none()));
}

// Fails if `Record::of` in `src/access.rs` no longer takes the profile of
// the two tools, if `names_at_creation` no longer names
// `Tool::ResumeAgentSession`, or if anything of a call but its fixed words
// is put into an entry.
#[tokio::test]
async fn the_log_holds_the_profile_and_nothing_of_the_session() {
    let setup = setup(ALL);

    call(&setup, list(PROFILE)).await;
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
                entry.named,
                entry.outcome,
            )
        })
        .collect();
    let (allowed, done) = (AuditOutcome::Allowed, AuditOutcome::Done);
    assert_eq!(
        told,
        [
            ("list_agent_sessions", Some(1), Some(PROFILE), false, allowed),
            ("list_agent_sessions", Some(1), Some(PROFILE), false, done),
            ("resume_agent_session", Some(4), Some(PROFILE), false, allowed),
            ("resume_agent_session", Some(4), Some(PROFILE), false, done),
            // This machine is no profile; the name is marked, never kept.
            ("resume_agent_session", Some(4), None, true, allowed),
            ("resume_agent_session", Some(4), None, true, done),
        ]
    );
    for entry in &entries {
        assert_eq!(entry.pane, None);
        let printed = format!("{entry:?}");
        for kept_out in [PROJECT, SESSION, "resumed work", "home-u"] {
            assert!(!printed.contains(kept_out), "{kept_out}: {printed}");
        }
    }
    // Nor does printing what the window answered say which sessions.
    let printed = format!("{:?}", two_sessions());
    assert!(!printed.contains(PROJECT) && !printed.contains(SESSION), "{printed}");
}

// Fails if the look at the sessions (`past_session_there` in
// `Gate::decide`, `src/access.rs`) is moved behind the entry of the log
// and carried out through `carry_out`, or if a call goes on without its
// entry.
#[tokio::test]
async fn without_the_log_nothing_is_asked_and_nothing_is_resumed() {
    let setup = setup(ALL);
    *setup.log.fails.lock().unwrap() = true;

    for tool in [list(THIS_MACHINE), resume(THIS_MACHINE, PROJECT, SESSION)] {
        let answer = call(&setup, tool.clone()).await;
        assert_eq!(code_of(&answer), RefusalCode::Busy, "{tool:?}");
    }

    assert_eq!(setup.window.carried(), Vec::<Tool>::new());
    assert!(setup.window.questions().is_empty());
}

// Fails if `past_session_there` in `src/access/past_sessions.rs` passes a
// refusal of the window on as anything but a refusal, or resumes where the
// host could not be asked.
#[tokio::test]
async fn a_host_that_cannot_be_asked_has_no_session_to_resume() {
    let missing = refusal_for_a_missing_session().await;
    let setup = setup(ALL);
    setup.window.lists(Ok(Carried::AgentSessions {
        connected: false,
        readable: false,
        sessions: Vec::new(),
        more: 0,
        marks_unknown: false,
    }));

    let told = call(&setup, list(PROFILE)).await;
    assert_eq!(
        told,
        ServerMessage::AgentSessions {
            id: ID,
            connected: false,
            readable: false,
            sessions: Vec::new(),
            more: false,
            marks_unknown: false,
        }
    );
    let answer = call(&setup, resume(PROFILE, PROJECT, SESSION)).await;
    assert_eq!(answer, missing);

    // A window that refuses the look refuses the call.
    setup.window.lists(Err(Refusal {
        code: RefusalCode::Busy,
        message: "the core did not answer".to_owned(),
    }));
    let answer = call(&setup, resume(PROFILE, PROJECT, SESSION)).await;
    assert_eq!(code_of(&answer), RefusalCode::Busy);
    assert!(setup.window.questions().is_empty());
    assert!(!setup
        .window
        .carried()
        .iter()
        .any(|tool| matches!(tool, Tool::ResumeAgentSession { .. })));
}
