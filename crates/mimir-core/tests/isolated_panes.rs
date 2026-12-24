//! The panes that ran isolated and the earlier sessions of their agents,
//! through the core with a vault of its own (`docs/SPEC.md`, "Vermerk: lief
//! isoliert"): what a client of the control interface is told and may
//! resume, what the user sees, and that only the user lifts a mark.
//!
//! Above each test stands the line of the program to revert to see it
//! fail. The host and the helpers are those of `tests/past_sessions.rs`.

#![allow(dead_code, unused_imports)]

include!("support/past_sessions.rs");

use mimir_core::hook_server::HookListener;
use mimir_proto::SecretText;

const MASTER: &str = "not-a-real-master-password";

/// A core on the made-up host that keeps its data, its vault and its log
/// below `state`, with the vault set up and open.
async fn core_with_vault(host: &Arc<Scripted>, state: &Path) -> Core {
    let core = core_below(host, state, "hooks.sock");
    let master = SecretText::new(MASTER.to_owned());
    let set_up = timeout(PATIENCE, core.request(Request::SetUpVault { master })).await;
    assert_eq!(set_up.expect("an answer"), Response::Done);
    core
}

/// A core on the made-up host that keeps its data, its vault and its log
/// below `state`, as it finds them: a second run finds what the first
/// left, with its vault locked.
fn core_below(host: &Arc<Scripted>, state: &Path, socket: &str) -> Core {
    std::fs::create_dir_all(state.join("data")).unwrap();
    std::fs::create_dir_all(state.join("audit")).unwrap();
    let hooks = HookListener::bind(&state.join(socket), &state.join("audit"))
        .expect("a socket for hooks, and with it a log");
    let options = CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(state.join("data")),
        vault: Some(state.join("vault")),
        hooks: Some(hooks),
        ..CoreOptions::default()
    };
    let (core, mut events) = Core::start_on(options, host.clone());
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    core
}

async fn unlock(core: &Core) {
    let master = SecretText::new(MASTER.to_owned());
    let opened = timeout(PATIENCE, core.request(Request::UnlockVault { master })).await;
    assert_eq!(opened.expect("an answer"), Response::Done);
}

/// Writes [`ID`] anew, larger and later than any file before: the agent
/// of the pane went on in its session.
fn the_agent_writes(home: &Path, modified_s: u64) {
    let content = typed("/home/u/proj", "hello") + &typed("/home/u/proj", "and more");
    write_session(home, PROJECT, &format!("{ID}.jsonl"), content.as_bytes(), modified_s);
}

/// Waits until a client is told exactly these sessions: what the core
/// does for an isolated pane, it does away from its own task.
async fn until_a_client_is_told(core: &Core, ids: &[&str]) {
    let told = async {
        loop {
            if told_a_client(core).await.0 == ids {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    timeout(PATIENCE, told).await.expect("the client's list");
}

/// What a client is told of the sessions of this machine: the ids, how
/// many more, and whether the marks could not be told.
async fn told_a_client(core: &Core) -> (Vec<String>, u32, bool) {
    let asked = core.send_for_client(Request::AgentSessions { profile: None });
    match timeout(PATIENCE, asked).await.expect("an answer") {
        Response::AgentSessions {
            sessions,
            more,
            marks_unknown,
            ..
        } => {
            // Nothing out of a file, and nothing of the mark.
            for session in &sessions {
                assert_eq!(session.directory, None);
                assert_eq!(session.last_prompt, None);
                assert_eq!(session.resume_line, None);
                assert!(!session.ran_isolated);
            }
            let ids = sessions.into_iter().map(|session| session.session).collect();
            (ids, more, marks_unknown)
        }
        other => panic!("no list: {other:?}"),
    }
}

/// The user's own list: each id with whether it ran isolated, and whether
/// the marks could not be told.
async fn shown_to_the_user(core: &Core) -> (Vec<(String, bool)>, bool) {
    let asked = core.request(Request::AgentSessions { profile: None });
    match timeout(PATIENCE, asked).await.expect("an answer") {
        Response::AgentSessions {
            sessions,
            marks_unknown,
            ..
        } => (
            sessions
                .into_iter()
                .map(|session| (session.session, session.ran_isolated))
                .collect(),
            marks_unknown,
        ),
        other => panic!("no list: {other:?}"),
    }
}

/// Two sessions in `/home/u/proj`, [`ID`] the newer, and Claude Code (41)
/// below the shell of the pane, working there; the pane isolated, the
/// first listing of the machine taken, [`ID`] written on by the agent
/// since, and one round over the agents done.
///
/// (Changed with the finding R3-H3: a session is marked because it changed
/// while its pane was isolated, not because the core attributed it. So the
/// file is written again after the isolation began.)
async fn an_isolated_pane_with_an_agent(home: &Path, state: &Path) -> (Arc<Scripted>, Core, PaneId) {
    let content = typed("/home/u/proj", "hello");
    write_session(home, PROJECT, &format!("{OLDER}.jsonl"), content.as_bytes(), 100);
    write_session(home, PROJECT, &format!("{ID}.jsonl"), content.as_bytes(), 200);
    let host = Scripted::at(home);
    *host.processes.lock().unwrap() = "40 1 -bash\n41 40 claude\n".to_owned();
    let core = core_with_vault(&host, state).await;
    let pane = open_pane(&core).await;
    isolate(&core, pane, true).await;
    // Until the first listing is there nothing of the machine is told.
    until_a_client_is_told(&core, &[ID, OLDER]).await;
    the_agent_writes(home, 300);
    look_at_the_agents(&core).await;
    (host, core, pane)
}

async fn look_at_the_agents(core: &Core) {
    let found = timeout(PATIENCE, core.request(Request::Agents {}))
        .await
        .expect("an answer");
    assert!(matches!(found, Response::Agents { .. }), "{found:?}");
}

/// Waits until the user's list says of [`ID`] that it ran isolated: the
/// record is written away from the core.
async fn until_marked(core: &Core) {
    let marked = async {
        loop {
            let (sessions, _) = shown_to_the_user(core).await;
            if sessions.contains(&(ID.to_owned(), true)) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    timeout(PATIENCE, marked).await.expect("the session is marked");
}

fn lift(session: &str) -> Request {
    Request::LiftIsolatedMark {
        profile: None,
        project: PROJECT.to_owned(),
        session: session.to_owned(),
    }
}

/// Every file below a directory, as bytes.
fn files_below(directory: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    let mut left = vec![directory.to_owned()];
    while let Some(next) = left.pop() {
        for entry in std::fs::read_dir(&next).unwrap().flatten() {
            let path = entry.path();
            match entry.metadata() {
                Ok(metadata) if metadata.is_dir() => left.push(path),
                Ok(metadata) if metadata.is_file() => {
                    let bytes = std::fs::read(&path).unwrap_or_default();
                    found.push((path, bytes));
                }
                _ => {}
            }
        }
    }
    found
}

fn holds(bytes: &[u8], text: &str) -> bool {
    bytes.windows(text.len()).any(|window| window == text.as_bytes())
}

// Fails if `Asking::told` in `src/core/past_sessions.rs` tells a client a
// session the record marks (drop `!marked(session)`), or if the core no
// longer writes the session of an isolated pane into the record
// (`agents_looked_at` in `agents_found` of `src/core.rs`): the mark has to
// hold after the isolation and after the pane.
#[tokio::test]
async fn a_session_that_ran_isolated_stays_kept_from_clients_after_the_isolation() {
    let home = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let (_host, core, pane) = an_isolated_pane_with_an_agent(home.path(), state.path()).await;

    // While the pane is isolated: every session but its own, and that
    // there is more.
    let (ids, more, unknown) = told_a_client(&core).await;
    assert_eq!(ids, [OLDER]);
    assert!(more > 0 && !unknown);
    until_marked(&core).await;
    // The user sees every session, the marked one with its mark.
    let (own, unknown) = shown_to_the_user(&core).await;
    assert_eq!(own, [(ID.to_owned(), true), (OLDER.to_owned(), false)]);
    assert!(!unknown);

    // The isolation is lifted, then the pane goes: the mark stays.
    isolate(&core, pane, false).await;
    assert_eq!(told_a_client(&core).await.0, [OLDER]);
    let closed = core.request(Request::ClosePane { pane }).await;
    assert_eq!(closed, Response::Done);
    assert_eq!(told_a_client(&core).await.0, [OLDER]);
    assert_eq!(shown_to_the_user(&core).await.0[0], (ID.to_owned(), true));

    // Nothing out of the pane lies anywhere in what Mimir keeps: neither
    // the id of the session nor the name of its project.
    for (path, bytes) in files_below(state.path()) {
        assert!(!holds(&bytes, ID) && !holds(&bytes, PROJECT), "{path:?}");
    }
    core.stop().await;
}

// Fails if `State::type_resume` types for a client without asking
// `lets_resume` (drop the check in the block `asked`): a client would
// resume a session that ran isolated, with the user's yes to a question
// that cannot say so.
#[tokio::test]
async fn a_client_resumes_no_session_that_ran_isolated_and_any_other() {
    let home = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let (host, core, pane) = an_isolated_pane_with_an_agent(home.path(), state.path()).await;
    until_marked(&core).await;
    isolate(&core, pane, false).await;
    // A second pane, with a shell and nothing else, for the client.
    *host.processes.lock().unwrap() = "40 1 -bash\n".to_owned();
    look_at_the_agents(&core).await;
    // Each time with the line its user would have been shown.
    let for_client = |session: &str| {
        core.send_for_client(resuming(pane, PROJECT, session, Some(&line_of(session))))
    };

    let marked = timeout(PATIENCE, for_client(ID)).await.expect("an answer");
    assert_eq!(code_of(&marked), Some(ErrorCode::Invalid), "{marked:?}");
    // The same answer as for a session that is not there.
    let missing = for_client("99999999-2222-4333-8444-555555555555").await;
    assert_eq!(marked, missing);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!screen_of(&core, pane).await.contains("claude"));

    // The session that never ran isolated is typed and sent for it.
    let other = timeout(PATIENCE, for_client(OLDER)).await.expect("an answer");
    assert_eq!(other, Response::Done);
    screen_shows(&core, pane, &format!("claude --resume {OLDER}")).await;
    // The user's own resume takes the marked one too: it is their session.
    assert_eq!(type_resume(&core, pane, PROJECT, ID).await, Response::Done);
    core.stop().await;
}

// Fails if `State::lift_isolated_mark` in `src/core/isolated.rs` lifts for
// a client (drop `stamp.is_client()`), lifts the mark of a session an
// isolated pane shows, lifts without the entry of the log, or writes the
// session into that entry.
#[tokio::test]
async fn only_the_user_lifts_a_mark_and_the_log_says_so_first() {
    let home = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let (_host, core, pane) = an_isolated_pane_with_an_agent(home.path(), state.path()).await;
    until_marked(&core).await;

    // Not a client, whatever it names.
    let by_client = core.send_for_client(lift(ID)).await;
    assert_eq!(code_of(&by_client), Some(ErrorCode::Invalid), "{by_client:?}");
    // Not while the pane that shows it is isolated.
    let shown = core.request(lift(ID)).await;
    assert_eq!(code_of(&shown), Some(ErrorCode::Invalid), "{shown:?}");
    // Not a name that is none.
    for hostile in ["../x", "a;b", "", "--help"] {
        let answer = core.request(lift(hostile)).await;
        assert_eq!(code_of(&answer), Some(ErrorCode::Invalid), "{hostile:?}");
    }
    assert_eq!(told_a_client(&core).await.0, [OLDER]);

    isolate(&core, pane, false).await;
    let lifted = timeout(PATIENCE, core.request(lift(ID))).await.expect("an answer");
    assert_eq!(lifted, Response::Done);

    // Now a client is told of it, and the user's list shows no mark.
    assert_eq!(told_a_client(&core).await.0, [ID, OLDER]);
    assert_eq!(shown_to_the_user(&core).await.0[0], (ID.to_owned(), false));
    // The log has the entry, by the user, and names no session.
    let log: Vec<u8> = files_below(&state.path().join("audit"))
        .into_iter()
        .flat_map(|(_, bytes)| bytes)
        .collect();
    assert!(holds(&log, "\"tool\":\"isolated_mark_lifted\""));
    assert!(holds(&log, "\"role\":\"user\""));
    assert!(!holds(&log, ID) && !holds(&log, PROJECT));
    // A session without a mark is done already.
    assert_eq!(core.request(lift(OLDER)).await, Response::Done);
    core.stop().await;
}

// Fails if `Asking::told` tells a client anything while the record cannot
// be read (drop `sessions.clear()`), or sets a mark it cannot know; or if
// `IsolatedRecords::read` in `src/isolated_panes.rs` takes a locked vault
// for one that keeps nothing.
#[tokio::test]
async fn with_the_vault_locked_a_client_is_told_nothing_and_resumes_nothing() {
    let home = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let (_host, core, pane) = an_isolated_pane_with_an_agent(home.path(), state.path()).await;
    until_marked(&core).await;
    isolate(&core, pane, false).await;
    assert_eq!(core.request(Request::LockVault {}).await, Response::Done);

    let (ids, more, unknown) = told_a_client(&core).await;
    assert!(ids.is_empty() && unknown, "{ids:?}");
    assert!(more > 0);
    let resumed = core
        .send_for_client(resuming(pane, PROJECT, OLDER, Some(&line_of(OLDER))))
        .await;
    assert_eq!(code_of(&resumed), Some(ErrorCode::Invalid), "{resumed:?}");
    // The user's page works, shows no mark and says that it cannot tell;
    // and nothing is lifted.
    let (own, unknown) = shown_to_the_user(&core).await;
    assert_eq!(own, [(ID.to_owned(), false), (OLDER.to_owned(), false)]);
    assert!(unknown);
    let lifted = core.request(lift(ID)).await;
    assert_eq!(code_of(&lifted), Some(ErrorCode::Locked), "{lifted:?}");

    // Opened again, everything is as it was kept.
    unlock(&core).await;
    assert_eq!(told_a_client(&core).await, (vec![OLDER.to_owned()], 1, false));
    core.stop().await;
}

// Fails if the head of the marks that is gone from the vault is taken for
// "none yet" (`HEAD_NAME` taken out of `crate::secrets::OWN_SECRETS`, or
// `marks::read` answering an error of the vault with no marks): whoever
// deletes the file would give clients the sessions back. (The name of the
// file changed with the finding R3-H2: the marks lie in pieces now.)
#[tokio::test]
async fn a_record_deleted_from_the_vault_unhides_nothing() {
    let home = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let (_host, core, pane) = an_isolated_pane_with_an_agent(home.path(), state.path()).await;
    until_marked(&core).await;
    isolate(&core, pane, false).await;

    let mut deleted = 0;
    for (path, _) in files_below(&state.path().join("vault")) {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name == "sessions.isolated-marks.json" {
            std::fs::remove_file(&path).unwrap();
            deleted += 1;
        }
    }
    assert_eq!(deleted, 1, "the head of the marks is one file of the vault");

    let (ids, _, unknown) = told_a_client(&core).await;
    assert!(ids.is_empty() && unknown, "{ids:?}");
    let (own, unknown) = shown_to_the_user(&core).await;
    assert_eq!(own.len(), 2);
    assert!(unknown);
    core.stop().await;
}

async fn isolate(core: &Core, pane: PaneId, isolated: bool) {
    let told = core.request(Request::SealRecord { pane, isolated }).await;
    assert_eq!(told, Response::Done);
}

// Fails if `State::type_resume` no longer looks at who asks
// (`stamp.is_client()` taken out of `kept_from_asker`), or if the core no
// longer notes an isolation it is told (`isolation_changed` in the arm of
// `Request::SealRecord` in `src/core.rs`): finding RS-3.
#[tokio::test]
async fn for_a_client_nothing_is_typed_into_an_isolated_pane() {
    let home = tempfile::tempdir().unwrap();
    write_session(
        home.path(),
        PROJECT,
        &format!("{ID}.jsonl"),
        typed("/home/u/proj", "hello").as_bytes(),
        100,
    );
    let host = Scripted::at(home.path());
    let state = tempfile::tempdir().unwrap();
    let core = core_with_vault(&host, state.path()).await;
    let pane = open_pane(&core).await;
    let asked = || resuming(pane, PROJECT, ID, Some(&line_of(ID)));
    isolate(&core, pane, true).await;

    // The same answer as for a pane that is not there.
    let answer = core.send_for_client(asked()).await;
    assert_eq!(code_of(&answer), Some(ErrorCode::UnknownPane), "{answer:?}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!screen_of(&core, pane).await.contains("claude"));

    // Once the user has lifted the isolation, a client's request types.
    isolate(&core, pane, false).await;
    assert_eq!(core.send_for_client(asked()).await, Response::Done);
    screen_shows(&core, pane, "claude --resume").await;
    core.stop().await;
}

// Fails if `State::type_resume` loses the look right before the line is
// sent (the second `kept_from_asker()`): a pane the user isolates while
// the host is asked would get the line all the same (finding RS-3).
#[tokio::test]
async fn a_pane_isolated_while_the_host_is_asked_gets_no_line_from_a_client() {
    let home = tempfile::tempdir().unwrap();
    write_session(
        home.path(),
        PROJECT,
        &format!("{ID}.jsonl"),
        typed("/home/u/proj", "hello").as_bytes(),
        100,
    );
    let host = Scripted::at(home.path());
    let state = tempfile::tempdir().unwrap();
    let core = core_with_vault(&host, state.path()).await;
    let pane = open_pane(&core).await;
    // No clock: the reading of the session file says when it has begun
    // and goes on at the test's word.
    let (reading, go_on) = host.hold_next_read();

    let typing = core.send_for_client(resuming(pane, PROJECT, ID, Some(&line_of(ID))));
    // The request is in the core and waits for the host; now the user
    // isolates the pane.
    timeout(PATIENCE, reading).await.expect("the host is asked").unwrap();
    isolate(&core, pane, true).await;
    go_on.send(()).unwrap();
    let answer = timeout(PATIENCE, typing).await.expect("an answer");

    assert_eq!(code_of(&answer), Some(ErrorCode::UnknownPane), "{answer:?}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!screen_of(&core, pane).await.contains("claude"));
    core.stop().await;
}

// Fails if the user's own request is held to what holds for a client
// (`stamp.is_client()` taken out of `kept_from_asker`, the other way
// round): the user resumes into a pane of their own, isolated or not.
#[tokio::test]
async fn the_users_own_resume_types_into_an_isolated_pane() {
    let home = tempfile::tempdir().unwrap();
    write_session(
        home.path(),
        PROJECT,
        &format!("{ID}.jsonl"),
        typed("/home/u/proj", "hello").as_bytes(),
        100,
    );
    let host = Scripted::at(home.path());
    let core = core_on(&host);
    let pane = open_pane(&core).await;
    isolate(&core, pane, true).await;

    assert_eq!(type_resume(&core, pane, PROJECT, ID).await, Response::Done);
    screen_shows(&core, pane, "claude --resume").await;
    core.stop().await;
}
