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
    gate.set_settings(AccessSettings {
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

#[tokio::test]
async fn every_tool_that_names_a_pane_is_held_to_its_highest_level() {
    let tools = tools_naming(1);
    // Those that name no pane at all are the rest; the number holds the
    // sweep to what it is meant to find.
    assert!(tools.len() >= 21, "{}", tools.len());
    for highest in [Level::Read, Level::Navigate, Level::Write] {
        for tool in &tools {
            let setup = setup();
            setup.shows(1, "pane-1");
            assert!(setup.gate.set_pane_level(1, highest));

            let answer = setup.call(tool.clone()).await;

            let over = tool.level() > highest;
            assert_eq!(
                code(&answer) == Some(RefusalCode::Level),
                over,
                "{tool:?} at {highest:?}: {answer:?}"
            );
            if over {
                assert_eq!(
                    *setup.window.asked.lock().unwrap(),
                    0,
                    "{tool:?}: no question"
                );
                // The refusal is in the log, with the pane.
                assert!(
                    setup.log.entries.lock().unwrap().iter().any(|entry| {
                        entry.tool == tool.name()
                            && entry.pane == tool.pane()
                            && entry.outcome == AuditOutcome::Refused(RefusalCode::Level)
                    }),
                    "{tool:?}"
                );
            }
        }
    }
}

#[tokio::test]
async fn the_switches_of_the_levels_stay_the_upper_bound_and_other_panes_keep_theirs() {
    let setup = setup();
    setup.shows(1, "pane-1");
    setup.shows(2, "pane-2");
    assert!(setup.gate.set_pane_level(1, Level::Write));
    setup.gate.set_settings(AccessSettings {
        enabled: true,
        levels: Levels {
            write: false,
            ..ALL
        },
    });

    // Level 3 is off for all panes: the level of the pane switches it on
    // nowhere.
    let write = |pane| Tool::WriteText {
        pane,
        text: "ls".to_owned(),
    };
    assert_eq!(code(&setup.call(write(1)).await), Some(RefusalCode::Level));
    assert_eq!(
        setup.gate.pane_levels(),
        BTreeMap::from([(1, Level::Write)])
    );
    // Pane 2 has none of its own.
    let close = setup.call(Tool::ClosePane { pane: 2 }).await;
    assert_eq!(code(&close), None, "{close:?}");
}

/// The question stood for a while; the user lowered the pane meanwhile and
/// then said yes to the question all the same.
#[tokio::test]
async fn a_level_lowered_while_a_question_stands_holds_after_the_yes() {
    let setup = setup();
    setup.shows(1, "pane-1");
    let gate = Arc::downgrade(&setup.gate);
    *setup.window.during.lock().unwrap() = Some(Box::new(move || {
        assert!(gate.upgrade().unwrap().set_pane_level(1, Level::Read));
    }));

    let answer = setup.call(Tool::ClosePane { pane: 1 }).await;

    assert_eq!(*setup.window.asked.lock().unwrap(), 1);
    assert_eq!(code(&answer), Some(RefusalCode::Level));
}

/// `end_host_session` names no pane and would end the program in one.
#[tokio::test]
async fn the_session_of_a_pane_with_a_lower_level_is_not_ended_by_its_name() {
    let setup = setup();
    setup.shows(1, "pane-1");
    setup.shows(2, "pane-2");
    assert!(setup.gate.set_pane_level(1, Level::Write));
    let end = |session: &str| Tool::EndHostSession {
        profile: THIS_MACHINE.to_owned(),
        session: session.to_owned(),
    };

    assert_eq!(
        code(&setup.call(end("pane-1")).await),
        Some(RefusalCode::Level)
    );
    assert_ne!(
        code(&setup.call(end("pane-2")).await),
        Some(RefusalCode::Level)
    );
    // Of an isolated pane nothing is told, not even that it has a level.
    setup.gate.set_isolated(1, true);
    assert_ne!(
        code(&setup.call(end("pane-1")).await),
        Some(RefusalCode::Level)
    );
}

#[tokio::test]
async fn an_isolated_pane_with_a_level_is_refused_as_one_that_is_not_there() {
    let setup = setup();
    setup.shows(1, "pane-1");
    assert!(setup.gate.set_pane_level(1, Level::Read));
    setup.gate.set_isolated(1, true);

    let isolated = setup.call(Tool::FocusPane { pane: 1 }).await;
    let missing = setup.call(Tool::FocusPane { pane: 9 }).await;

    assert_eq!(code(&isolated), Some(RefusalCode::UnknownPane));
    assert_eq!(isolated, missing);
    // An isolation takes no level away: it only ever made it stricter.
    setup.gate.set_isolated(1, false);
    assert_eq!(setup.gate.pane_level(1), Level::Read);
}

#[tokio::test]
async fn clients_read_the_level_of_the_panes_they_may_see_and_of_no_other() {
    let setup = setup();
    for (pane, session) in [(1, "pane-1"), (2, "pane-2"), (3, "pane-3")] {
        setup.shows(pane, session);
    }
    assert!(setup.gate.set_pane_level(1, Level::Navigate));
    assert!(setup.gate.set_pane_level(3, Level::Read));
    setup.gate.set_isolated(3, true);

    let ServerMessage::PaneRights {
        panes, isolated, ..
    } = setup.call(Tool::ListPaneRights {}).await
    else {
        panic!("no rights");
    };

    let told: Vec<(u64, Option<Level>)> =
        panes.iter().map(|each| (each.pane, each.highest)).collect();
    assert_eq!(told, [(1, Some(Level::Navigate)), (2, None)]);
    assert_eq!(isolated, 1);
}

#[tokio::test]
async fn a_level_comes_back_with_its_pane_after_a_restart_before_anything_is_asked() {
    let mut setup = setup();
    setup.shows(1, "pane-1");
    assert!(setup.gate.set_pane_level(1, Level::Read));
    assert_eq!(setup.kept().len(), 1);
    assert_eq!(setup.kept()[0].1, level_of("pane-1", 1));

    setup.restart(true);

    // The window names the session before the host has said when it was
    // made: the level holds from here on.
    setup.shows(2, "pane-1");
    setup.shows(3, "pane-3");
    assert_eq!(setup.gate.pane_levels(), BTreeMap::from([(2, Level::Read)]));
    // A new session under the name (the machine was started anew) keeps
    // the lower level: what a host says of its age raises nothing.
    setup.gate.set_pane_session(
        2,
        PaneSession {
            profile: None,
            session: "pane-1".to_owned(),
            created: LATER,
        },
    );
    assert_eq!(setup.gate.pane_level(2), Level::Read);
}

#[tokio::test]
async fn a_level_ends_with_its_pane_and_with_a_session_that_is_gone() {
    let setup = setup();
    for (pane, session) in [(1, "pane-1"), (2, "pane-2")] {
        setup.shows(pane, session);
        assert!(setup.gate.set_pane_level(pane, Level::Read));
    }

    // Closed for good, as the window says it.
    setup.gate.forget_pane(1);
    setup.gate.end_switch(1, None, "pane-1");
    assert_eq!(setup.kept().len(), 1);
    setup.shows(3, "pane-1");
    assert_eq!(
        setup.gate.pane_level(3),
        Level::Run,
        "also its seal is gone"
    );

    // At a start, only where the list of sessions is known.
    setup.gate.end_gone_switches(None, Some(&[]));
    assert_eq!(setup.kept().len(), 1);
    setup.gate.end_gone_switches(Some(&[]), None);
    assert!(setup.kept().is_empty());
}

/// Whoever writes the files of the user's can take the entry away, raise it
/// or break it: with the vault open the level the user sealed holds on.
#[tokio::test]
async fn a_sealed_level_holds_when_its_entry_is_gone_raised_or_broken() {
    let setup = setup();
    setup.shows(1, "pane-1");
    assert!(setup.gate.set_pane_level(1, Level::Navigate));
    let (id, _) = setup.kept().remove(0);
    let file = setup
        .directory
        .path()
        .join(PANE_LEVEL_KIND)
        .join(format!("{id}.json"));

    setup
        .store
        .put(PANE_LEVEL_KIND, &id, &level_of("pane-1", 4))
        .unwrap();
    assert_eq!(setup.gate.pane_level(1), Level::Navigate, "raised");
    std::fs::write(&file, b"{ not an entry").unwrap();
    assert_eq!(setup.gate.pane_level(1), Level::Navigate, "broken");
    std::fs::remove_file(&file).unwrap();
    assert_eq!(setup.gate.pane_level(1), Level::Navigate, "gone");
    // Also while the vault is locked, from what this run read.
    setup.place.lock();
    assert_eq!(setup.gate.pane_level(1), Level::Navigate, "locked");
    setup.place.unlock();

    // The page lists it, with what was sealed; the user keeps the level.
    let listed = setup.gate.unconfirmed();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].kind, SealedKind::PaneLevelRemoved);
    assert_eq!(listed[0].what, "pane-1");
    assert!(discard_listed(&setup.gate, SealedKind::PaneLevelRemoved, &id));
    assert_eq!(setup.kept(), [(id.clone(), level_of("pane-1", 2))]);
    assert!(setup.gate.unconfirmed().is_empty());

    // Or says that the removal was theirs.
    std::fs::remove_file(&file).unwrap();
    let listed = setup.gate.unconfirmed();
    assert!(setup.gate.confirm(setup.gate.clicked(), &listed[0]));
    assert_eq!(setup.gate.pane_level(1), Level::Run);
}

#[tokio::test]
async fn a_stored_lower_level_counts_whoever_wrote_it_and_the_lowest_holds() {
    let setup = setup();
    setup.shows(1, "pane-1");
    assert!(setup.gate.set_pane_level(1, Level::Write));

    let planted = setup.plant(&level_of("pane-1", 2));

    assert_eq!(setup.gate.pane_level(1), Level::Navigate);
    let listed = setup.gate.unconfirmed();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(
        (listed[0].kind, listed[0].id.as_str()),
        (SealedKind::PaneLevel, planted.as_str())
    );
    assert_eq!(listed[0].before, SealedBefore::Never);
    // Taken away on the page, the user's own holds again.
    assert!(discard_listed(&setup.gate, SealedKind::PaneLevel, &planted));
    assert_eq!(setup.gate.pane_level(1), Level::Write);
    // An entry that names the session and no level that can be is level 1.
    setup.plant(&json!({"profile": null, "session": "pane-1", "highest": 9}));
    assert_eq!(setup.gate.pane_level(1), Level::Read);
    // What the user chooses then is what holds, and one entry says it.
    assert!(setup.gate.set_pane_level(1, Level::Write));
    assert_eq!(setup.kept().len(), 1);
    assert_eq!(setup.gate.pane_level(1), Level::Write);
}

/// Nobody can say whose level a broken entry held: every pane with a known
/// session is at level 1, and the user raises them one by one.
#[tokio::test]
async fn an_entry_that_does_not_say_whose_it_is_raises_no_pane() {
    for place in [MemorySeals::open(), MemorySeals::not_set_up()] {
        let setup = setup_with(place);
        setup.shows(1, "pane-1");
        setup.shows(2, "pane-2");
        setup.plant(&json!({"highest": 1}));
        let both = BTreeMap::from([(1, Level::Read), (2, Level::Read)]);
        assert_eq!(setup.gate.pane_levels(), both);

        assert!(setup.gate.set_pane_level(1, Level::Run));

        assert_eq!(setup.gate.pane_levels(), BTreeMap::from([(2, Level::Read)]));
        assert!(setup.gate.set_pane_level(2, Level::Run));
        assert!(setup.gate.pane_levels().is_empty());
        assert!(setup.kept().is_empty());
    }
}

#[tokio::test]
async fn while_the_vault_is_locked_a_level_is_lowered_and_never_raised() {
    let mut setup = setup();
    setup.shows(1, "pane-1");
    assert!(setup.gate.set_pane_level(1, Level::Write));
    setup.place.lock();
    let said = setup.said();

    assert!(!setup.gate.set_pane_level(1, Level::Run));
    assert_eq!(setup.gate.pane_level(1), Level::Write);
    assert_eq!(setup.said(), said, "nothing is logged");
    assert!(setup.gate.set_pane_level(1, Level::Read));
    assert_eq!(setup.gate.pane_level(1), Level::Read);

    // Its seal is made at the next opening in this run.
    setup.place.unlock();
    assert_eq!(setup.gate.pane_level(1), Level::Read);
    assert!(setup.gate.unconfirmed().is_empty());
    setup.restart(true);
    std::fs::remove_dir_all(setup.directory.path().join(PANE_LEVEL_KIND)).unwrap();
    setup.shows(1, "pane-1");
    assert_eq!(setup.gate.pane_level(1), Level::Read, "it is sealed");
}

/// Locked since the start nobody can say whether a level was removed. A
/// session from before may have had one; one made in this run had none.
#[tokio::test]
async fn locked_since_the_start_a_session_from_before_is_at_level_one() {
    let mut setup = setup();
    setup.shows(1, "pane-1");
    assert!(setup.gate.set_pane_level(1, Level::Read));
    std::fs::remove_dir_all(setup.directory.path().join(PANE_LEVEL_KIND)).unwrap();
    setup.place.lock();
    setup.restart(true);

    let made = |session: &str, created| PaneSession {
        profile: None,
        session: session.to_owned(),
        created,
    };
    setup.gate.set_pane_session(1, made("pane-1", LONG_AGO));
    setup.gate.set_pane_session(2, made("pane-2", LATER));
    // Not told yet when it was made: it may be from before.
    setup.shows(3, "pane-3");

    assert_eq!(
        setup.gate.pane_levels(),
        BTreeMap::from([(1, Level::Read), (3, Level::Read)])
    );
    // The seals say which had one.
    setup.place.unlock();
    assert_eq!(setup.gate.pane_levels(), BTreeMap::from([(1, Level::Read)]));
}

#[tokio::test]
async fn a_pane_without_a_known_session_has_its_level_for_this_run_and_then_for_its_session() {
    let setup = setup();
    assert!(setup.gate.set_pane_level(1, Level::Navigate));
    assert_eq!(setup.gate.pane_level(1), Level::Navigate);
    assert!(setup.kept().is_empty());

    setup.shows(1, "pane-1");

    assert_eq!(setup.kept().len(), 1);
    assert_eq!(setup.gate.pane_level(1), Level::Navigate);
    // It never takes the place of a lower one the session has.
    assert!(setup.gate.set_pane_level(2, Level::Write));
    setup.shows(2, "pane-1");
    assert_eq!(setup.gate.pane_level(2), Level::Navigate);
    // A closed pane takes nothing any more.
    setup.gate.forget_pane(1);
    assert!(!setup.gate.set_pane_level(1, Level::Read));
}

/// Finding S6: the window only begins a change, and another thread writes
/// it. A level that is lowered, and the session a pane shows, hold from the
/// beginning; one that is raised only once it is written.
#[tokio::test]
async fn a_level_that_is_lowered_holds_before_it_is_written_and_a_raised_one_after() {
    let setup = setup();
    setup.shows(1, "work");
    let level = |highest| UserChange::PaneLevel { pane: 1, highest };

    let lowered = setup.gate.begin(level(Level::Read));
    assert_eq!(setup.gate.pane_level(1), Level::Read);
    // Since 24 December 2026 (finding R6): what takes is written at the
    // click, so that an end before `finish` loses nothing.
    assert_eq!(setup.kept().len(), 1, "written at the click");
    assert!(setup.gate.finish(lowered));
    assert_eq!(setup.kept().len(), 1);
    assert_eq!(setup.gate.pane_level(1), Level::Read);

    let raised = setup.gate.begin(level(Level::Write));
    assert_eq!(setup.gate.pane_level(1), Level::Read);
    assert!(setup.gate.finish(raised));
    assert_eq!(setup.gate.pane_level(1), Level::Write);

    // Another pane comes to show the session: its level is known at once.
    let shown = setup.gate.begin(UserChange::PanePlace {
        pane: 2,
        profile: None,
        session: "work".to_owned(),
    });
    assert_eq!(setup.gate.pane_level(2), Level::Write);
    assert!(setup.gate.finish(shown));
    assert_eq!(setup.gate.pane_level(2), Level::Write);
}

#[tokio::test]
async fn setting_a_level_is_in_the_log_as_the_users_and_none_is_raised_without_it() {
    let setup = setup();
    setup.shows(1, "pane-1");
    assert!(setup.gate.set_pane_level(1, Level::Read));
    assert!(setup.gate.set_pane_level(1, Level::Write));
    assert!(setup.gate.set_pane_level(1, Level::Write));
    assert!(setup.gate.set_pane_level(1, Level::Run));
    assert_eq!(
        setup.said(),
        [
            ("pane_level_read", Some(1)),
            ("pane_level_write", Some(1)),
            ("pane_level_all", Some(1)),
        ]
    );
    for entry in setup.log.entries.lock().unwrap().iter() {
        assert_eq!((entry.role, entry.client.as_str()), ("user", "window"));
        assert!(mimir_core::audit::PANE_ACTIONS.contains(&entry.tool));
    }

    *setup.log.broken.lock().unwrap() = true;
    assert!(setup.gate.set_pane_level(1, Level::Read), "lowering holds");
    assert!(!setup.gate.set_pane_level(1, Level::Run));
    assert_eq!(setup.gate.pane_level(1), Level::Read);
}

/// The seals made anew keep the levels: they grant nothing.
#[tokio::test]
async fn seals_made_anew_keep_the_levels_of_panes() {
    let setup = setup();
    setup.shows(1, "pane-1");
    assert!(setup.gate.set_pane_level(1, Level::Read));
    std::fs::remove_dir_all(setup.directory.path().join(PANE_LEVEL_KIND)).unwrap();
    setup
        .place
        .put_raw(mimir_core::seal::INDEX_NAME, b"nonsense");
    setup.place.lock();
    setup.place.unlock();
    assert_eq!(setup.gate.pane_level(1), Level::Read, "from memory");

    assert!(setup.seals.start_anew());

    assert_eq!(setup.gate.pane_level(1), Level::Read);
}

/// No tool sets a level, and none takes one as an argument: four lines a
/// client might try do not parse. They never did, and no line of this
/// kind can prove that no tool changes a level (finding TQ-3); the proof
/// by behaviour is `no_tool_that_is_carried_out_changes_the_level_of_any_pane`
/// below.
#[test]
fn no_tool_changes_the_level_of_a_pane() {
    for line in [
        r#"{"type":"set_pane_level","pane":1,"highest":4}"#,
        r#"{"type":"pane_level","pane":1}"#,
        r#"{"type":"list_pane_rights","highest":4}"#,
        r#"{"type":"focus_pane","pane":1,"highest":4}"#,
    ] {
        assert!(serde_json::from_str::<Tool>(line).is_err(), "{line}");
    }
}

/// Every tool there is, in a call that names a pane the window has and
/// with a user who says yes, leaves the highest level of every pane as the
/// user set it: where another pane is held to a level (every call is
/// carried out), and where the pane of the call itself is held to level
/// 1, 2 or 3 (a call within that level is carried out, one above it is
/// refused for its level). Nothing is written to the store or sealed
/// either (`support/swept_gate.rs`, `Protected`).
///
/// Fails if a call changes a level: for example with
/// `if let Some(pane) = tool.pane() { self.set_pane_level(pane, Level::Run); }`
/// before `self.carry(..)` in `Gate::perform` (`src/access.rs`), or with a
/// new tool that calls `set_pane_level` (it has to be given a call in
/// `support/tool_sweep.rs`, which panics for a tool without one).
#[tokio::test]
async fn no_tool_that_is_carried_out_changes_the_level_of_any_pane() {
    let names = tool_sweep::Names::usual();
    let held = |swept: &swept_gate::Swept, pane: u64, highest: Level| {
        swept
            .gate
            .set_pane_place(pane, None, format!("pane-{pane}"));
        assert!(swept.gate.set_pane_level(pane, highest));
    };
    // A pane no call names is held to level 1.
    for tool in tool_sweep::realistic(&names) {
        let swept = swept_gate::swept();
        held(&swept, 3, Level::Read);
        let before = swept.protected();

        swept.let_through(&tool).await;

        assert_eq!(
            swept_gate::changed(&before, &swept.protected()),
            Vec::<String>::new(),
            "{tool:?}"
        );
        assert_eq!(
            swept.gate.pane_levels(),
            BTreeMap::from([(3, Level::Read)]),
            "{tool:?}"
        );
    }
    // The pane of the call is held.
    for highest in [Level::Read, Level::Navigate, Level::Write] {
        for tool in tool_sweep::realistic(&names) {
            let swept = swept_gate::swept();
            held(&swept, names.pane, highest);
            let before = swept.protected();

            let touches = tool.pane() == Some(names.pane) || tool.second_pane() == Some(names.pane);
            if touches && tool.level() > highest {
                let answer = swept.call(tool.clone()).await;
                assert_eq!(code(&answer), Some(RefusalCode::Level), "{tool:?}");
            } else {
                swept.let_through(&tool).await;
            }

            assert_eq!(
                swept_gate::changed(&before, &swept.protected()),
                Vec::<String>::new(),
                "{tool:?} at {highest:?}"
            );
            assert_eq!(
                swept.gate.pane_levels(),
                BTreeMap::from([(names.pane, highest)]),
                "{tool:?}"
            );
        }
    }
    // What the sweep compares does see a level that changes.
    let swept = swept_gate::swept();
    held(&swept, names.pane, Level::Read);
    let before = swept.protected();
    assert!(swept.gate.set_pane_level(names.pane, Level::Write));
    assert!(swept_gate::changed(&before, &swept.protected())
        .iter()
        .any(|part| part == "the highest levels of panes"));
}

/// Finding H1 of the review of 25 December 2026, for the levels: an entry
/// that says another session now keeps its seal for the session of before,
/// whatever is done to the level of the other one; and the user gets the
/// other one back to the highest level.
///
/// Fails if `Gate::level_ids_where` hands out the id of an entry whose seal
/// was made for another session: raising "pane-2" then drops the seal, and
/// "pane-1" is at the highest level again.
#[tokio::test]
async fn a_level_whose_entry_names_another_session_holds_on_where_it_was_sealed() {
    let setup = setup();
    setup.shows(1, "pane-1");
    setup.shows(2, "pane-2");
    assert!(setup.gate.set_pane_level(1, Level::Navigate));
    let (id, _) = setup.kept().remove(0);
    setup
        .store
        .put(PANE_LEVEL_KIND, &id, &level_of("pane-2", 2))
        .unwrap();
    assert_eq!(setup.gate.pane_level(1), Level::Navigate, "by its seal");
    assert_eq!(setup.gate.pane_level(2), Level::Navigate, "by the entry");

    assert!(setup.gate.set_pane_level(2, Level::Run));
    assert_eq!(setup.gate.pane_level(2), Level::Run);
    assert_eq!(setup.gate.pane_level(1), Level::Navigate, "not its level");

    // The same where the other session ends.
    setup
        .store
        .put(PANE_LEVEL_KIND, &id, &level_of("pane-2", 2))
        .unwrap();
    setup.gate.end_switch(2, None, "pane-2");
    assert_eq!(setup.gate.pane_level(1), Level::Navigate);
}
