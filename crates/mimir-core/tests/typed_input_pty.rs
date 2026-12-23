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
                Response::Done => Ok(Carried::Changed(Change::TextWritten { pane, bytes })),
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
    gate.set_settings(AccessSettings {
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

/// What the pane prints within half a second, fed into the terminal.
async fn shown_meanwhile(window: &Window, events: &mut Receiver<Event>) -> String {
    let mut output = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
    while let Ok(event) = tokio::time::timeout_at(deadline, events.recv()).await {
        match event {
            Some(Event::Output { pane, bytes }) if pane == window.pane => {
                window.screen.lock().unwrap().feed(&bytes);
                output.extend_from_slice(&bytes);
            }
            Some(_) => {}
            None => break,
        }
    }
    String::from_utf8_lossy(&output).into_owned()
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
    let meanwhile = shown_meanwhile(&window, &mut events).await;
    assert!(!meanwhile.contains("dialog-took"), "{meanwhile:?}");
    window.core.clone().stop().await;
}

/// The dialog on the main screen with the paste marks on, as Claude Code
/// shows its permission dialog, in a pane where an agent was found: a "y"
/// is asked and not sent. The same dialog where no agent was found is
/// where the paste is proven: there the text goes in as pasted text, and
/// the dialog reads the paste mark, not a key.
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
    let meanwhile = shown_meanwhile(&window, &mut events).await;
    assert!(!meanwhile.contains("dialog-took"), "{meanwhile:?}");

    // Without the agent, the paste is proven and goes in unasked, between
    // the marks: the dialog takes the opening mark (an escape), never "y".
    gate.set_agents(Vec::new(), BTreeSet::new());
    let answer = gate.call(&client(), ID, text(window.pane, "y")).await;
    assert!(
        matches!(answer, ServerMessage::Done { id: ID, .. }),
        "{answer:?}"
    );
    assert_eq!(window.questions.lock().unwrap().len(), 1);
    let took = shown_until(&window, &mut events, "dialog-took-").await;
    assert!(took.contains("dialog-took-033"), "{took:?}");
    window.core.clone().stop().await;
}
