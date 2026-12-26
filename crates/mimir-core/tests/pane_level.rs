//! The highest level of a pane (`docs/SPEC.md`, "Höchste Stufe je Pane";
//! owner's decision D7 of 23 December 2026: "Ja, Stufe je Pane").
//!
//! The switches of the levels stay the upper bound; a level of a pane only
//! takes away. It is kept for the session the pane shows, counts whoever
//! wrote it, and one whose seal stands counts although its entry is gone or
//! higher now. The vault is a place in memory that the test opens and
//! locks; the store is a real one in a directory of its own.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use mimir_core::access::{
    AccessSettings, Carried, ClientInfo, Confirmation, Executor, Gate, Offer, PaneSession, Refusal,
    Reply, Role, SealedBefore, SealedKind, Service, UserChange, Verdict, PANE_LEVEL_KIND,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditOutcome, AuditSink};
use mimir_core::seal::{MemorySeals, Seals};
use mimir_core::store::testing::RawStore;
use mimir_core::store::Store;
use mimir_proto::control::{
    Level, Levels, NamedKey, PaneInfo, RefusalCode, ServerMessage, Tool, THIS_MACHINE,
};
use serde_json::{json, Value};

#[path = "support/swept_gate.rs"]
mod swept_gate;
#[path = "support/tool_sweep.rs"]
mod tool_sweep;

#[path = "pane_level/held_by_the_gate.rs"]
mod held_by_the_gate;
#[path = "pane_level/kept_with_the_pane.rs"]
mod kept_with_the_pane;

/// Every level is switched on.
const ALL: Levels = Levels {
    read: true,
    navigate: true,
    write: true,
    run: true,
};
/// Long before these tests run, in seconds since 1970.
const LONG_AGO: u64 = 1_000_000_000;
/// Long after they run.
const LATER: u64 = 40_000_000_000;
/// A pane without a level of its own.
const OTHER: u64 = 2;

#[derive(Default)]
struct Log {
    entries: Mutex<Vec<AuditEntry>>,
    broken: Mutex<bool>,
}

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        if *self.broken.lock().unwrap() {
            return Err(AuditError);
        }
        self.entries.lock().unwrap().push(entry.clone());
        Ok(())
    }
}

type Step = Box<dyn Fn() + Send>;

/// A window with the panes 1 to 3, whose user says yes.
#[derive(Default)]
struct Window {
    asked: Mutex<usize>,
    /// What happens while a question stands.
    during: Mutex<Option<Step>>,
}

impl Executor for Window {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        let panes = (1..=3)
            .map(|pane| PaneInfo {
                pane,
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

    fn carry_out(&self, _tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        Box::pin(async { Ok(Carried::Done) })
    }

    fn confirm(&self, _question: Confirmation) -> Reply<'_, bool> {
        Box::pin(async { true })
    }

    fn confirm_offer(&self, _question: Confirmation, _offer: Offer) -> Reply<'_, Verdict> {
        *self.asked.lock().unwrap() += 1;
        if let Some(step) = self.during.lock().unwrap().as_ref() {
            step();
        }
        Box::pin(async { Verdict::Once })
    }

    fn shell_waits(&self, _pane: u64) -> Reply<'_, Option<bool>> {
        Box::pin(async { Some(true) })
    }
}

struct Setup {
    gate: Arc<Gate>,
    window: Arc<Window>,
    place: Arc<MemorySeals>,
    seals: Seals,
    store: Arc<Store>,
    log: Arc<Log>,
    directory: tempfile::TempDir,
}

fn started(
    window: &Arc<Window>,
    log: &Arc<Log>,
    seals: &Seals,
    store: &Arc<Store>,
    directory: &tempfile::TempDir,
) -> Arc<Gate> {
    let gate = Gate::with_clock(window.clone(), log.clone(), || 1_000_000);
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: ALL,
    });
    gate.use_seals(seals.clone());
    gate.use_store(store.clone(), directory.path().to_owned());
    Arc::new(gate)
}

fn setup_with(place: Arc<MemorySeals>) -> Setup {
    let directory = tempfile::tempdir().unwrap();
    let window = Arc::new(Window::default());
    let log = Arc::new(Log::default());
    let seals = Seals::new(place.clone());
    let store = Arc::new(Store::open(directory.path()).unwrap());
    let gate = started(&window, &log, &seals, &store, &directory);
    Setup {
        gate,
        window,
        place,
        seals,
        store,
        log,
        directory,
    }
}

/// With the vault open.
fn setup() -> Setup {
    setup_with(MemorySeals::open())
}

impl Setup {
    /// Mimir ends and starts again. `anew`: nothing the last run read of
    /// the seals is in memory.
    fn restart(&mut self, anew: bool) {
        for pane in 1..=3 {
            self.gate.forget_pane(pane);
        }
        if anew {
            self.seals = Seals::new(self.place.clone());
        }
        self.gate = started(
            &self.window,
            &self.log,
            &self.seals,
            &self.store,
            &self.directory,
        );
    }

    fn shows(&self, pane: u64, session: &str) {
        self.gate.set_pane_place(pane, None, session.to_owned());
    }

    fn kept(&self) -> Vec<(String, Value)> {
        self.store
            .raw_list::<Value>(PANE_LEVEL_KIND)
            .unwrap()
            .live()
            .map(|entry| (entry.id.clone(), entry.value.clone().unwrap()))
            .collect()
    }

    fn plant(&self, value: &Value) -> String {
        let id = Store::new_id().unwrap();
        self.store.put(PANE_LEVEL_KIND, &id, value).unwrap();
        id
    }

    /// The words of the log about levels, with their panes.
    fn said(&self) -> Vec<(&'static str, Option<u64>)> {
        self.log
            .entries
            .lock()
            .unwrap()
            .iter()
            .filter(|entry| entry.tool.starts_with("pane_level"))
            .map(|entry| (entry.tool, entry.pane))
            .collect()
    }

    async fn call(&self, tool: Tool) -> ServerMessage {
        let client = ClientInfo {
            role: Role::Test,
            name: "test".to_owned(),
        };
        self.gate.call(&client, 1, tool).await
    }
}

fn level_of(session: &str, highest: u8) -> Value {
    json!({"profile": null, "session": session, "highest": highest})
}

fn code(answer: &ServerMessage) -> Option<RefusalCode> {
    match answer {
        ServerMessage::Refused { code, .. } => Some(*code),
        _ => None,
    }
}

/// Every tool there is that can name this pane, in each field in which it
/// can, by what the wire takes and not by a list of this test: a tool that
/// is added later is in it.
fn tools_naming(pane: u64) -> Vec<Tool> {
    let mut found = Vec::new();
    for name in Tool::NAMES {
        let plain = serde_json::to_value(Tool::plain(name).unwrap()).unwrap();
        for field in ["pane", "beside"] {
            let mut call = plain.clone();
            // A second pane it names is one that is there and has no level.
            for other in ["pane", "beside"] {
                if call.get(other).is_some() {
                    call[other] = json!(OTHER);
                }
            }
            call[field] = json!(pane);
            let Ok(tool) = serde_json::from_value::<Tool>(call) else {
                continue;
            };
            assert!(
                tool.pane() == Some(pane) || tool.second_pane() == Some(pane),
                "{name} takes {field} and does not say so to the gate"
            );
            found.push(tool);
        }
    }
    // The forms that need more than the plain one.
    found.push(Tool::WriteText {
        pane,
        text: "ls\n".to_owned(),
    });
    found.push(Tool::SendKey {
        pane,
        key: NamedKey::CtrlC,
    });
    found
}

/// Takes an entry away as the page "AI" lists it right now.
fn discard_listed(gate: &Gate, kind: SealedKind, id: &str) -> bool {
    let listed = gate.unconfirmed();
    let shown = listed
        .iter()
        .find(|entry| entry.kind == kind && entry.id == id);
    shown.is_some_and(|entry| gate.discard(gate.clicked(), entry))
}
