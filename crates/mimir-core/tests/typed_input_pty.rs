//! Text of level 3 against a real program in a real pane (finding N8 of
//! the fourth review; `docs/SPEC.md`, "Stufe 3 fragt, wo das Pane nicht
//! nachweislich Text erwartet"). The program is a stand-in for the
//! permission dialog of an agent: it asks for pasted text to be marked
//! (mode 2004), as agents keep it on during their dialog, and reads one key
//! in raw mode, the answer "1" or "y". No real agent runs.
//!
//! The window behind the gate is a small one over a real core: it reads
//! the modes of the pane from a terminal fed with the pane's output, as
//! Mimir's window does, asks the core whether the shell waits, and writes
//! pasted text through the core. The user says no to every question.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mimir_core::access::{
    AccessSettings, Carried, ClientInfo, Confirmation, Executor, Gate, Offer, Refusal, Reply, Role,
    Service, Verdict,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditSink};
use mimir_core::{Core, CoreOptions};
use mimir_proto::control::{Change, Levels, PaneInfo, RefusalCode, ServerMessage, Tool};
use mimir_proto::{AgentKind, AgentState, Event, PaneAgent, PaneId, Request, Response};
use mimir_term::Terminal;
use tokio::sync::mpsc::Receiver;
use tokio::time::timeout;

const ID: u64 = 7;
const PATIENCE: Duration = Duration::from_secs(20);

/// The stand-in dialog. `$1` is what it switches on before it asks: the
/// alternate screen and the paste marks, or the paste marks alone. It says
/// what key it got, and then waits.
const DIALOG: &str = r#"printf "$1"
printf 'Allow this command?\r\n  1. Yes\r\n  2. No\r\ndialog-ready\r\n'
stty raw -echo
key=$(dd bs=1 count=1 2>/dev/null | od -An -c | tr -d ' ')
stty sane
printf '\033[?2004l\033[?1049l'
printf 'dialog-took-%s\n' "$key"
exec sleep 30"#;

struct Log;

impl AuditSink for Log {
    fn record(&self, _entry: &AuditEntry) -> Result<(), AuditError> {
        Ok(())
    }
}

/// The window: one pane, its screen as the terminal of the pane saw it.
struct Window {
    core: Core,
    pane: PaneId,
    screen: Mutex<Terminal>,
    questions: Mutex<Vec<Confirmation>>,
    carried: Mutex<Vec<Tool>>,
    pasted: Mutex<Vec<String>>,
}

impl Executor for Window {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        let pane = PaneInfo {
            pane: self.pane.0,
            title: String::new(),
            host: String::new(),
            active: true,
            minimized: false,
            zoomed: false,
            name: None,
            agent: None,
            tmux: false,
            folder: None,
            simple_commands_unasked: false,
        };
        Box::pin(async move { Ok(vec![pane]) })
    }

    fn carry_out(&self, tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        self.carried.lock().unwrap().push(tool);
        Box::pin(async { Ok(Carried::Done) })
    }

    fn confirm(&self, question: Confirmation) -> Reply<'_, bool> {
        self.questions.lock().unwrap().push(question);
        Box::pin(async { false })
    }

    fn confirm_offer(&self, question: Confirmation, _offer: Offer) -> Reply<'_, Verdict> {
        self.questions.lock().unwrap().push(question);
        Box::pin(async { Verdict::Refuse })
    }

    fn shell_waits(&self, pane: u64) -> Reply<'_, Option<bool>> {
        Box::pin(async move {
            match self
                .core
                .request(Request::ShellWaits { pane: PaneId(pane) })
                .await
            {
                Response::ShellWaits { waits } => waits,
                _ => None,
            }
        })
    }

    fn bracketed_paste(&self, _pane: u64) -> Reply<'_, Option<bool>> {
        let bracketed = self.screen.lock().unwrap().bracketed_paste();
        Box::pin(async move { Some(bracketed) })
    }

    fn alternate_screen(&self, _pane: u64) -> Reply<'_, Option<bool>> {
        let alternate = self.screen.lock().unwrap().alternate_screen();
        Box::pin(async move { Some(alternate) })
    }

    fn write_as_paste(&self, pane: u64, text: String) -> Reply<'_, Result<Carried, Refusal>> {
        self.pasted.lock().unwrap().push(text.clone());
        Box::pin(async move {
            let bytes = text.len() as u64;
            let request = Request::PasteAsText {
                pane: PaneId(pane),
                text,
            };
            match self.core.request(request).await {
                Response::Done => Ok(Carried::Changed(Change::TextWritten {
                    pane,
                    bytes,
                    enter: false,
                })),
                other => Err(Refusal {
                    code: RefusalCode::Busy,
                    message: format!("{other:?}"),
                }),
            }
        })
    }
}

/// A pane with the stand-in dialog in it, the window over it, and the gate,
/// once the dialog asks. `modes` is what the dialog switches on.
async fn dialog(modes: &str) -> (Arc<Gate>, Arc<Window>, Receiver<Event>) {
    let (core, mut events) = Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        ..CoreOptions::default()
    });
    let request = Request::OpenPane {
        command: Some(vec![
            "/bin/sh".into(),
            "-c".into(),
            DIALOG.into(),
            "dialog".into(),
            modes.into(),
        ]),
        directory: None,
        session: None,
        columns: 80,
        rows: 24,
    };
    let pane = match core.request(request).await {
        Response::PaneOpened { pane } => pane,
        other => panic!("the pane did not open: {other:?}"),
    };
    let window = Arc::new(Window {
        core,
        pane,
        screen: Mutex::new(Terminal::new(80, 24, 1000)),
        questions: Mutex::new(Vec::new()),
        carried: Mutex::new(Vec::new()),
        pasted: Mutex::new(Vec::new()),
    });
    shown_until(&window, &mut events, "dialog-ready").await;
    // The dialog switches the terminal to raw mode right after: give it
    // the moment, so that what the test sees is the dialog waiting.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let gate = Gate::with_clock(window.clone(), Arc::new(Log), || 1_000_000);
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: true,
            write: true,
            run: false,
        },
    });
    gate.set_remotes_patience(Duration::from_secs(5));
    gate.set_agents(Vec::new(), BTreeSet::new());
    (Arc::new(gate), window, events)
}

/// Feeds what the pane prints into the window's terminal until it has
/// printed `needle`. The rest of what came is kept unseen.
async fn shown_until(window: &Window, events: &mut Receiver<Event>, needle: &str) -> String {
    let mut output = Vec::new();
    loop {
        let text = String::from_utf8_lossy(&output).into_owned();
        if text.contains(needle) {
            return text;
        }
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::Output { pane, bytes })) if pane == window.pane => {
                window.screen.lock().unwrap().feed(&bytes);
                output.extend_from_slice(&bytes);
            }
            Ok(Some(Event::PaneExited { .. })) | Ok(None) | Err(_) => {
                panic!("waiting for {needle:?}, output so far: {text:?}")
            }
            Ok(Some(_)) => {}
        }
    }
}

/// The first key the dialog gets, when the user types `z` now.
///
/// The dialog reads one key and says which. What is typed into a pane
/// reaches its program in the order it was typed, so a key that a client's
/// call had sent before stands before this `z`, and the dialog names that
/// one. No pause is needed to wait for a key that must not come (finding
/// TQ-4 of the audit of the tests).
async fn first_key_the_dialog_gets(window: &Window, events: &mut Receiver<Event>) -> String {
    let typed = Request::Input {
        pane: window.pane,
        bytes: b"z".to_vec(),
    };
    assert_eq!(window.core.request(typed).await, Response::Done);
    const TOOK: &str = "dialog-took-";
    let mut output = Vec::new();
    loop {
        let text = String::from_utf8_lossy(&output).into_owned();
        let key = text
            .split_once(TOOK)
            .and_then(|(_, after)| after.split_once('\n'))
            .map(|(key, _)| key.trim().to_owned());
        if let Some(key) = key {
            return key;
        }
        match timeout(PATIENCE, events.recv()).await {
            Ok(Some(Event::Output { pane, bytes })) if pane == window.pane => {
                window.screen.lock().unwrap().feed(&bytes);
                output.extend_from_slice(&bytes);
            }
            Ok(Some(Event::PaneExited { .. })) | Ok(None) | Err(_) => {
                panic!("the dialog never said which key it got: {text:?}")
            }
            Ok(Some(_)) => {}
        }
    }
}

fn client() -> ClientInfo {
    ClientInfo {
        role: Role::Test,
        name: "claude-code".to_owned(),
    }
}

fn text(pane: PaneId, text: &str) -> Tool {
    Tool::WriteText {
        pane: pane.0,
        text: text.to_owned(),
    }
}

fn code_of(answer: &ServerMessage) -> RefusalCode {
    match answer {
        ServerMessage::Refused { code, .. } => *code,
        other => panic!("not refused: {other:?}"),
    }
}

/// The dialog on the alternate screen with the paste marks on, as a
/// full-screen agent shows it: a "1" from a client is asked, and after the
/// user's no nothing reaches the dialog. Before, the "1" went in unasked as
/// pasted text, and the dialog took it.
///
/// Fails if a text for a pane whose program shows the alternate screen is
/// written without the question (`Gate::call` in `src/access.rs`: the look
/// at `alternate_screen` taken out of what decides whether typed text is
/// asked): the dialog then names `1` as the first key it got.
#[tokio::test]
async fn a_one_for_a_dialog_on_the_alternate_screen_is_asked_and_not_sent() {
    let (gate, window, mut events) = dialog(r"\033[?1049h\033[?2004h").await;
    assert!(window.screen.lock().unwrap().bracketed_paste());
    assert!(window.screen.lock().unwrap().alternate_screen());

    let answer = gate.call(&client(), ID, text(window.pane, "1")).await;

    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
    assert_eq!(window.questions.lock().unwrap().len(), 1);
    assert!(window.pasted.lock().unwrap().is_empty());
    assert!(window.carried.lock().unwrap().is_empty());
    assert_eq!(first_key_the_dialog_gets(&window, &mut events).await, "z");
    window.core.clone().stop().await;
}

/// The dialog on the main screen with the paste marks on, as Claude Code
/// shows its permission dialog, in a pane where an agent was found: a "y"
/// is asked and not sent, and so it is where no agent was found.
///
/// Fails if a text for a pane with the paste marks on is written as a
/// paste without the question (`Gate::call` in `src/access.rs` trusting
/// `bracketed_paste` for a short text): the dialog then names `y` as the
/// first key it got.
#[tokio::test]
async fn a_y_for_the_dialog_of_an_agent_on_the_main_screen_is_asked_and_not_sent() {
    let (gate, window, mut events) = dialog(r"\033[?2004h").await;
    assert!(!window.screen.lock().unwrap().alternate_screen());
    gate.set_agents(
        vec![PaneAgent {
            pane: window.pane,
            kind: AgentKind::ClaudeCode,
            directory: None,
            state: AgentState::Waiting,
            running: None,
            from_hooks: false,
            subagents: 0,
            waits_for: None,
        }],
        BTreeSet::new(),
    );

    let answer = gate.call(&client(), ID, text(window.pane, "y")).await;

    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
    assert_eq!(window.questions.lock().unwrap().len(), 1);
    assert!(window.pasted.lock().unwrap().is_empty());

    // The same dialog of a program Mimir does not know as an agent is
    // asked just as well (finding P3 of the fifth review). Before, the mode
    // for pasted text let the text in unasked there.
    gate.set_agents(Vec::new(), BTreeSet::new());
    let answer = gate.call(&client(), ID, text(window.pane, "y")).await;
    assert_eq!(code_of(&answer), RefusalCode::NotConfirmed);
    assert_eq!(window.questions.lock().unwrap().len(), 2);
    assert!(window.pasted.lock().unwrap().is_empty());
    // Neither `y` reached the dialog: the first key it gets is the user's.
    assert_eq!(first_key_the_dialog_gets(&window, &mut events).await, "z");
    window.core.clone().stop().await;
}
