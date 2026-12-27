//! The record of the agents through the core, on this machine and with
//! real processes ("Aufzeichnung der Agenten" in docs/SPEC.md).
//!
//! The pane runs a program of the test. When the test leaves an order in
//! its directory, that program starts this test binary with the one test
//! [`record_client`], which sends a line to the socket as
//! `mimir-hook record` would, with the socket and the mark of the pane. The
//! test then asks the core for the record as the window and as a client
//! would, isolates the pane, switches the level of this machine, deletes,
//! and looks into the log of hooks.

use std::future::Future;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use mimir_core::audit::AuditLog;
use mimir_core::hook_server::HookListener;
use mimir_core::{Core, CoreOptions};
use mimir_proto::{PaneId, RecordEntry, RecordLevel, RecordScope, Request, Response};
use serde_json::{json, Value};

const PATIENCE: Duration = Duration::from_secs(30);
const ORDER: &str = "MIMIR_TEST_RECORD_ORDER";

/// Not a test of its own: the program in the pane starts this test binary
/// with this test alone, and with [`ORDER`] in its environment, to send
/// one line as the recording hook would.
#[test]
fn record_client() {
    let Some(order) = std::env::var_os(ORDER) else {
        return;
    };
    let record: Value = serde_json::from_slice(&std::fs::read(order).unwrap()).unwrap();
    let socket = std::env::var_os("MIMIR_HOOK_SOCKET").expect("the pane has the socket");
    let mark = std::env::var("MIMIR_PANE_MARK").expect("the pane has a mark");
    // A check is a line of its own form; its answer is a verdict.
    let line = match record.get("check") {
        Some(check) => json!({"v": 3, "mark": mark, "check": check}),
        None => json!({"v": 1, "mark": mark, "record": record}),
    };
    let mut stream = UnixStream::connect(socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    writeln!(stream, "{line}").unwrap();
    stream.shutdown(std::net::Shutdown::Write).unwrap();
    let mut ack = [0_u8; 1];
    stream.read_exact(&mut ack).unwrap();
}

struct Places {
    _dir: tempfile::TempDir,
    work: PathBuf,
    socket: PathBuf,
    audit: PathBuf,
    record: PathBuf,
    data: PathBuf,
}

fn places() -> Places {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let work = root.join("work");
    std::fs::create_dir(&work).unwrap();
    let run = root.join("run");
    std::fs::create_dir(&run).unwrap();
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700)).unwrap();
    Places {
        _dir: dir,
        work,
        socket: run.join("hook.sock"),
        audit: root.join("audit"),
        record: root.join("record"),
        data: root.join("data"),
    }
}

fn program(places: &Places) -> PathBuf {
    let work = places.work.to_str().unwrap();
    let test = std::env::current_exe().unwrap();
    let test = test.to_str().unwrap();
    for text in [work, test] {
        assert!(!text.contains('\''), "{text}");
    }
    let script = format!(
        "(sleep 120; kill $$) &\n\
         while :; do\n\
         if [ -f '{work}/order' ]; then\n\
         mv '{work}/order' '{work}/taken'\n\
         {ORDER}='{work}/taken' '{test}' --exact record_client --test-threads=1 >/dev/null 2>&1\n\
         rm -f '{work}/taken'\n\
         fi\n\
         sleep 0.05\n\
         done\n"
    );
    let program = places.work.join("claude");
    std::fs::write(&program, script).unwrap();
    program
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < PATIENCE, "waited in vain: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Has the program of the pane send one line of the record and waits until
/// Mimir has answered it.
async fn send(places: &Places, record: Value) {
    let (order, taken) = (places.work.join("order"), places.work.join("taken"));
    let draft = places.work.join("order.draft");
    let free = || !order.exists() && !taken.exists();
    until("a free place for the order", free).await;
    std::fs::write(&draft, record.to_string()).unwrap();
    std::fs::rename(&draft, &order).unwrap();
    until("the order to be carried out", free).await;
}

async fn start(places: &Places) -> (Core, PaneId) {
    start_with(places, None).await
}

/// The same, with a vault at `vault` (not set up yet).
async fn start_with(places: &Places, vault: Option<PathBuf>) -> (Core, PaneId) {
    let hooks = HookListener::bind(&places.socket, &places.audit).expect("the socket is bound");
    let (core, mut events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(places.data.clone()),
        hooks: Some(hooks),
        record: Some(places.record.clone()),
        vault,
        ..CoreOptions::default()
    });
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    let program = program(places);
    let opened = core
        .request(Request::OpenPane {
            command: Some(vec!["/bin/sh".into(), program.to_str().unwrap().to_owned()]),
            directory: Some(places.work.to_str().unwrap().to_owned()),
            session: None,
            columns: 80,
            rows: 24,
        })
        .await;
    let Response::PaneOpened { pane } = opened else {
        panic!("no pane: {opened:?}");
    };
    (core, pane)
}

/// The record of a pane as the window (`for_client` false) or a client
/// gets it.
async fn read(core: &Core, pane: PaneId, for_client: bool) -> Vec<RecordEntry> {
    let asked = Request::ReadRecord {
        scope: RecordScope::Pane { pane },
        most: 1000,
        for_client,
    };
    match core.request(asked).await {
        Response::Record { entries, .. } => entries,
        other => panic!("no record: {other:?}"),
    }
}

/// Waits until the record of the pane, as the window gets it, has `count`
/// entries; the core writes away from its own task.
async fn record_has(core: &Core, pane: PaneId, count: usize) -> Vec<RecordEntry> {
    let started = Instant::now();
    loop {
        let entries = read(core, pane, false).await;
        if entries.len() >= count {
            return entries;
        }
        assert!(started.elapsed() < PATIENCE, "{entries:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn tool(command: &str) -> Value {
    json!({"event": "PostToolUse", "tool_name": "Bash", "subject": command, "duration_ms": 5})
}

fn all_bytes(path: &Path) -> String {
    let mut all = String::new();
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                all.push_str(&all_bytes(&path));
            } else if let Ok(bytes) = std::fs::read(&path) {
                all.push_str(&String::from_utf8_lossy(&bytes));
            }
        }
    }
    all
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_an_agent_did_is_recorded_for_its_pane_and_read_back() {
    let places = places();
    let (core, pane) = start(&places).await;

    // Recording is on by default for this machine: what was done.
    let Response::RecordStatus { status } = core.request(Request::RecordStatus {}).await else {
        panic!("no status");
    };
    assert_eq!(status.local, RecordLevel::Actions);
    assert!(!status.encrypted);
    assert_eq!(
        status.place.as_deref(),
        Some(places.record.to_str().unwrap())
    );

    send(&places, tool("cargo test")).await;
    send(
        &places,
        json!({"event": "UserPromptSubmit", "text": "hunter2-prompt"}),
    )
    .await;
    send(
        &places,
        json!({"event": "SubagentStop", "agent_id": "a1", "agent_type": "Explore", "text": "hunter2-answer"}),
    )
    .await;
    let entries = record_has(&core, pane, 2).await;
    let events: Vec<&str> = entries.iter().map(|entry| entry.event.as_str()).collect();
    assert_eq!(events, ["PostToolUse", "SubagentStop"]);
    assert_eq!(entries[0].subject.as_deref(), Some("cargo test"));
    assert_eq!(entries[0].pane, pane.0);
    assert!(!entries[0].from_host);
    // No prompt and no answer below their level, on disk neither.
    assert!(entries.iter().all(|entry| entry.text.is_none()));
    assert!(!all_bytes(&places.record).contains("hunter2"));

    // A client reads the same entries for a pane it may see.
    assert_eq!(read(&core, pane, true).await.len(), 2);

    // Every line is in the log of hooks, without anything it said.
    let log = AuditLog::open(&places.audit.join("hooks")).unwrap();
    let recorded: Vec<_> = log
        .recent(100)
        .unwrap()
        .entries
        .into_iter()
        .filter(|entry| entry.tool == "hook_record")
        .collect();
    assert_eq!(recorded.len(), 3);
    assert!(recorded.iter().all(|entry| entry.pane == Some(pane.0)));
    assert!(!all_bytes(&places.audit).contains("cargo test"));
    core.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_line_from_outside_any_pane_is_not_recorded() {
    let places = places();
    let (core, pane) = start(&places).await;
    // This process runs in no pane: whatever mark it claims, nothing is
    // proven, and nothing is kept.
    let mark = "fedcba9876543210fedcba9876543210";
    let line = json!({"v": 1, "mark": mark, "record": tool("forged")});
    let mut stream = UnixStream::connect(&places.socket).unwrap();
    stream.set_read_timeout(Some(PATIENCE)).unwrap();
    writeln!(stream, "{line}").unwrap();
    stream.shutdown(std::net::Shutdown::Write).unwrap();
    let mut ack = [0_u8; 1];
    stream.read_exact(&mut ack).unwrap();
    // A record line with a field too many is dropped whole.
    send(
        &places,
        json!({"event": "PostToolUse", "tool_name": "Bash", "env": {"HOME": "/x"}}),
    )
    .await;
    send(&places, tool("real")).await;
    let entries = record_has(&core, pane, 1).await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].subject.as_deref(), Some("real"));
    assert!(!all_bytes(&places.record).contains("forged"));
    core.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_isolated_pane_is_recorded_but_no_client_ever_reads_it() {
    let places = places();
    let (core, pane) = start(&places).await;
    send(&places, tool("before-isolation")).await;
    record_has(&core, pane, 1).await;

    // The window isolates the pane: the core hears it.
    let sealed = core
        .request(Request::SealRecord {
            pane,
            isolated: true,
            how: mimir_proto::IsolatedHow::User,
        })
        .await;
    assert_eq!(sealed, Response::Done);
    send(&places, tool("during-isolation")).await;
    let entries = record_has(&core, pane, 2).await;
    assert_eq!(entries.len(), 2, "recorded while isolated");
    assert!(read(&core, pane, true).await.is_empty());

    // Lifted: only what comes after reaches a client.
    core.request(Request::SealRecord {
        pane,
        isolated: false,
        how: mimir_proto::IsolatedHow::User,
    })
    .await;
    tokio::time::sleep(Duration::from_millis(5)).await;
    send(&places, tool("after-isolation")).await;
    record_has(&core, pane, 3).await;
    let told: Vec<_> = read(&core, pane, true)
        .await
        .into_iter()
        .map(|entry| entry.subject.unwrap())
        .collect();
    assert_eq!(told, ["after-isolation"]);

    // A client reads one pane, never a host.
    let asked = Request::ReadRecord {
        scope: RecordScope::Host { profile: None },
        most: 10,
        for_client: true,
    };
    assert!(matches!(core.request(asked).await, Response::Error { .. }));
    core.stop().await;
}

/// Fails if a line that comes while the level is off is kept all the same
/// (`Envelope::Record` in `src/core.rs` not asking `record_level`, or
/// `AgentRecord::entry` in `src/record.rs` giving an entry at
/// `RecordLevel::Off`): the record then has two entries, the one of
/// "while-off" first.
///
/// That nothing is kept is not waited out with a clock (finding TQ-4). A
/// second line follows once the level is on again. The core takes lines
/// and requests from one queue in the order they came, and a line is in
/// that queue before its sender is answered: when the second line is in
/// the record, the first was decided before it. What order cannot show:
/// each entry is written by a task of its own, so an entry of "while-off"
/// that was wrongly kept could reach the disk after the second one. The
/// record and the disk are therefore looked at again at the end of the
/// test.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn off_records_nothing_and_deleting_removes_and_is_logged() {
    let places = places();
    let (core, pane) = start(&places).await;
    let switched = core
        .request(Request::SetLocalRecordLevel {
            level: RecordLevel::Off,
        })
        .await;
    let Response::RecordStatus { status } = switched else {
        panic!("not switched: {switched:?}");
    };
    assert_eq!(status.local, RecordLevel::Off);
    send(&places, tool("while-off")).await;

    core.request(Request::SetLocalRecordLevel {
        level: RecordLevel::Actions,
    })
    .await;
    send(&places, tool("kept-then-deleted")).await;
    let kept: Vec<_> = record_has(&core, pane, 1)
        .await
        .into_iter()
        .map(|entry| entry.subject.unwrap())
        .collect();
    assert_eq!(kept, ["kept-then-deleted"], "only the line after the off");
    assert!(!all_bytes(&places.record).contains("while-off"));
    let deleted = core
        .request(Request::DeleteRecord {
            scope: RecordScope::Pane { pane },
        })
        .await;
    assert_eq!(deleted, Response::RecordDeleted { files: 1 });
    assert!(read(&core, pane, false).await.is_empty());
    assert!(!all_bytes(&places.record).contains("kept-then-deleted"));

    // The user's actions are in the log of hooks, first.
    let log = AuditLog::open(&places.audit.join("hooks")).unwrap();
    let by_user: Vec<(String, Option<u64>)> = log
        .recent(100)
        .unwrap()
        .entries
        .into_iter()
        .filter(|entry| entry.role == "user")
        .map(|entry| (entry.tool, entry.pane))
        .collect();
    assert_eq!(
        by_user,
        [
            ("record_local_off".to_owned(), None),
            ("record_local_actions".to_owned(), None),
            ("record_deleted".to_owned(), Some(pane.0)),
        ]
    );
    // The level lasts: a core started anew with the same data has it.
    core.request(Request::SetLocalRecordLevel {
        level: RecordLevel::Prompts,
    })
    .await;
    core.stop().await;
    let hooks = HookListener::bind(&places.socket, &places.audit).expect("the socket is bound");
    let (again, _events) = Core::start(CoreOptions {
        data: Some(places.data.clone()),
        hooks: Some(hooks),
        record: Some(places.record.clone()),
        ..CoreOptions::default()
    });
    let Response::RecordStatus { status } = again.request(Request::RecordStatus {}).await else {
        panic!("no status");
    };
    assert_eq!(status.local, RecordLevel::Prompts);
    again.stop().await;
    // Still nothing of the line that came while the level was off.
    assert!(!all_bytes(&places.record).contains("while-off"));
}

/// With a vault the core seals the record ("Verschlüsselt mit dem Vault"):
/// nothing of it stands in a file, the window and a client read it while
/// the vault is open, and while it is locked both are told so
/// (`ErrorCode::Locked`), never an empty record. Recording goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_a_vault_the_core_seals_the_record_and_a_locked_vault_is_said() {
    let places = places();
    let vault = places.record.parent().unwrap().join("vault");
    let (core, pane) = start_with(&places, Some(vault)).await;
    let set_up = Request::SetUpVault {
        master: mimir_proto::SecretText::new("a master password for the test".to_owned()),
    };
    assert_eq!(core.request(set_up).await, Response::Done);
    let Response::RecordStatus { status } = core.request(Request::RecordStatus {}).await else {
        panic!("no status");
    };
    assert!(status.encrypted);

    send(&places, tool("sealed-command-1")).await;
    let entries = record_has(&core, pane, 1).await;
    assert_eq!(entries[0].subject.as_deref(), Some("sealed-command-1"));
    assert_eq!(read(&core, pane, true).await.len(), 1);
    assert!(!all_bytes(&places.record).contains("sealed-command"));
    assert!(!places.record.join("local").exists());

    assert_eq!(core.request(Request::LockVault {}).await, Response::Done);
    send(&places, tool("sealed-command-2")).await;
    for for_client in [false, true] {
        let asked = Request::ReadRecord {
            scope: RecordScope::Pane { pane },
            most: 10,
            for_client,
        };
        match core.request(asked).await {
            Response::Error { code, .. } => assert_eq!(code, mimir_proto::ErrorCode::Locked),
            other => panic!("not refused as locked: {other:?}"),
        }
    }
    assert!(!all_bytes(&places.record).contains("sealed-command"));
}

/// The permission mode of an agent stands with its pane and in its record,
/// once for each time it begins, and nothing is decided by it.
///
/// The production change this fails for: the core dropping the mode, writing
/// it into the record at every call, or judging a call by it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_mode_of_an_agent_is_shown_and_recorded_when_it_begins() {
    let places = places();
    let (core, pane) = start(&places).await;
    let check = |command: &str, mode: &str| {
        json!({"check": {
            "tool_name": "Bash",
            "tool_input": {"command": command},
            "permission_mode": mode,
        }})
    };
    for (command, mode) in [
        ("ls", "plan"),
        ("pwd", "plan"),
        ("rm x", "bypassPermissions"),
    ] {
        send(&places, check(command, mode)).await;
    }
    let entries = record_has(&core, pane, 3).await;
    let said: Vec<(&str, Option<&str>)> = entries
        .iter()
        .map(|entry| (entry.event.as_str(), entry.source.as_deref()))
        .collect();
    assert_eq!(
        said,
        [
            ("PermissionMode", Some("plan")),
            ("PermissionMode", Some("bypassPermissions")),
            ("Check", None),
        ]
    );
    let Response::Checks { panes, .. } = core.request(Request::ListChecks {}).await else {
        panic!("no answer about checking");
    };
    assert_eq!(panes.len(), 1);
    assert_eq!(
        panes[0].permission_mode,
        Some(mimir_proto::PermissionMode::BypassPermissions)
    );
    assert_eq!((panes[0].denied, panes[0].asked), (0, 1), "asked as ever");
}

/// Of several changes of an isolation, one right after the other, the last
/// one is the last mark: what the agent does afterwards stays hidden from a
/// client.
///
/// The production change this fails for: each mark written by a blocking job
/// of its own, which can overtake the one before it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_last_change_of_an_isolation_is_the_last_mark() {
    let places = places();
    let (core, pane) = start(&places).await;
    for round in 1..=12 {
        let changes = (0..41).map(|number| {
            let isolated = number % 2 == 0;
            core.request(Request::SealRecord {
                pane,
                isolated,
                how: mimir_proto::IsolatedHow::User,
            })
        });
        // All of them are asked, in this order, before any is waited for.
        let mut asked: Vec<_> = changes.map(Box::pin).collect();
        std::future::poll_fn(|cx| {
            asked.retain_mut(|change| match change.as_mut().poll(cx) {
                std::task::Poll::Ready(answer) => {
                    assert_eq!(answer, Response::Done);
                    false
                }
                std::task::Poll::Pending => true,
            });
            if asked.is_empty() {
                std::task::Poll::Ready(())
            } else {
                std::task::Poll::Pending
            }
        })
        .await;
        send(&places, tool(&format!("hidden-{round}"))).await;
        let _ = record_has(&core, pane, round).await;
        let shown = read(&core, pane, true).await;
        assert!(shown.is_empty(), "round {round}: {} entries", shown.len());
    }
}
