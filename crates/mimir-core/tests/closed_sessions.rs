//! What a pane showed while it was isolated stays closed to clients when
//! its session is entered again (`docs/SPEC.md`, "Isolation: was über ein
//! Terminal hinaus gilt", finding I1 of the audit of the isolation): after
//! the pane was detached and its session opened again (scenario B of the
//! audit), and after the core was stopped and another one took the session
//! up (the restart, and what scenario A comes to on this machine: a new
//! pane with a new terminal that tmux fills with its whole history).
//!
//! tmux is a real one, on a socket of its own in a temporary directory;
//! the user's tmux is never touched. Without tmux on the machine the tests
//! check nothing, and say so where the check counts it
//! (`mimir_testkit::skip`). What tmux
//! answers is scripted, without tmux, in `src/core/closed_tests.rs`.
//!
//! Both tests fail if the mark lives in the terminal of the pane alone
//! again: in `State::adopt`, take out `terminal.close_to_clients()` for a
//! pane that enters a marked session, or in the handler of
//! `Request::SealRecord`, take out `self.note_isolation(..)`. The second
//! fails as well if a session Mimir ended keeps its marks (`retiring.over()`
//! taken out of the `ClosePane` arm).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mimir_core::access::{
    AccessSettings, Carried, ClientInfo, Confirmation, Executor, Gate, Refusal, Reply, Role,
    Service,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditSink};
use mimir_core::{Core, CoreOptions, TmuxServer, TmuxSocket};
use mimir_proto::control::{Levels, PaneInfo, ReadWhat, RefusalCode, ServerMessage, Tool};
use mimir_proto::{ClosedWhy, Event, IsolatedHow, PaneId, ReadScope, Request, Response};
use mimir_testkit::tmux::Guard;
use tokio::sync::mpsc::Receiver;
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(20);
/// Ends a script and everything it started after ten minutes, in case a
/// test run is interrupted and cannot end its tmux server.
const WATCHDOG: &str = "(sleep 600; kill -HUP 0) >/dev/null 2>&1 & ";
/// Stands for what the user typed while the pane was isolated: no real
/// content.
const SECRET: &str = "MARKER-0f4d-typed-while-isolated";
/// Reads lines, one after the other, and says each on a line of its own, for
/// as long as somebody types.
const SCRIPT: &str = r#"stty -echo; printf 'before\n'; read a; printf 'got:%s.\n' "$a"; read b; printf 'then:%s.\n' "$b"; while read c; do printf 'last:%s.\n' "$c"; done"#;

/// A tmux server for one test, ended when the test ends, also if it fails.
struct Server {
    /// Before the directory: it ends the server whose socket lies there.
    _tmux: Guard,
    directory: tempfile::TempDir,
}

impl Server {
    fn start() -> Option<Self> {
        mimir_testkit::programs::need("tmux")?;
        let directory = tempfile::tempdir().expect("a temporary directory");
        Some(Self {
            _tmux: Guard::at(directory.path().join("tmux.socket")),
            directory,
        })
    }

    fn socket(&self) -> PathBuf {
        self.directory.path().join("tmux.socket")
    }

    /// A core that keeps its data in `data`.
    fn core(&self, data: &Path) -> (Core, Receiver<Event>) {
        self.core_beside(data, None)
    }

    /// The same with a place for a vault.
    fn core_beside(&self, data: &Path, vault: Option<PathBuf>) -> (Core, Receiver<Event>) {
        Core::start(CoreOptions {
            vault,
            shell: "/bin/sh".into(),
            tmux: TmuxServer {
                socket: TmuxSocket::Path(self.socket()),
                ..TmuxServer::default()
            },
            data: Some(data.to_owned()),
            ..CoreOptions::default()
        })
    }
}

async fn open(core: &Core, session: &str) -> PaneId {
    let request = Request::OpenPane {
        command: Some(vec![
            "/bin/sh".into(),
            "-c".into(),
            format!("{WATCHDOG}{SCRIPT}"),
        ]),
        directory: None,
        session: Some(session.into()),
        columns: 80,
        rows: 24,
    };
    match timeout(PATIENCE, core.request(request)).await {
        Ok(Response::PaneOpened { pane }) => pane,
        other => panic!("the pane did not open: {other:?}"),
    }
}

async fn read(core: &Core, pane: PaneId, scope: ReadScope) -> String {
    let request = Request::ReadPane {
        pane,
        scope,
        lines: None,
        since: None,
    };
    match core.request(request).await {
        Response::PaneContent { text, .. } => text,
        other => panic!("no content: {other:?}"),
    }
}

async fn read_all(core: &Core, pane: PaneId) -> String {
    read(core, pane, ReadScope::All).await
}

/// Reads the pane as a client does until it shows `needle`.
async fn shows(core: &Core, pane: PaneId, needle: &str) {
    for _ in 0..400 {
        if read(core, pane, ReadScope::All).await.contains(needle) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the pane never showed {needle:?}");
}

async fn typed(core: &Core, pane: PaneId, line: &str) {
    let request = Request::Input {
        pane,
        bytes: format!("{line}\n").into_bytes(),
    };
    assert_eq!(core.request(request).await, Response::Done);
}

async fn isolation(core: &Core, pane: PaneId, isolated: bool) {
    let request = Request::SealRecord {
        pane,
        isolated,
        how: IsolatedHow::User,
    };
    let said = core.request(request).await;
    assert_eq!(said, Response::Done, "the mark was not written");
}

/// Takes the events so that the panes never wait for their client, and
/// keeps which pane said what, without the output.
fn kept(mut events: Receiver<Event>) -> Arc<Mutex<Vec<Event>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let keeping = Arc::clone(&seen);
    tokio::spawn(async move {
        while let Some(event) = events.recv().await {
            if !matches!(event, Event::Output { .. }) {
                keeping.lock().unwrap().push(event);
            }
        }
    });
    seen
}

#[tokio::test]
async fn what_a_pane_showed_while_isolated_stays_closed_when_its_session_is_entered_again() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, events) = server.core(data.path());
    let _seen = kept(events);
    let pane = open(&core, "pane-7").await;
    shows(&core, pane, "before").await;

    // The user isolates the pane, works with a secret, and lifts.
    isolation(&core, pane, true).await;
    typed(&core, pane, SECRET).await;
    shows(&core, pane, &format!("got:{SECRET}.")).await;
    isolation(&core, pane, false).await;
    let lifted = read(&core, pane, ReadScope::All).await;
    assert!(!lifted.contains(SECRET), "open in the pane it was typed in");

    // Scenario B: the pane is detached, and its session opened again. The
    // new pane has a new terminal, filled from the history of tmux.
    let detached = timeout(PATIENCE, core.request(Request::DetachPane { pane })).await;
    assert_eq!(detached.expect("detaches in time"), Response::Done);
    let again = open(&core, "pane-7").await;
    assert_ne!(again, pane);
    typed(&core, again, "after").await;
    shows(&core, again, "then:after.").await;
    for scope in [ReadScope::All, ReadScope::Screen] {
        let read = read(&core, again, scope).await;
        assert!(!read.contains(SECRET), "open after detach and re-open");
        assert!(!read.contains("before"), "what was before it is open");
    }

    // The restart: another core takes the session up.
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
    let (core, events) = server.core(data.path());
    let _seen = kept(events);
    let later = open(&core, "pane-7").await;
    typed(&core, later, "x").await;
    shows(&core, later, "last:x.").await;
    let read = read(&core, later, ReadScope::All).await;
    assert!(!read.contains(SECRET), "open after a restart");
    assert!(!read.contains("got:"), "open after a restart");
}

/// A pane that was isolated when it went is isolated when its session is
/// entered again, on this machine as on a host (finding R8 of the seventh
/// review, for the sessions of this machine): the core says so in front of
/// the pane's own first word. And a session Mimir ended takes its marks
/// along: a new one of the same name is nobody's past (finding IK-3 of the
/// review).
#[tokio::test]
async fn a_session_left_isolated_is_entered_isolated_and_a_new_one_of_its_name_is_not() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, events) = server.core(data.path());
    let seen = kept(events);
    // Another session, so that the server of tmux stays when the first
    // one ends: only a tmux that answers can say that a session is gone.
    let other = open(&core, "pane-9").await;
    shows(&core, other, "before").await;
    let pane = open(&core, "pane-3").await;
    shows(&core, pane, "before").await;
    isolation(&core, pane, true).await;
    typed(&core, pane, SECRET).await;
    shows(&core, pane, &format!("got:{SECRET}.")).await;
    let detached = timeout(PATIENCE, core.request(Request::DetachPane { pane })).await;
    assert_eq!(detached.expect("detaches in time"), Response::Done);

    let again = open(&core, "pane-3").await;
    typed(&core, again, "after").await;
    shows(&core, again, "then:after.").await;
    assert!(!read(&core, again, ReadScope::All).await.contains(SECRET));
    {
        let seen = seen.lock().unwrap();
        let place = |wanted: &Event| seen.iter().position(|event| event == wanted);
        let isolated = place(&Event::PaneWasIsolated { pane: again });
        let opened = seen
            .iter()
            .position(|event| matches!(event, Event::PaneOpened { pane, .. } if *pane == again));
        assert!(isolated.is_some(), "the pane did not begin isolated");
        assert!(isolated < opened, "said after the pane's own first word");
        let why = ClosedWhy::Entered;
        let closed = place(&Event::PaneClosedToClients { pane: again, why });
        assert!(closed > opened, "the window was not told to close its copy");
    }

    // The session ends, and a new one gets its name: nothing of the old
    // one is the new one's.
    let ended = timeout(PATIENCE, core.request(Request::ClosePane { pane: again })).await;
    assert_eq!(ended.expect("closes in time"), Response::Done);
    // The marks go behind the answer of the closing, on tmux's own word
    // to the pane: the first pane that gets the name may still come before
    // that, the one after it not.
    let mut new = (true, true);
    for _ in 0..3 {
        let next = open(&core, "pane-3").await;
        new = began(&seen, next).await;
        if new == (false, false) {
            shows(&core, next, "before").await;
            break;
        }
        let ended = timeout(PATIENCE, core.request(Request::ClosePane { pane: next })).await;
        assert_eq!(ended.expect("closes in time"), Response::Done);
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(
        new,
        (false, false),
        "a new session began (isolated, closed) under the name of one Mimir ended"
    );
}

/// How a pane began, as the window hears it: `(isolated, closed)`. Both
/// words come in the pane's own queue around its first word, so they are
/// there with it or a moment after.
async fn began(seen: &Arc<Mutex<Vec<Event>>>, pane: PaneId) -> (bool, bool) {
    let marks = |seen: &Vec<Event>| {
        let isolated = seen.contains(&Event::PaneWasIsolated { pane });
        let closed = seen.iter().any(
            |event| matches!(event, Event::PaneClosedToClients { pane: of, .. } if *of == pane),
        );
        (isolated, closed)
    };
    let mut opened_for = 0;
    for _ in 0..400 {
        {
            let seen = seen.lock().unwrap();
            let found = marks(&seen);
            if found != (false, false) {
                return found;
            }
            let opened = seen
                .iter()
                .any(|event| matches!(event, Event::PaneOpened { pane: of, .. } if *of == pane));
            if opened {
                opened_for += 1;
            }
        }
        // A second after its first word nothing more comes of this.
        if opened_for > 20 {
            return (false, false);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the pane never said its first word");
}

/// Finding IK3-3 of the third review: the marks of a session retired only
/// if tmux listed its sessions without it afterwards, and a server that
/// ends with its last session lists nothing. One isolated pane, closed
/// while its session is the only one: the mark stayed, and the next pane
/// that got the name began closed and isolated "cannot be judged" although
/// its session was brand new. Fails if the pane's own word that tmux ended
/// its session is not taken (`Tmux::kill_witness` never set, or
/// `Ended::left` not taking tmux's "no" for "nothing is left").
#[tokio::test]
async fn the_last_session_of_the_server_takes_its_marks_along_when_its_pane_is_closed() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, events) = server.core(data.path());
    let seen = kept(events);
    let pane = open(&core, "pane-1").await;
    shows(&core, pane, "before").await;
    isolation(&core, pane, true).await;
    let ended = timeout(PATIENCE, core.request(Request::ClosePane { pane })).await;
    assert_eq!(ended.expect("closes in time"), Response::Done);

    // The marks go behind the answer of the closing: the first pane that
    // gets the name may still come before that, the one after it not.
    let mut new = (true, true);
    for _ in 0..3 {
        let again = open(&core, "pane-1").await;
        new = began(&seen, again).await;
        if new == (false, false) {
            break;
        }
        let ended = timeout(PATIENCE, core.request(Request::ClosePane { pane: again })).await;
        assert_eq!(ended.expect("closes in time"), Response::Done);
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(
        new,
        (false, false),
        "a brand-new session began (isolated, closed) under the name of one Mimir ended"
    );
}

/// Scenario A of finding IK3-1 of the third review, with a real tmux: the
/// mark belonged to the name of the session, and `tmux rename-session`
/// (which the agent in the isolated pane can run itself) moved the live
/// session out from under it. Entered under its new name it came back
/// open and not isolated, with its whole history. Fails if the core tells
/// a session by its name alone again (`closed::judged` without the look at
/// the other marks, or `IsolatedPanes::asks_first` asking for marked names
/// only); and fails if tmux does not keep the time and the id of a session
/// over a rename, which the rule rests on and which is from tmux's manual,
/// not from its source.
#[tokio::test]
async fn a_session_renamed_while_isolated_is_entered_closed_and_isolated_under_its_new_name() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, events) = server.core(data.path());
    let seen = kept(events);
    // Another session, made in the same moment: it must not be taken for
    // the marked one.
    let other = open(&core, "pane-9").await;
    let pane = open(&core, "pane-2").await;
    shows(&core, other, "before").await;
    shows(&core, pane, "before").await;
    isolation(&core, pane, true).await;
    typed(&core, pane, SECRET).await;
    shows(&core, pane, &format!("got:{SECRET}.")).await;

    // A program of the same user renames the session, and the pane goes.
    let renamed = std::process::Command::new("tmux")
        .arg("-S")
        .arg(server.socket())
        .args([
            "-f",
            "/dev/null",
            "rename-session",
            "-t",
            "=pane-2",
            "pane-41",
        ])
        .output()
        .expect("tmux runs");
    assert!(renamed.status.success(), "tmux did not rename the session");
    let detached = timeout(PATIENCE, core.request(Request::DetachPane { pane })).await;
    assert_eq!(detached.expect("detaches in time"), Response::Done);

    let again = open(&core, "pane-41").await;
    assert_eq!(
        began(&seen, again).await,
        (true, true),
        "(isolated, closed) of the renamed session"
    );
    typed(&core, again, "after").await;
    shows(&core, again, "then:after.").await;
    assert!(!read(&core, again, ReadScope::All).await.contains(SECRET));

    // The session beside it is entered as it is.
    let detached = timeout(PATIENCE, core.request(Request::DetachPane { pane: other })).await;
    assert_eq!(detached.expect("detaches in time"), Response::Done);
    let beside = open(&core, "pane-9").await;
    assert_eq!(began(&seen, beside).await, (false, false));
}

/// What a client gets through the gate: the panes there are, and what the
/// core reads of one for a client.
struct Window {
    core: Core,
    panes: Vec<u64>,
}

impl Executor for Window {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        let panes = self
            .panes
            .iter()
            .map(|pane| PaneInfo {
                pane: *pane,
                title: String::new(),
                host: String::new(),
                active: false,
                minimized: false,
                zoomed: false,
                name: None,
                agent: None,
                tmux: true,
                folder: None,
                simple_commands_unasked: false,
            })
            .collect();
        Box::pin(async move { Ok(panes) })
    }

    fn carry_out(&self, tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        Box::pin(async move {
            let Tool::ReadPane { pane, .. } = tool else {
                return Ok(Carried::Done);
            };
            let asked = Request::ReadPane {
                pane: PaneId(pane),
                scope: ReadScope::All,
                lines: None,
                since: None,
            };
            match self.core.send_for_client(asked).await {
                Response::PaneContent { text, .. } => Ok(Carried::Content {
                    pane,
                    text,
                    complete: true,
                    marker: None,
                    blanked: 0,
                }),
                other => panic!("no content: {other:?}"),
            }
        })
    }

    fn confirm(&self, _question: Confirmation) -> Reply<'_, bool> {
        Box::pin(async { true })
    }
}

#[derive(Default)]
struct Log;

impl AuditSink for Log {
    fn record(&self, _entry: &AuditEntry) -> Result<(), AuditError> {
        Ok(())
    }
}

/// An AI client reads nothing of a session that is resumed isolated after a
/// restart, neither what it showed before nor what it shows now; once the
/// user has lifted that, it reads what came after. The gate hears of the
/// pane what the window hears, in that order. Fails if the core does not say
/// in front of the pane's own first word that its session was left isolated
/// (`IsolatedPanes::begins_isolated` answering `false`), or if lifting opens
/// what was shown before.
#[tokio::test]
async fn an_ai_client_reads_nothing_of_a_session_that_is_resumed_isolated() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, events) = server.core(data.path());
    let _seen = kept(events);
    let pane = open(&core, "pane-7").await;
    shows(&core, pane, "before").await;
    isolation(&core, pane, true).await;
    typed(&core, pane, SECRET).await;
    shows(&core, pane, &format!("got:{SECRET}.")).await;
    // Mimir ends while the pane is isolated.
    timeout(PATIENCE, core.stop()).await.expect("stops in time");

    let (core, events) = server.core(data.path());
    let seen = kept(events);
    let again = open(&core, "pane-7").await;
    let window = Window {
        core: core.clone(),
        panes: vec![again.0],
    };
    let gate = Gate::new(Arc::new(window), Arc::new(Log));
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: true,
            write: true,
            run: true,
        },
    });
    assert_eq!(began(&seen, again).await, (true, true));
    gate.set_isolated(again.0, true);
    typed(&core, again, "after").await;
    shows(&core, again, "then:after.").await;

    let client = ClientInfo {
        role: Role::Test,
        name: "test".to_owned(),
    };
    let read = || Tool::ReadPane {
        pane: again.0,
        what: ReadWhat::Screen,
        lines: None,
        since: None,
    };
    let answer = gate.call(&client, 1, read()).await;
    match &answer {
        ServerMessage::Refused { code, .. } => assert_eq!(*code, RefusalCode::UnknownPane),
        other => panic!("read of an isolated pane: {other:?}"),
    }
    assert!(!format!("{answer:?}").contains(SECRET));

    // The user lifts it: the core first, then the gate.
    isolation(&core, again, false).await;
    gate.set_isolated_unticketed(again.0, false);
    // The first pieces of output after it are still closed: the program may
    // have written them before (`CLOSED_TAIL`). What comes then is open.
    let mut open = false;
    for _ in 0..10 {
        typed(&core, again, "open").await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        open = read_all(&core, again).await.contains("last:open.");
        if open {
            break;
        }
    }
    assert!(open, "nothing of the pane is open again");
    let answer = format!("{:?}", gate.call(&client, 2, read()).await);
    assert!(!answer.contains(SECRET), "{answer}");
    assert!(!answer.contains("then:after."), "{answer}");
}

/// Rewrites the entry of the pane that ran isolated in this session, as any
/// program of the user can. Where `change` says `false`, the entry is removed
/// instead and the count of the entries corrected.
fn forge(data: &Path, session: &str, change: impl Fn(&mut serde_json::Value) -> bool) {
    let folder = data.join("isolated_pane");
    let read = |file: &Path| -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
    };
    let write = |file: &Path, entry: &serde_json::Value| {
        std::fs::write(file, serde_json::to_vec(entry).unwrap()).unwrap();
    };
    let mut forged = 0;
    for found in std::fs::read_dir(&folder).unwrap() {
        let file = found.unwrap().path();
        if file.extension().is_none_or(|ending| ending != "json") {
            continue;
        }
        let mut entry = read(&file);
        if entry["value"]["held_in"] != session {
            continue;
        }
        forged += 1;
        if change(&mut entry["value"]) {
            write(&file, &entry);
            continue;
        }
        std::fs::remove_file(&file).unwrap();
        let count = folder.join(format!("{}.json", "0".repeat(32)));
        let mut whole = read(&count);
        let entries = whole["value"]["entries"].as_u64().unwrap();
        whole["value"]["entries"] = (entries - 1).into();
        write(&count, &whole);
    }
    assert_eq!(forged, 1, "the entry of {session}");
}

/// Finding M1 of the review of 28 December 2026: three sessions are left
/// isolated, and before the next start a program with the user's rights makes
/// that unsaid in each way there is. Beside a vault all three are entered
/// isolated all the same, and the user hears why, once; what the user lifts
/// in the run holds in the run, and a new session is new. Without a vault the
/// entries count as they stand. Fails if `entered::judged` isolates nothing
/// for a record nobody vouches for, or does not ask what this run noted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn beside_a_vault_a_forged_record_frees_no_session_that_was_left_isolated() {
    const FORGED: [&str; 3] = ["pane-5", "pane-6", "pane-7"];
    for has_vault in [true, false] {
        let Some(server) = Server::start() else {
            return;
        };
        let place = tempfile::tempdir().unwrap();
        let data = place.path().join("data");
        let vault = || has_vault.then(|| place.path().join("vault"));
        let (core, events) = server.core_beside(&data, vault());
        let _seen = kept(events);
        if has_vault {
            let master = mimir_proto::SecretText::new("a master password of the test".to_owned());
            let set_up = core.request(Request::SetUpVault { master }).await;
            assert_eq!(set_up, Response::Done);
        }
        for session in FORGED {
            let pane = open(&core, session).await;
            shows(&core, pane, "before").await;
            isolation(&core, pane, true).await;
        }
        timeout(PATIENCE, core.stop()).await.expect("stops in time");
        forge(&data, "pane-5", |entry| {
            entry["ended"] = "lifted".into();
            entry["lifted_ms"] = entry["until_ms"].clone();
            true
        });
        forge(&data, "pane-6", |entry| {
            entry["session_over_ms"] = entry["until_ms"].clone();
            true
        });
        forge(&data, "pane-7", |_| false);

        let (core, events) = server.core_beside(&data, vault());
        let seen = kept(events);
        let mut last = None;
        for session in FORGED {
            let pane = open(&core, session).await;
            let (isolated, _) = began(&seen, pane).await;
            assert_eq!(isolated, has_vault, "{session}, a vault: {has_vault}");
            last = Some(pane);
        }
        let why = mimir_proto::RecordIncomplete::Unsealed;
        let told = Event::IsolatedRecordIncomplete { why };
        let said = {
            let seen = seen.lock().unwrap();
            seen.iter().filter(|event| **event == told).count()
        };
        assert_eq!(said, usize::from(has_vault));

        // Lifted in this run, and entered again in it.
        let pane = last.expect("a pane");
        isolation(&core, pane, true).await;
        isolation(&core, pane, false).await;
        let detached = timeout(PATIENCE, core.request(Request::DetachPane { pane })).await;
        assert_eq!(detached.expect("detaches in time"), Response::Done);
        let again = open(&core, "pane-7").await;
        assert_eq!(began(&seen, again).await, (false, true));
        let new = open(&core, "pane-20").await;
        assert_eq!(began(&seen, new).await, (false, false));
        timeout(PATIENCE, core.stop()).await.expect("stops in time");
    }
}

/// Finding M1 of the review of 27 December 2026: isolated, worked in, lifted;
/// then the folder of the record is gone (restored from a copy, emptied), and
/// Mimir is started again. The pane came back with its whole history open.
/// Fails if a session of before the record is entered as if nothing were
/// missing (`BeforeTheRecord` never said), or if the user is not told, once.
#[tokio::test]
async fn a_session_of_before_the_record_is_entered_closed_and_the_user_is_told_once() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let (core, events) = server.core(data.path());
    let _seen = kept(events);
    let pane = open(&core, "pane-7").await;
    let other = open(&core, "pane-8").await;
    shows(&core, pane, "before").await;
    shows(&core, other, "before").await;
    isolation(&core, pane, true).await;
    typed(&core, pane, SECRET).await;
    shows(&core, pane, &format!("got:{SECRET}.")).await;
    isolation(&core, pane, false).await;
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
    std::fs::remove_dir_all(data.path().join("isolated_pane")).unwrap();

    let (core, events) = server.core(data.path());
    let seen = kept(events);
    for session in ["pane-7", "pane-8"] {
        let again = open(&core, session).await;
        assert_eq!(began(&seen, again).await, (false, true), "{session}");
        typed(&core, again, "after").await;
        shows(&core, again, ":after.").await;
        let read = read(&core, again, ReadScope::All).await;
        assert!(!read.contains(SECRET) && !read.contains("before"), "{read}");
    }
    let why = mimir_proto::RecordIncomplete::BeforeTheRecord;
    let told = Event::IsolatedRecordIncomplete { why };
    let times = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|event| **event == told)
        .count();
    assert_eq!(times, 1);
}

/// A run was lost, and nobody entered the session in the run after it. In the
/// one after that it still begins isolated, the user hears why, once, and the
/// entry says that Mimir did it; lifted once, it stays lifted. Fails if the
/// lost run is forgotten with the start that found it
/// (`Horizon::lost_before_ms`), if `say_unproven` says nothing then, or if
/// `State::adopt` does not hand on that nothing said so.
#[tokio::test]
async fn a_session_of_before_a_lost_run_begins_isolated_until_it_was_lifted_once() {
    let Some(server) = Server::start() else {
        return;
    };
    let data = tempfile::tempdir().unwrap();
    let folder = data.path().join("isolated_pane");
    let (core, events) = server.core(data.path());
    let _seen = kept(events);
    let pane = open(&core, "pane-7").await;
    shows(&core, pane, "before").await;
    timeout(PATIENCE, core.stop()).await.expect("stops in time");
    // What a run leaves that was killed. The time of a session is in seconds.
    std::fs::write(folder.join(format!("run-{}.open", "0a".repeat(16))), b"").unwrap();
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    let (core, _events) = server.core(data.path());
    timeout(PATIENCE, core.stop()).await.expect("stops in time");

    let why = mimir_proto::RecordIncomplete::LostEarlier;
    let told = Event::IsolatedRecordIncomplete { why };
    for (isolated, times) in [(true, 1), (false, 0)] {
        let (core, events) = server.core(data.path());
        let seen = kept(events);
        let pane = open(&core, "pane-7").await;
        assert_eq!(began(&seen, pane).await, (isolated, true));
        if isolated {
            let (isolated, how) = (true, IsolatedHow::Carried);
            let as_the_window = Request::SealRecord {
                pane,
                isolated,
                how,
            };
            assert_eq!(core.request(as_the_window).await, Response::Done);
            isolation(&core, pane, false).await;
        }
        let is_told = |event: &&Event| **event == told;
        let said = seen.lock().unwrap().iter().filter(is_told).count();
        assert_eq!(said, times);
        timeout(PATIENCE, core.stop()).await.expect("stops in time");
    }
    let is_unproven = std::fs::read_dir(&folder).unwrap().any(|file| {
        let text = std::fs::read_to_string(file.unwrap().path()).unwrap_or_default();
        text.contains("\"unproven\"")
    });
    assert!(is_unproven, "the entry says that Mimir isolated it");
}
