//! Simple commands without a question, set per pane by the user
//! (`docs/SPEC.md`, "Einfache Befehle ohne Frage, je Pane"; owner's decision
//! of 21 December 2026: "also da eig alles SSH ist soll das PRO pane
//! einstellbar sein").
//!
//! The switch lives in the gate. Only the window sets it, as the user; no
//! tool and no answer to a question does. It changes only what `run_command`
//! does with a command the core judges simple: everything else asks, is
//! refused or follows the developer mode exactly as before. The window
//! behind the gate is a small one that remembers what it was asked.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mimir_core::access::{
    AccessSettings, Carried, ClientInfo, Confirmation, DeveloperMode, Executor, Gate, Offer,
    PaneSite, Refusal, Reply, Role, Service, UserChange, Verdict, DEVELOPER_SSH, PANE_SIMPLE,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditLog, AuditOutcome, AuditSink, ReadOutcome};
use mimir_core::store::Store;
use mimir_proto::control::{
    Levels, NamedKey, PaneInfo, RefusalCode, ServerMessage, Tool, ToolAccess,
};

#[path = "support/swept_gate.rs"]
mod swept_gate;
#[path = "support/tool_sweep.rs"]
mod tool_sweep;

const ID: u64 = 7;

/// The log of the gate; it can be made to fail, as a full disk would.
struct Log {
    entries: Mutex<Vec<AuditEntry>>,
    fails: AtomicBool,
    /// Held by a test, it keeps every writer waiting, as another Mimir does
    /// that holds the lock of the log.
    turn: Mutex<()>,
    /// How many entries came to the log, written or waiting.
    came: AtomicUsize,
}

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        self.came.fetch_add(1, Ordering::SeqCst);
        let _turn = self.turn.lock().unwrap();
        if self.fails.load(Ordering::SeqCst) {
            return Err(AuditError);
        }
        self.entries.lock().unwrap().push(entry.clone());
        Ok(())
    }
}

/// A window with the panes 1, 2 and 3, whose shells wait at their prompt.
/// It says of every pane that simple commands run there unasked: only the
/// core may say so, and it says it from its own switch.
struct Window {
    panes: Mutex<Vec<u64>>,
    waits: Mutex<Option<bool>>,
    line: Mutex<Option<String>>,
    answer: Mutex<Verdict>,
    questions: Mutex<Vec<Confirmation>>,
    offers: Mutex<Vec<Offer>>,
    carried: Mutex<Vec<Tool>>,
}

impl Window {
    fn new() -> Self {
        Self {
            panes: Mutex::new(vec![1, 2, 3]),
            waits: Mutex::new(Some(true)),
            line: Mutex::new(None),
            answer: Mutex::new(Verdict::Refuse),
            questions: Mutex::new(Vec::new()),
            offers: Mutex::new(Vec::new()),
            carried: Mutex::new(Vec::new()),
        }
    }
}

impl Executor for Window {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        let panes: Vec<PaneInfo> = self
            .panes
            .lock()
            .unwrap()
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
                tmux: false,
                folder: None,
                // What the window says here counts for nothing.
                simple_commands_unasked: true,
            })
            .collect();
        Box::pin(async move { Ok(panes) })
    }

    fn carry_out(&self, tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        self.carried.lock().unwrap().push(tool);
        Box::pin(async { Ok(Carried::Done) })
    }

    fn confirm(&self, question: Confirmation) -> Reply<'_, bool> {
        self.questions.lock().unwrap().push(question);
        Box::pin(async { false })
    }

    fn confirm_offer(&self, question: Confirmation, offer: Offer) -> Reply<'_, Verdict> {
        self.questions.lock().unwrap().push(question);
        self.offers.lock().unwrap().push(offer);
        let answer = *self.answer.lock().unwrap();
        Box::pin(async move { answer })
    }

    fn shell_waits(&self, _pane: u64) -> Reply<'_, Option<bool>> {
        let waits = *self.waits.lock().unwrap();
        Box::pin(async move { waits })
    }

    fn cursor_line(&self, _pane: u64) -> Reply<'_, Option<String>> {
        let line = self.line.lock().unwrap().clone();
        Box::pin(async move { line })
    }
}

struct Setup {
    gate: Arc<Gate>,
    window: Arc<Window>,
    log: Arc<Log>,
    _directory: tempfile::TempDir,
}

fn setup() -> Setup {
    let directory = tempfile::tempdir().unwrap();
    let window = Arc::new(Window::new());
    let log = Arc::new(Log {
        entries: Mutex::new(Vec::new()),
        fails: AtomicBool::new(false),
        turn: Mutex::new(()),
        came: AtomicUsize::new(0),
    });
    let gate = Gate::with_clock(window.clone(), log.clone(), || 1_000_000);
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: true,
            write: true,
            run: true,
        },
    });
    gate.set_remotes_patience(Duration::from_millis(300));
    let data = directory.path().to_owned();
    gate.use_store(Arc::new(Store::open(&data).unwrap()), data);
    Setup {
        gate: Arc::new(gate),
        window,
        log,
        _directory: directory,
    }
}

const DEVELOPER_WITH_SSH: DeveloperMode = DeveloperMode {
    on: true,
    ssh: true,
    off_at_start: false,
};

fn client() -> ClientInfo {
    ClientInfo {
        role: Role::Test,
        name: "claude-code".to_owned(),
    }
}

async fn call(setup: &Setup, tool: Tool) -> ServerMessage {
    setup.gate.call(&client(), ID, tool).await
}

fn run(pane: u64, command: &str) -> Tool {
    Tool::RunCommand {
        pane,
        command: command.to_owned(),
    }
}

fn code_of(answer: &ServerMessage) -> RefusalCode {
    match answer {
        ServerMessage::Refused { code, .. } => *code,
        other => panic!("not refused: {other:?}"),
    }
}

fn is_done(answer: &ServerMessage) -> bool {
    matches!(answer, ServerMessage::Done { id: ID, .. })
}

fn asked(setup: &Setup) -> usize {
    setup.window.questions.lock().unwrap().len()
}

fn last_offer(setup: &Setup) -> Offer {
    *setup.window.offers.lock().unwrap().last().unwrap()
}

fn carried(setup: &Setup) -> Vec<Tool> {
    setup.window.carried.lock().unwrap().clone()
}

fn entries(setup: &Setup) -> Vec<AuditEntry> {
    setup.log.entries.lock().unwrap().clone()
}

/// The entries the user's switching wrote: tool and pane.
fn switched(setup: &Setup) -> Vec<(&'static str, Option<u64>)> {
    entries(setup)
        .into_iter()
        .filter(|entry| entry.tool.starts_with("simple_commands"))
        .map(|entry| {
            assert_eq!(entry.role, "user");
            assert_eq!(entry.client, "window");
            assert_eq!(entry.level, None);
            assert_eq!(entry.outcome, AuditOutcome::Done);
            (entry.tool, entry.pane)
        })
        .collect()
}

/// What let the last call through, as its last entry says.
fn last_allowed_by(setup: &Setup) -> Option<String> {
    entries(setup).last().unwrap().allowed_by.clone()
}

/// Asserts that a call was asked and refused for no answer, as the window
/// in these tests says no.
async fn asks(setup: &Setup, tool: Tool) {
    let before = asked(setup);
    let shown = format!("{tool:?}");
    let answer = call(setup, tool).await;
    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed, "{shown}");
    assert_eq!(asked(setup), before + 1, "{shown}");
}

#[tokio::test]
async fn every_pane_asks_until_the_user_switches_it() {
    let setup = setup();
    assert!(setup.gate.simple_commands_panes().is_empty());
    for pane in [1, 2, 3] {
        assert!(!setup.gate.simple_commands_unasked(pane), "{pane}");
        asks(&setup, run(pane, "git status")).await;
    }
    // Nothing is kept for a pane whose session is not known: every pane of
    // a new run asks, also after the user switched one in an earlier run.
    // What is kept for a known session is in `tests/pane_switch.rs`.
    assert!(setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, true));
    let again = self::setup();
    assert!(again.gate.simple_commands_panes().is_empty());
    assert!(carried(&setup).is_empty());
}

#[tokio::test]
async fn a_local_pane_switched_on_runs_a_simple_command_without_a_question() {
    let setup = setup();
    // On a pane of this machine no developer mode is needed.
    assert_eq!(setup.gate.developer(), DeveloperMode::default());
    assert!(setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, true));
    assert!(setup.gate.simple_commands_unasked(1));

    for command in ["git status", "cargo test -p mimir-core", "ls -la"] {
        let answer = call(&setup, run(1, command)).await;
        assert!(is_done(&answer), "{command}: {answer:?}");
        assert_eq!(last_allowed_by(&setup).as_deref(), Some(PANE_SIMPLE));
    }
    assert_eq!(asked(&setup), 0);
    assert_eq!(
        carried(&setup),
        vec![
            run(1, "git status"),
            run(1, "cargo test -p mimir-core"),
            run(1, "ls -la"),
        ]
    );
    // The other panes ask as before.
    asks(&setup, run(2, "git status")).await;

    // Switched off: asked again, and the question offers what it offered.
    assert!(!setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, false));
    asks(&setup, run(1, "git status")).await;
    assert_eq!(last_offer(&setup), Offer::Command);
}

#[tokio::test]
async fn with_the_switch_on_everything_but_a_simple_command_is_as_before() {
    let setup = setup();
    assert!(setup
        .gate
        .add_own_pattern(&["terraform".to_owned(), "destroy".to_owned()]));
    assert!(setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, true));

    // rm and every dangerous pattern, fixed or the user's own: asked with
    // a warning, once or no.
    for command in [
        "rm x",
        "rm -rf build",
        "sudo ls",
        "git push --force",
        "shutdown now",
        "terraform destroy",
        "find . -delete",
    ] {
        asks(&setup, run(1, command)).await;
        assert_eq!(last_offer(&setup), Offer::Once, "{command}");
    }
    // Compound commands: asked.
    for command in [
        "git status; ls",
        "ls && pwd",
        "ls | head",
        "ls > out",
        "echo $(id)",
    ] {
        asks(&setup, run(1, command)).await;
    }
    // SSH files and key programs: refused without a question.
    let before = asked(&setup);
    for command in [
        "cat ~/.ssh/id_rsa",
        "ssh-add -l",
        "ls /etc/ssh",
        "ssh -i key host",
    ] {
        let answer = call(&setup, run(1, command)).await;
        assert_eq!(code_of(&answer), RefusalCode::Barred, "{command}");
    }
    assert_eq!(asked(&setup), before);
    // A command that reaches another machine: asked, the developer mode
    // being off.
    asks(&setup, run(1, "ssh host uptime")).await;

    // Enter, keys and names ask every time.
    *setup.window.line.lock().unwrap() = Some("$ git status".to_owned());
    asks(&setup, Tool::SendEnter { pane: 1 }).await;
    asks(
        &setup,
        Tool::WriteText {
            pane: 1,
            text: "git status\n".to_owned(),
        },
    )
    .await;
    asks(
        &setup,
        Tool::SendKey {
            pane: 1,
            key: NamedKey::CtrlC,
        },
    )
    .await;
    asks(
        &setup,
        Tool::NamePane {
            pane: 1,
            name: "build".to_owned(),
        },
    )
    .await;
    // Nothing of that ran.
    assert!(carried(&setup).is_empty());
    // And nothing of it was let through by the switch.
    assert!(entries(&setup)
        .iter()
        .all(|entry| entry.allowed_by.as_deref() != Some(PANE_SIMPLE)));
}

#[tokio::test]
async fn a_command_that_reaches_another_machine_follows_the_developer_mode() {
    let setup = setup();
    setup.gate.set_developer_unticketed(DEVELOPER_WITH_SSH);
    assert!(setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, true));
    // The host of a profile that is no server: the developer mode reaches
    // no other (finding G5).
    let profile = mimir_proto::ssh::SshProfile {
        host: "host".to_owned(),
        user: "dev".to_owned(),
        agent_host: true,
        purpose: Some(mimir_proto::ssh::SshPurpose::AgentHost),
        ..Default::default()
    };
    Store::open(setup._directory.path())
        .unwrap()
        .put("ssh_profile", "0123456789abcdef0123456789abcdef", &profile)
        .unwrap();

    // Let through by the developer mode, as without the switch.
    assert!(is_done(&call(&setup, run(1, "ssh host uptime")).await));
    assert_eq!(last_allowed_by(&setup).as_deref(), Some(DEVELOPER_SSH));
    // What the developer mode does not let through still asks.
    for command in ["ssh host rm x", "ssh host; ls", "sudo ssh host"] {
        asks(&setup, run(1, command)).await;
    }
    // A simple command is the switch's.
    assert!(is_done(&call(&setup, run(1, "git status")).await));
    assert_eq!(last_allowed_by(&setup).as_deref(), Some(PANE_SIMPLE));
}

#[tokio::test]
async fn an_ssh_pane_is_switched_on_only_with_the_developer_mode_and_its_switch_ssh() {
    let setup = setup();
    for mode in [
        DeveloperMode::default(),
        DeveloperMode {
            on: true,
            ssh: false,
            off_at_start: false,
        },
        DeveloperMode {
            on: false,
            ssh: true,
            off_at_start: false,
        },
    ] {
        setup.gate.set_developer_unticketed(mode);
        assert!(
            !setup
                .gate
                .set_simple_commands_unticketed(3, PaneSite::Ssh, true),
            "{mode:?}"
        );
        assert!(!setup.gate.simple_commands_unasked(3), "{mode:?}");
        asks(&setup, run(3, "git status")).await;
    }
    // A switching that was not taken is no entry.
    assert_eq!(switched(&setup), []);

    setup.gate.set_developer_unticketed(DEVELOPER_WITH_SSH);
    assert!(setup
        .gate
        .set_simple_commands_unticketed(3, PaneSite::Ssh, true));
    assert!(is_done(&call(&setup, run(3, "git status")).await));
    assert_eq!(last_allowed_by(&setup).as_deref(), Some(PANE_SIMPLE));
    assert_eq!(switched(&setup), [("simple_commands_on", Some(3))]);
}

#[tokio::test]
async fn the_switch_of_an_ssh_pane_falls_back_when_the_developer_mode_or_its_switch_ssh_goes_off() {
    for off in [
        DeveloperMode {
            on: false,
            ..DEVELOPER_WITH_SSH
        },
        DeveloperMode {
            ssh: false,
            ..DEVELOPER_WITH_SSH
        },
    ] {
        let setup = setup();
        setup.gate.set_developer_unticketed(DEVELOPER_WITH_SSH);
        assert!(setup
            .gate
            .set_simple_commands_unticketed(3, PaneSite::Ssh, true));
        assert!(setup
            .gate
            .set_simple_commands_unticketed(1, PaneSite::Local, true));

        setup.gate.set_developer_unticketed(off);

        // The SSH pane asks again; the local one keeps its switch.
        assert!(!setup.gate.simple_commands_unasked(3), "{off:?}");
        assert!(setup.gate.simple_commands_unasked(1), "{off:?}");
        asks(&setup, run(3, "git status")).await;
        assert!(is_done(&call(&setup, run(1, "git status")).await));
        // The log says the switch went off, as the user's.
        assert_eq!(
            switched(&setup),
            [
                ("simple_commands_on", Some(3)),
                ("simple_commands_on", Some(1)),
                ("simple_commands_off", Some(3)),
            ],
            "{off:?}"
        );

        // It does not come back with the mode: the user switches it again.
        setup.gate.set_developer_unticketed(DEVELOPER_WITH_SSH);
        assert!(!setup.gate.simple_commands_unasked(3), "{off:?}");
        asks(&setup, run(3, "git status")).await;
    }
}

#[tokio::test]
async fn a_pane_that_becomes_isolated_loses_the_switch_and_cannot_get_it() {
    let setup = setup();
    assert!(setup
        .gate
        .set_simple_commands_unticketed(2, PaneSite::Local, true));

    setup.gate.set_isolated_unticketed(2, true);
    assert!(!setup.gate.simple_commands_unasked(2));
    assert!(setup.gate.simple_commands_panes().is_empty());
    // While isolated it cannot be switched on.
    assert!(!setup
        .gate
        .set_simple_commands_unticketed(2, PaneSite::Local, true));
    let refused = call(&setup, run(2, "git status")).await;
    assert_eq!(code_of(&refused), RefusalCode::UnknownPane);

    // Back from the isolation it asks.
    setup.gate.set_isolated_unticketed(2, false);
    assert!(!setup.gate.simple_commands_unasked(2));
    asks(&setup, run(2, "git status")).await;
    assert_eq!(
        switched(&setup),
        [
            ("simple_commands_on", Some(2)),
            ("simple_commands_off", Some(2)),
        ]
    );
}

#[tokio::test]
async fn a_closed_pane_takes_its_switch_along_and_it_reaches_no_other_pane() {
    let setup = setup();
    assert!(setup
        .gate
        .set_simple_commands_unticketed(2, PaneSite::Local, true));

    // Pane 2 is closed; a new pane 4 opens.
    setup.window.panes.lock().unwrap().retain(|pane| *pane != 2);
    setup.gate.forget_pane(2);
    setup.window.panes.lock().unwrap().push(4);

    assert!(setup.gate.simple_commands_panes().is_empty());
    assert!(!setup.gate.simple_commands_unasked(4));
    asks(&setup, run(4, "git status")).await;
    // The number of the closed pane names no pane and takes no switch.
    assert!(!setup
        .gate
        .set_simple_commands_unticketed(2, PaneSite::Local, true));
    let refused = call(&setup, run(2, "git status")).await;
    assert_eq!(code_of(&refused), RefusalCode::UnknownPane);
    assert_eq!(
        switched(&setup),
        [
            ("simple_commands_on", Some(2)),
            ("simple_commands_off", Some(2)),
        ]
    );
}

#[tokio::test]
async fn switching_is_logged_and_switching_on_needs_its_entry() {
    let setup = setup();
    assert!(setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, true));
    // Switching on what is on, or off what is off, writes nothing.
    assert!(setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, true));
    assert!(!setup
        .gate
        .set_simple_commands_unticketed(2, PaneSite::Local, false));
    assert!(!setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, false));
    assert_eq!(
        switched(&setup),
        [
            ("simple_commands_on", Some(1)),
            ("simple_commands_off", Some(1)),
        ]
    );

    // A log that cannot be written: the switch stays off.
    setup.log.fails.store(true, Ordering::SeqCst);
    assert!(!setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, true));
    assert!(!setup.gate.simple_commands_unasked(1));
    // Off always works.
    setup.log.fails.store(false, Ordering::SeqCst);
    assert!(setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, true));
    setup.log.fails.store(true, Ordering::SeqCst);
    assert!(!setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, false));
    assert!(!setup.gate.simple_commands_unasked(1));
}

#[tokio::test]
async fn the_check_right_before_a_command_runs_stays() {
    let setup = setup();
    assert!(setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, true));
    // The shell does not wait at its prompt, or nobody can tell.
    for waits in [Some(false), None] {
        *setup.window.waits.lock().unwrap() = waits;
        let answer = call(&setup, run(1, "git status")).await;
        assert_eq!(code_of(&answer), RefusalCode::Invalid, "{waits:?}");
    }
    // Level 4 off.
    *setup.window.waits.lock().unwrap() = Some(true);
    let mut settings = setup.gate.settings();
    settings.levels.run = false;
    setup.gate.set_settings_unticketed(settings);
    assert_eq!(
        code_of(&call(&setup, run(1, "git status")).await),
        RefusalCode::Level
    );
    assert_eq!(asked(&setup), 0);
    assert!(carried(&setup).is_empty());
}

#[tokio::test]
async fn list_panes_and_current_access_say_where_simple_commands_run_unasked() {
    let setup = setup();
    setup.gate.set_isolated_unticketed(3, true);

    // Nothing switched on: the window's word counts for nothing, and the
    // access names no pane.
    let ServerMessage::Panes { panes, .. } = call(&setup, Tool::ListPanes {}).await else {
        panic!("no panes");
    };
    assert!(panes.iter().all(|info| !info.simple_commands_unasked));
    let ServerMessage::Access {
        simple_commands_unasked,
        ..
    } = call(&setup, Tool::CurrentAccess {}).await
    else {
        panic!("no access");
    };
    assert!(simple_commands_unasked.is_empty());

    assert!(setup
        .gate
        .set_simple_commands_unticketed(2, PaneSite::Local, true));

    let ServerMessage::Panes {
        panes, isolated, ..
    } = call(&setup, Tool::ListPanes {}).await
    else {
        panic!("no panes");
    };
    assert_eq!(isolated, 1);
    let told: Vec<(u64, bool)> = panes
        .iter()
        .map(|info| (info.pane, info.simple_commands_unasked))
        .collect();
    assert_eq!(told, [(1, false), (2, true)]);
    let ServerMessage::Access {
        simple_commands_unasked,
        tools,
        ..
    } = call(&setup, Tool::CurrentAccess {}).await
    else {
        panic!("no access");
    };
    assert_eq!(simple_commands_unasked, [2]);
    // The tools are told as before.
    assert!(tools
        .iter()
        .all(|each: &ToolAccess| each.tool != "simple_commands"));

    // On the wire: a fixed word and a boolean, the numbers of panes.
    let wire = serde_json::to_string(&panes[1]).unwrap();
    assert!(wire.contains(r#""simple_commands_unasked":true"#), "{wire}");
    let wire = serde_json::to_string(&panes[0]).unwrap();
    assert!(!wire.contains("simple_commands_unasked"), "{wire}");
}

/// The names of the tools and the wire first; then the behaviour: every
/// tool there is, in a call that names a pane the window has and with a
/// user who says yes, is carried out and leaves the switch of every pane
/// as it was, off or on, and with it everything else that gives a right
/// (`support/swept_gate.rs`, `Protected`).
///
/// The sweep that stood here called `Tool::plain` for every name: pane 0,
/// which the window does not have, with empty words and after the last
/// answer of the loop above ("no"). Every call was refused before it could
/// switch anything (finding TQ-3).
///
/// Fails if a tool switches it: for example with
/// `if let Tool::RunCommand { pane, .. } = &tool { self.set_simple_commands_unticketed(*pane, PaneSite::Local, true); }`
/// before `self.carry(..)` in `Gate::perform` (`src/access.rs`), or with a
/// new tool that does so (it has to be given a call in
/// `support/tool_sweep.rs`, which panics for a tool without one).
#[tokio::test]
async fn no_tool_and_no_answer_to_a_question_switches_it_on() {
    // No tool of the control interface is about it.
    for name in Tool::NAMES {
        assert!(!name.contains("simple"), "{name}");
    }
    for wire in [
        r#"{"type":"set_simple_commands","pane":1,"on":true}"#,
        r#"{"type":"simple_commands","pane":1}"#,
        r#"{"type":"run_command","pane":1,"command":"ls","simple_commands_unasked":true}"#,
        r#"{"type":"list_panes","simple_commands_unasked":true}"#,
    ] {
        assert!(serde_json::from_str::<Tool>(wire).is_err(), "{wire}");
    }

    // Whatever the user answers to the question before a simple command,
    // the switch stays off, and the question offers what it offered.
    let setup = setup();
    for verdict in [
        Verdict::Once,
        Verdict::ForPane,
        Verdict::Always,
        Verdict::CommandForPane(1),
        Verdict::CommandAlways(1),
        Verdict::Refuse,
    ] {
        *setup.window.answer.lock().unwrap() = verdict;
        let _ = call(&setup, run(1, "make check")).await;
        assert_eq!(last_offer(&setup), Offer::Command, "{verdict:?}");
        assert!(setup.gate.simple_commands_panes().is_empty(), "{verdict:?}");
    }
    assert!(setup.gate.simple_commands_panes().is_empty());
    assert_eq!(switched(&setup), []);

    // Every tool, carried out: the switch stays as it was, where it is off
    // in every pane and where the user has it on in the pane of the call.
    let names = tool_sweep::Names::usual();
    for on in [false, true] {
        for tool in tool_sweep::realistic(&names) {
            let swept = swept_gate::swept();
            if on {
                assert!(swept.gate.set_simple_commands_unticketed(
                    names.pane,
                    PaneSite::Local,
                    true
                ));
            }
            let before = swept.protected();

            swept.let_through(&tool).await;

            assert_eq!(
                swept_gate::changed(&before, &swept.protected()),
                Vec::<String>::new(),
                "{tool:?} with the switch {on}"
            );
            let switched_on: Vec<u64> = swept.gate.simple_commands_panes().into_iter().collect();
            let expected: Vec<u64> = if on { vec![names.pane] } else { Vec::new() };
            assert_eq!(switched_on, expected, "{tool:?}");
        }
    }
    // What the sweep compares does see the switch.
    let swept = swept_gate::swept();
    let before = swept.protected();
    assert!(swept
        .gate
        .set_simple_commands_unticketed(names.pane, PaneSite::Local, true));
    assert!(swept_gate::changed(&before, &swept.protected())
        .iter()
        .any(|part| part == "the panes with simple commands unasked"));
}

#[test]
fn the_audit_log_keeps_the_switching_and_what_it_let_through() {
    let directory = tempfile::tempdir().unwrap();
    let log = AuditLog::open(directory.path()).unwrap();
    let switch = |tool: &'static str| AuditEntry {
        time: 1,
        role: "user",
        client: "window".to_owned(),
        tool,
        level: None,
        pane: Some(4),
        profile: None,
        key: None,
        size: None,
        address: None,
        allowed_by: None,
        named: false,
        outcome: AuditOutcome::Done,
        local_port: None,
        remote_port: None,
        ssh_key: None,
    };
    log.record(&switch("simple_commands_on")).unwrap();
    log.record(&AuditEntry {
        role: "test",
        client: "claude-code".to_owned(),
        tool: "run_command",
        level: Some(4),
        allowed_by: Some(PANE_SIMPLE.to_owned()),
        ..switch("simple_commands_on")
    })
    .unwrap();
    log.record(&switch("simple_commands_off")).unwrap();
    // A client may not write the user's words.
    assert!(log
        .record(&AuditEntry {
            role: "mcp",
            client: "claude-code".to_owned(),
            ..switch("simple_commands_on")
        })
        .is_err());

    let recent = log.recent(10).unwrap();
    assert_eq!(recent.damaged, 0);
    let read: Vec<(String, String, Option<u64>, Option<String>)> = recent
        .entries
        .iter()
        .map(|entry| {
            assert_eq!(entry.outcome, ReadOutcome::Done);
            (
                entry.role.clone(),
                entry.tool.clone(),
                entry.pane,
                entry.allowed_by.clone(),
            )
        })
        .collect();
    let row = |role: &str, tool: &str, by: Option<&str>| {
        (
            role.to_owned(),
            tool.to_owned(),
            Some(4_u64),
            by.map(str::to_owned),
        )
    };
    assert_eq!(
        read,
        vec![
            row("user", "simple_commands_on", None),
            row("test", "run_command", Some(PANE_SIMPLE)),
            row("user", "simple_commands_off", None),
        ]
    );
}

#[test]
fn the_guide_tells_clients_of_the_switch_and_that_it_is_not_theirs() {
    let guide = Gate::guide()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for phrase in [
        "For commands use `run_command`",
        "The user may let simple commands run unasked in a pane",
        "`list_panes` says where",
        "you cannot change that",
    ] {
        assert!(guide.contains(phrase), "{phrase:?}");
    }
    // No longer than it was. The port forwards made it one line longer
    // (64), the tools for arranging the window two more and the sessions
    // of this machine one (21 December 2026); the tools for the earlier
    // sessions of an agent two (24 December 2026); auto mode of a pane, with
    // what always asks, five (30 December 2026); held calls four (1 January
    // 2027).
    assert!(Gate::guide().lines().count() <= 77);
}

/// Runs `work` on a thread of its own; `None` if it is not done in time.
fn in_time<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (done, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send(work());
    });
    answer.recv_timeout(Duration::from_secs(20)).ok()
}

/// Finding S6: while the log kept a switch waiting, the state of the gate
/// was locked, and the window and every client waited with it.
#[test]
fn while_the_log_keeps_a_switch_waiting_everything_else_goes_on() {
    let setup = setup();
    let (log, held) = (setup.log.clone(), setup.log.clone());
    let busy = held.turn.lock().unwrap();
    let gate = setup.gate.clone();
    let switching =
        std::thread::spawn(move || gate.set_simple_commands_unticketed(1, PaneSite::Local, true));
    let waits = in_time(move || {
        while log.came.load(Ordering::SeqCst) == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    assert!(waits.is_some(), "the switch comes to the log");

    let gate = setup.gate.clone();
    let asked = in_time(move || (gate.is_isolated(1), gate.settings().enabled));
    assert_eq!(asked, Some((false, true)), "the state is not locked");

    // The user isolates the pane meanwhile: the switch does not come on.
    let gate = setup.gate.clone();
    let begun = in_time(move || {
        gate.begin_unticketed(UserChange::Isolated {
            pane: 1,
            isolated: true,
        })
    })
    .expect("the window does not wait");
    assert!(setup.gate.is_isolated(1));
    drop(busy);
    assert!(!switching.join().unwrap());
    setup.gate.finish(begun);
    assert!(!setup.gate.simple_commands_unasked(1));
    // The log has the switch that was written first, and its end.
    assert_eq!(
        switched(&setup),
        [
            ("simple_commands_on", Some(1)),
            ("simple_commands_off", Some(1))
        ]
    );
}

#[test]
fn what_the_user_takes_away_holds_before_it_is_written_down() {
    let setup = setup();
    assert!(setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, true));
    assert!(setup.gate.set_developer_unticketed(DEVELOPER_WITH_SSH));
    assert!(setup.gate.allow_open_host("example.org"));
    let rule = setup.gate.rules()[0].id.clone();
    let before = entries(&setup).len();

    let log = setup.log.clone();
    let busy = log.turn.lock().unwrap();
    let gate = setup.gate.clone();
    let begun = in_time(move || {
        [
            UserChange::SimpleCommands {
                pane: 1,
                site: PaneSite::Local,
                on: false,
            },
            UserChange::Developer(DeveloperMode {
                on: false,
                ..DEVELOPER_WITH_SSH
            }),
            UserChange::RuleRemoved(rule),
        ]
        .map(|change| gate.begin_unticketed(change))
    })
    .expect("begun although the log cannot be written");

    assert!(!setup.gate.simple_commands_unasked(1));
    assert!(!setup.gate.developer().on);
    assert!(setup.gate.rules().is_empty());

    drop(busy);
    assert_eq!(entries(&setup).len(), before, "nothing is written yet");
    for change in begun {
        setup.gate.finish(change);
    }
    assert!(!setup.gate.simple_commands_unasked(1));
    assert!(!setup.gate.developer().on);
    assert!(setup.gate.rules().is_empty());
    let written: Vec<&str> = entries(&setup)[before..]
        .iter()
        .map(|entry| entry.tool)
        .collect();
    assert_eq!(written, ["simple_commands_off", "developer_mode_off"]);
}

/// A right that is given holds only once it is in the log.
#[test]
fn a_switch_that_goes_on_does_not_hold_before_it_is_finished() {
    let setup = setup();
    let on = setup.gate.begin_unticketed(UserChange::SimpleCommands {
        pane: 1,
        site: PaneSite::Local,
        on: true,
    });
    let mode = setup
        .gate
        .begin_unticketed(UserChange::Developer(DEVELOPER_WITH_SSH));
    assert!(!setup.gate.simple_commands_unasked(1));
    assert!(!setup.gate.developer().on);

    assert!(setup.gate.finish(on));
    assert!(setup.gate.finish(mode));
    assert!(setup.gate.simple_commands_unasked(1));
    assert!(setup.gate.developer().ssh_free());
}
