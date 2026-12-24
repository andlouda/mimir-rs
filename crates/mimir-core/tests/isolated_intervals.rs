//! Marking by what changed during an isolation, and what is owed while
//! the vault is locked, through the core with a vault and a store of its
//! own (`docs/SPEC.md`, "Vermerk: lief isoliert"; findings R3-H1, R3-H3
//! and R3-M4 of the review of the third round).
//!
//! Above each test stands the line of the program to revert to see it
//! fail. The host and the helpers are those of `tests/past_sessions.rs`.

#![allow(dead_code, unused_imports)]

include!("support/past_sessions.rs");

use mimir_core::hook_server::HookListener;
use mimir_proto::{IsolatedPaneRecord, MarksUnknown, SecretText};

const MASTER: &str = "not-a-real-master-password";
const NEW: &str = "33333333-2222-4333-8444-555555555555";

/// A core on the made-up host that keeps its data, its vault and its log
/// below `state`, as it finds them.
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

async fn done(core: &Core, request: Request) {
    let answer = timeout(PATIENCE, core.request(request)).await.expect("an answer");
    assert_eq!(answer, Response::Done);
}

fn master() -> SecretText {
    SecretText::new(MASTER.to_owned())
}

async fn isolate(core: &Core, pane: PaneId, isolated: bool) {
    done(core, Request::SealRecord { pane, isolated }).await;
}

async fn look_at_the_agents(core: &Core) {
    let found = timeout(PATIENCE, core.request(Request::Agents {})).await;
    assert!(matches!(found, Ok(Response::Agents { .. })), "{found:?}");
}

/// What a client is told of this machine: the ids, and whether the marks
/// could not be told.
async fn told_a_client(core: &Core) -> (Vec<String>, bool) {
    let asked = core.send_for_client(Request::AgentSessions { profile: None });
    match timeout(PATIENCE, asked).await.expect("an answer") {
        Response::AgentSessions {
            sessions,
            marks_unknown,
            marks_why,
            ..
        } => {
            // Why is never a client's to know.
            assert_eq!(marks_why, None);
            let ids = sessions.into_iter().map(|session| session.session).collect();
            (ids, marks_unknown)
        }
        other => panic!("no list: {other:?}"),
    }
}

/// The user's own list: the ids that carry the mark, and why the marks
/// cannot be told, if they cannot.
async fn shown_to_the_user(core: &Core) -> (Vec<String>, Option<MarksUnknown>) {
    let asked = core.request(Request::AgentSessions { profile: None });
    match timeout(PATIENCE, asked).await.expect("an answer") {
        Response::AgentSessions {
            sessions,
            marks_why,
            ..
        } => {
            let marked = sessions
                .into_iter()
                .filter(|session| session.ran_isolated)
                .map(|session| session.session)
                .collect();
            (marked, marks_why)
        }
        other => panic!("no list: {other:?}"),
    }
}

async fn until<F, Fut>(what: &str, holds: F)
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let waiting = async {
        while !holds().await {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    timeout(PATIENCE, waiting)
        .await
        .unwrap_or_else(|_| panic!("never: {what}"));
}

async fn pane_records(core: &Core) -> Vec<IsolatedPaneRecord> {
    let asked = core.request(Request::IsolatedPaneRecords {});
    match timeout(PATIENCE, asked).await.expect("an answer") {
        Response::IsolatedPaneRecords { records, more } => {
            assert!(!more);
            records
        }
        other => panic!("no records: {other:?}"),
    }
}

fn write(home: &Path, id: &str, text: &str, modified_s: u64) {
    let content = typed("/home/u/proj", text);
    write_session(home, PROJECT, &format!("{id}.jsonl"), content.as_bytes(), modified_s);
}

/// Two sessions on the machine, a pane with a shell and no agent the core
/// finds, isolated, with the first listing of the machine taken.
async fn an_isolated_shell(home: &Path, state: &Path) -> (Arc<Scripted>, Core, PaneId) {
    write(home, OLDER, "one", 100);
    write(home, ID, "two", 200);
    let host = Scripted::at(home);
    let core = core_below(&host, state, "hooks.sock");
    done(&core, Request::SetUpVault { master: master() }).await;
    let pane = open_pane(&core).await;
    isolate(&core, pane, true).await;
    until("the first listing", || async { told_a_client(&core).await.0.len() == 2 }).await;
    (host, core, pane)
}

// Finding R3-H3. Fails if the core marks only a session it could attribute
// to the pane (`Told::scope` taken for "nothing" where no agent was
// found), or takes no last step when the pane goes (`forget_pane` in
// `src/core.rs` no longer calls `isolation_changed(pane, false)`).
#[tokio::test]
async fn what_changed_while_a_pane_was_isolated_is_marked_whoever_wrote_it() {
    let home = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let (_host, core, pane) = an_isolated_shell(home.path(), state.path()).await;

    // No agent is found in the pane; a session is written on all the same.
    write(home.path(), ID, "two, and on", 300);
    // Before any round: a client is not told of it already.
    assert_eq!(told_a_client(&core).await.0, [OLDER]);
    look_at_the_agents(&core).await;
    until("the session that changed is marked", || async {
        shown_to_the_user(&core).await.0 == [ID]
    })
    .await;

    // A session begun right before the pane is closed, with no round in
    // between: the last step of the pane marks it.
    write(home.path(), NEW, "three", 400);
    done(&core, Request::ClosePane { pane }).await;
    until("the last session is marked", || async {
        shown_to_the_user(&core).await.0 == [NEW, ID]
    })
    .await;

    // What did not change is told to a client as before, also now.
    assert_eq!(told_a_client(&core).await, (vec![OLDER.to_owned()], false));
    core.stop().await;
}

// Finding R3-H1. Fails if what is to be marked while the vault is locked
// is replaced by what comes later or dropped when the pane goes
// (`IsolatedRecords::owe` no longer merging), or if the core says "known"
// before it is written (`settle` no longer answering `Owed`).
#[tokio::test]
async fn nothing_that_ran_isolated_is_lost_while_the_vault_is_locked() {
    let home = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let (_host, core, pane) = an_isolated_shell(home.path(), state.path()).await;
    done(&core, Request::LockVault {}).await;

    // The session of the pane is written on; then another one begins; then
    // the pane goes. Each step finds the vault locked.
    write(home.path(), ID, "two, and on", 300);
    look_at_the_agents(&core).await;
    write(home.path(), NEW, "three", 400);
    look_at_the_agents(&core).await;
    done(&core, Request::ClosePane { pane }).await;
    let (ids, unknown) = told_a_client(&core).await;
    assert!(ids.is_empty() && unknown, "{ids:?}");
    assert_eq!(shown_to_the_user(&core).await.1, Some(MarksUnknown::VaultLocked));

    done(&core, Request::UnlockVault { master: master() }).await;

    // Both are marked, whatever a client asks first.
    until("a client is told the rest", || async {
        told_a_client(&core).await == (vec![OLDER.to_owned()], false)
    })
    .await;
    assert_eq!(shown_to_the_user(&core).await, (vec![NEW.to_owned(), ID.to_owned()], None));
    core.stop().await;
}

// Finding R3-H1, beyond the run. Fails if a run that ends with something
// unmarked leaves nothing behind that the next one finds (the entry of
// the pane written as resolved, or not at all), or if the next run tells a
// client the sessions of that machine before it has marked what changed
// (`Known::owed_on` no longer asked in `Asking::told`).
#[tokio::test]
async fn a_run_that_ends_with_the_vault_locked_leaves_the_next_one_what_to_mark() {
    let home = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    {
        let (_host, core, _pane) = an_isolated_shell(home.path(), state.path()).await;
        done(&core, Request::LockVault {}).await;
        write(home.path(), ID, "two, and on", 300);
        look_at_the_agents(&core).await;
        // The run ends with the pane isolated and the vault locked.
        core.stop().await;
    }

    let host = Scripted::at(home.path());
    let core = core_below(&host, state.path(), "hooks-2.sock");
    // Locked: nothing is told, as ever.
    assert!(told_a_client(&core).await.1);
    // The entry of the pane is there to read all the same, without
    // anything of the pane and with no word on its seal.
    let records = pane_records(&core).await;
    assert_eq!(records.len(), 1);
    assert_eq!((records[0].profile.as_deref(), records[0].until_ms), (None, None));
    assert!(!records[0].sealed);

    done(&core, Request::UnlockVault { master: master() }).await;

    // Open, and the entry not resolved yet: still nothing for a client,
    // until what changed since the time the entry carries is marked.
    until("the open entry is resolved", || async {
        told_a_client(&core).await == (vec![OLDER.to_owned()], false)
    })
    .await;
    assert_eq!(shown_to_the_user(&core).await, (vec![ID.to_owned()], None));
    core.stop().await;
}

// Finding R3-M4. Fails if `State::isolation_request` in
// `src/core/isolated.rs` answers a client, if the entry of a pane holds
// anything of the pane, or if the end of an isolation is not written into
// it.
#[tokio::test]
async fn the_user_reads_which_pane_ran_isolated_and_a_client_does_not() {
    let home = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let (_host, core, pane) = an_isolated_shell(home.path(), state.path()).await;

    let by_client = core.send_for_client(Request::IsolatedPaneRecords {}).await;
    assert_eq!(code_of(&by_client), Some(ErrorCode::Invalid), "{by_client:?}");
    let records = pane_records(&core).await;
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!((record.pane, record.profile.as_deref()), (pane, None));
    assert_eq!(record.held_in.as_deref(), Some("pane-1"));
    assert_eq!((record.until_ms, record.lifted_ms), (None, None));
    assert_eq!(record.id.len(), 32);

    write(home.path(), ID, "two, and on", 300);
    isolate(&core, pane, false).await;
    until("the end of the isolation is written", || async {
        pane_records(&core).await[0].until_ms.is_some()
    })
    .await;
    let ended = pane_records(&core).await.remove(0);
    assert_eq!(ended.id, record.id);
    assert!(ended.sealed);
    assert!(ended.until_ms >= Some(ended.since_ms));

    // Nothing out of the pane lies in what Mimir keeps in the open: the
    // entry is a file of the store.
    let entry = state.path().join("data/isolated_pane").join(format!("{}.json", ended.id));
    let written = std::fs::read_to_string(entry).unwrap();
    for word in [ID, OLDER, PROJECT, "proj"] {
        assert!(!written.contains(word), "{word}");
    }
    core.stop().await;
}
