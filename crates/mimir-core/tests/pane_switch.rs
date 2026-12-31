//! The switch "simple commands without a question" of a pane, kept as long
//! as the pane and its tmux session exist (`docs/SPEC.md`, "Einfache Befehle
//! ohne Frage, je Pane"; owner's decision D7: "wenn eine PANE + TMUX noch
//! besteht solllte das ggf. erhalten bleiben"), and what a client may do in
//! each pane (`list_pane_rights`).
//!
//! The switch is an entry that grants a right: it counts only with its
//! seal, holds for one session and no other, and ends with the pane or the
//! session. The vault is a place in memory that the test opens and locks;
//! the store is a real one in a directory of its own.

use std::sync::{Arc, Mutex};

use mimir_core::access::{
    AccessSettings, Carried, ClientInfo, Confirmation, DeveloperMode, Executor, Gate, Offer,
    PanePermission, PaneSession, PaneSite, Refusal, Reply, Role, SealedKind, Service, Verdict,
    PANE_SIMPLE, SWITCH_KIND,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditSink};
use mimir_core::seal::{MemorySeals, SealState, Seals, PROFILE_KIND, SESSION_KIND};
use mimir_core::store::testing::RawStore;
use mimir_core::store::Store;
use mimir_proto::control::{
    Levels, PaneInfo, PaneRights, RefusalCode, ServerMessage, SetInfo, Tool,
};
use mimir_proto::ssh::{SshProfile, SshPurpose};
use serde_json::{json, Value};

const PROFILE: &str = "0123456789abcdef0123456789abcdef";
const ON_HOST: &str = "mimir-01234567-0123456789ab";
/// When tmux made the sessions of these tests.
const MADE: u64 = 1_766_000_000;

struct Log(Mutex<Vec<AuditEntry>>);

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        self.0.lock().unwrap().push(entry.clone());
        Ok(())
    }
}

/// A window with the panes 1 to 4, whose shells wait at their prompt.
struct Window {
    answer: Mutex<Verdict>,
    asked: Mutex<usize>,
}

impl Executor for Window {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        let panes = (1..=4)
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
        Box::pin(async { false })
    }

    fn confirm_offer(&self, _question: Confirmation, _offer: Offer) -> Reply<'_, Verdict> {
        *self.asked.lock().unwrap() += 1;
        let answer = *self.answer.lock().unwrap();
        Box::pin(async move { answer })
    }

    fn shell_waits(&self, _pane: u64) -> Reply<'_, Option<bool>> {
        Box::pin(async { Some(true) })
    }
}

struct Setup {
    gate: Gate,
    window: Arc<Window>,
    place: Arc<MemorySeals>,
    seals: Seals,
    store: Arc<Store>,
    log: Arc<Log>,
    directory: tempfile::TempDir,
}

fn setup_with(place: Arc<MemorySeals>) -> Setup {
    let directory = tempfile::tempdir().unwrap();
    let window = Arc::new(Window {
        answer: Mutex::new(Verdict::Refuse),
        asked: Mutex::new(0),
    });
    let log = Arc::new(Log(Mutex::new(Vec::new())));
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

/// A gate as a start of Mimir makes it.
fn started(
    window: &Arc<Window>,
    log: &Arc<Log>,
    seals: &Seals,
    store: &Arc<Store>,
    directory: &tempfile::TempDir,
) -> Gate {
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
    gate.use_seals(seals.clone());
    gate.use_store(store.clone(), directory.path().to_owned());
    gate
}

/// With the vault open.
fn setup() -> Setup {
    setup_with(MemorySeals::open())
}

impl Setup {
    /// Mimir ends and starts again: the core closes every pane, and a new
    /// gate reads the same store.
    fn restart(&mut self) {
        for pane in 1..=4 {
            self.gate.forget_pane(pane);
        }
        self.gate = started(
            &self.window,
            &self.log,
            &self.seals,
            &self.store,
            &self.directory,
        );
    }

    /// The live entries of the switches, with their ids.
    fn kept(&self) -> Vec<(String, Value)> {
        self.store
            .raw_list::<Value>(SWITCH_KIND)
            .unwrap()
            .live()
            .map(|entry| (entry.id.clone(), entry.value.clone().unwrap()))
            .collect()
    }

    /// The words of the log about switching, with their panes.
    fn switched(&self) -> Vec<(&'static str, Option<u64>)> {
        self.log
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|entry| entry.tool.starts_with("simple_commands"))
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

    /// Whether `git status` runs in this pane without a question.
    async fn runs_unasked(&self, pane: u64) -> bool {
        let before = *self.window.asked.lock().unwrap();
        let answer = self
            .call(Tool::RunCommand {
                pane,
                command: "git status".to_owned(),
            })
            .await;
        let asked = *self.window.asked.lock().unwrap() > before;
        let done = matches!(answer, ServerMessage::Done { .. });
        assert_eq!(done, !asked, "{answer:?}");
        done
    }
}

fn here(session: &str, created: u64) -> PaneSession {
    PaneSession {
        profile: None,
        session: session.to_owned(),
        created,
    }
}

fn on_host(created: u64) -> PaneSession {
    PaneSession {
        profile: Some(PROFILE.to_owned()),
        session: ON_HOST.to_owned(),
        created,
    }
}

fn value(session: &str, created: u64) -> Value {
    json!({"profile": null, "session": session, "created": created, "simple_commands": true})
}

const WITH_SSH: DeveloperMode = DeveloperMode {
    on: true,
    ssh: true,
    off_at_start: false,
};

/// Takes an entry away as the page "AI" lists it right now.
fn discard_listed(gate: &Gate, kind: SealedKind, id: &str) -> bool {
    let listed = gate.unconfirmed();
    let shown = listed
        .iter()
        .find(|entry| entry.kind == kind && entry.id == id);
    shown.is_some_and(|entry| gate.discard(gate.clicked(), entry))
}

#[tokio::test]
async fn the_switch_comes_back_with_the_pane_and_its_session_after_a_restart() {
    let mut setup = setup();
    setup.gate.set_pane_session(1, here("pane-1", MADE));
    assert!(setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, true));
    assert_eq!(setup.kept().len(), 1);
    assert_eq!(setup.kept()[0].1, value("pane-1", MADE));

    setup.restart();

    // Nothing before the session of a pane is known; then the pane has it
    // back, under its new number.
    assert!(setup.gate.simple_commands_panes().is_empty());
    setup.gate.set_pane_session(3, here("pane-1", MADE));
    setup.gate.set_pane_session(2, here("pane-2", MADE));
    assert!(setup.runs_unasked(3).await);
    assert!(!setup.runs_unasked(2).await, "another session asks");
    let last = setup.log.0.lock().unwrap().clone();
    assert!(last
        .iter()
        .any(|entry| entry.pane == Some(3) && entry.allowed_by.as_deref() == Some(PANE_SIMPLE)));
    // The user switched it once; the restart is no switching.
    assert_eq!(setup.switched(), [("simple_commands_on", Some(1))]);
}

#[tokio::test]
async fn it_does_not_survive_its_session_nor_move_to_another_of_the_same_name() {
    let mut setup = setup();
    setup.gate.set_pane_session(1, here("pane-1", MADE));
    assert!(setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, true));
    let (id, kept) = setup.kept().remove(0);

    setup.restart();

    // The machine was started anew: a session of the same name, made later.
    setup.gate.set_pane_session(2, here("pane-1", MADE + 1));
    assert!(!setup.runs_unasked(2).await);
    assert!(
        setup.kept().is_empty(),
        "the entry of the old one has ended"
    );
    // Its seal has gone too: the old file put back counts for nothing, also
    // for the old session.
    setup.store.put(SWITCH_KIND, &id, &kept).unwrap();
    setup.gate.set_pane_session(3, here("pane-1", MADE));
    assert!(!setup.runs_unasked(3).await);
}

#[tokio::test]
async fn a_session_of_the_same_name_on_another_host_is_another_session() {
    let setup = setup();
    setup.gate.set_pane_session(1, here(ON_HOST, MADE));
    assert!(setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, true));
    assert!(setup.gate.set_developer_unticketed(WITH_SSH));

    setup.gate.set_pane_session(2, on_host(MADE));

    assert!(!setup.gate.simple_commands_unasked(2));
    assert!(setup.gate.simple_commands_unasked(1), "its own stays");
}

#[tokio::test]
async fn it_ends_with_the_pane_and_with_the_session() {
    let setup = setup();
    for (pane, name) in [(1, "pane-1"), (2, "pane-2"), (3, "pane-3")] {
        setup.gate.set_pane_session(pane, here(name, MADE));
        assert!(setup
            .gate
            .set_simple_commands_unticketed(pane, PaneSite::Local, true));
    }

    // The window says that pane 1 is gone for good.
    setup.gate.forget_pane(1);
    setup.gate.end_switch(1, None, "pane-1");
    let names = |setup: &Setup| -> Vec<Value> {
        let mut names: Vec<Value> = setup
            .kept()
            .into_iter()
            .map(|(_, kept)| kept["session"].clone())
            .collect();
        names.sort_by_key(Value::to_string);
        names
    };
    assert_eq!(names(&setup), ["pane-2", "pane-3"]);
    assert_eq!(
        setup.switched().last(),
        Some(&("simple_commands_off", Some(1)))
    );

    // At a start: a session that is gone takes its switch along, but only
    // where the list of sessions is known.
    setup.gate.end_gone_switches(None, Some(&[]));
    assert_eq!(names(&setup).len(), 2);
    setup
        .gate
        .end_gone_switches(Some(&["pane-3".to_owned()]), None);
    assert_eq!(names(&setup), ["pane-3"]);

    // Switched off by the user: no entry says so, there is just none.
    assert!(!setup
        .gate
        .set_simple_commands_unticketed(3, PaneSite::Local, false));
    assert!(setup.kept().is_empty());
}

#[tokio::test]
async fn a_planted_switch_without_its_seal_does_not_hold_and_is_listed_to_confirm() {
    let setup = setup();
    setup.gate.set_pane_session(1, here("pane-1", MADE));
    let id = Store::new_id().unwrap();
    setup
        .store
        .put(SWITCH_KIND, &id, &value("pane-1", MADE))
        .unwrap();

    assert!(!setup.runs_unasked(1).await);
    let listed = setup.gate.unconfirmed();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].kind, SealedKind::PaneSwitch);
    assert_eq!(listed[0].what, "pane-1");

    // Changed after the page showed it: nothing is sealed.
    setup
        .store
        .put(SWITCH_KIND, &id, &value("pane-1", MADE + 5))
        .unwrap();
    assert!(!setup.gate.confirm(setup.gate.clicked(), &listed[0]));
    // Confirmed as shown, it holds.
    setup
        .store
        .put(SWITCH_KIND, &id, &value("pane-1", MADE))
        .unwrap();
    let listed = setup.gate.unconfirmed();
    assert!(setup.gate.confirm(setup.gate.clicked(), &listed[0]));
    assert!(setup.runs_unasked(1).await);
    assert!(setup.gate.unconfirmed().is_empty());

    // And one taken away on the page is gone.
    let other = Store::new_id().unwrap();
    setup
        .store
        .put(SWITCH_KIND, &other, &value("pane-9", MADE))
        .unwrap();
    assert!(discard_listed(&setup.gate, SealedKind::PaneSwitch, &other));
    assert_eq!(setup.kept().len(), 1);
}

#[tokio::test]
async fn a_sealed_switch_pointed_at_another_session_holds_for_none() {
    let setup = setup();
    setup.gate.set_pane_session(1, here("pane-1", MADE));
    setup.gate.set_pane_session(2, here("pane-2", MADE));
    assert!(setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, true));
    let (id, _) = setup.kept().remove(0);

    setup
        .store
        .put(SWITCH_KIND, &id, &value("pane-2", MADE))
        .unwrap();

    assert!(setup.gate.simple_commands_panes().is_empty());
    assert_eq!(setup.gate.unconfirmed().len(), 1);
}

#[tokio::test]
async fn while_the_vault_is_locked_no_switch_holds_and_none_can_be_switched_on() {
    let setup = setup();
    setup.gate.set_pane_session(1, here("pane-1", MADE));
    setup.gate.set_pane_session(2, here("pane-2", MADE));
    assert!(setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, true));
    // Pane 4 has no known session: in memory only.
    assert!(setup
        .gate
        .set_simple_commands_unticketed(4, PaneSite::Local, true));
    let before = setup.kept();
    let logged = setup.switched().len();

    setup.place.lock();

    assert_eq!(setup.gate.seal_state(), SealState::Locked);
    assert!(setup.gate.simple_commands_panes().is_empty());
    assert!(!setup.runs_unasked(1).await);
    for pane in [2, 3] {
        assert!(!setup
            .gate
            .set_simple_commands_unticketed(pane, PaneSite::Local, true));
    }
    assert_eq!(setup.kept(), before, "nothing is written");
    assert_eq!(setup.switched().len(), logged, "nothing is logged");

    // Opened again, what the user left holds again.
    setup.place.unlock();
    let on: Vec<u64> = setup.gate.simple_commands_panes().into_iter().collect();
    assert_eq!(on, [1, 4]);
}

#[tokio::test]
async fn switched_off_while_the_vault_is_locked_it_stays_off_and_its_copy_counts_for_nothing() {
    let setup = setup();
    setup.gate.set_pane_session(1, here("pane-1", MADE));
    assert!(setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, true));
    let (id, kept) = setup.kept().remove(0);
    setup.place.lock();

    assert!(!setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, false));
    assert!(setup.kept().is_empty());
    setup.store.put(SWITCH_KIND, &id, &kept).unwrap();
    setup.place.unlock();

    assert!(!setup.gate.simple_commands_unasked(1));
}

#[tokio::test]
async fn without_a_vault_the_switch_counts_as_stored() {
    let mut setup = setup_with(MemorySeals::not_set_up());
    setup.gate.set_pane_session(1, here("pane-1", MADE));
    assert!(setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, true));

    setup.restart();

    setup.gate.set_pane_session(2, here("pane-1", MADE));
    assert!(setup.gate.simple_commands_unasked(2));
    assert_eq!(setup.place.writes(), 0);
}

#[tokio::test]
async fn an_isolated_pane_loses_the_switch_for_good() {
    let mut setup = setup();
    setup.gate.set_pane_session(1, here("pane-1", MADE));
    assert!(setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, true));

    setup.gate.set_isolated_unticketed(1, true);
    assert!(setup.kept().is_empty());
    setup.gate.set_isolated_unticketed(1, false);
    assert!(!setup.gate.simple_commands_unasked(1));

    // A pane that comes back isolated ends the switch of its session, too.
    assert!(setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, true));
    setup.restart();
    setup.gate.set_isolated_unticketed(2, true);
    setup.gate.set_pane_session(2, here("pane-1", MADE));
    assert!(setup.kept().is_empty());
}

#[tokio::test]
async fn the_end_of_the_developer_mode_ends_the_switches_on_hosts_for_good() {
    let mut setup = setup();
    assert!(setup.gate.set_developer_unticketed(WITH_SSH));
    setup.gate.set_pane_session(1, on_host(MADE));
    setup.gate.set_pane_session(2, here("pane-2", MADE));
    assert!(setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Ssh, true));
    assert!(setup
        .gate
        .set_simple_commands_unticketed(2, PaneSite::Local, true));

    // With the mode it comes back after a restart.
    setup.restart();
    setup.gate.set_pane_session(1, on_host(MADE));
    setup.gate.set_pane_session(2, here("pane-2", MADE));
    assert!(setup.gate.simple_commands_unasked(1));

    // A locked vault takes the mode away for a while and ends nothing.
    setup.place.lock();
    assert!(!setup.gate.simple_commands_unasked(1));
    setup.place.unlock();
    assert!(setup.gate.simple_commands_unasked(1));

    assert!(setup
        .gate
        .set_developer_unticketed(DeveloperMode::default()));
    assert_eq!(
        setup.switched().last(),
        Some(&("simple_commands_off", Some(1)))
    );
    assert!(setup.gate.set_developer_unticketed(WITH_SSH));
    assert!(!setup.gate.simple_commands_unasked(1));
    assert!(
        setup.gate.simple_commands_unasked(2),
        "this machine's stays"
    );

    // A mode that is off after every start takes them with it.
    assert!(setup.gate.set_developer_unticketed(DeveloperMode {
        off_at_start: true,
        ..WITH_SSH
    }));
    assert!(setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Ssh, true));
    setup.restart();
    assert_eq!(setup.kept().len(), 1);
}

#[tokio::test]
async fn a_switch_set_before_the_session_was_known_is_kept_once_it_is() {
    let setup = setup();
    assert!(setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, true));
    assert!(setup.kept().is_empty());

    setup.gate.set_pane_session(1, here("pane-1", MADE));

    assert_eq!(setup.kept().len(), 1);
    assert!(setup.gate.simple_commands_unasked(1));
    // A closed pane takes nothing any more.
    setup.gate.forget_pane(1);
    setup.gate.set_pane_session(1, here("pane-7", MADE));
    assert!(!setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, true));
}

#[tokio::test]
async fn an_entry_mimir_would_not_write_is_not_used() {
    let setup = setup_with(MemorySeals::not_set_up());
    setup.gate.set_pane_session(1, here("pane-1", MADE));
    for wrong in [
        json!({"profile": null, "session": "pane-1", "created": MADE, "simple_commands": false}),
        json!({"profile": null, "session": "pane-1", "created": 0, "simple_commands": true}),
        json!({"profile": null, "session": "pane-1", "simple_commands": true}),
        json!({"profile": "x", "session": "pane-1", "created": MADE, "simple_commands": true}),
        json!({"profile": null, "session": "=pane-1", "created": MADE, "simple_commands": true}),
        json!({"profile": null, "session": "pane-1", "created": MADE, "simple_commands": true,
               "every_pane": true}),
    ] {
        let id = Store::new_id().unwrap();
        setup.store.put(SWITCH_KIND, &id, &wrong).unwrap();
        assert!(!setup.gate.simple_commands_unasked(1), "{wrong}");
    }
}

/// Finding L6 of the audit of 24 December 2026: the panes with the switch
/// left out the isolated ones and those a seal holds back, but not a pane
/// whose profile is a server by its entry; `current_access` told its
/// number. Fails if `Gate::simple_commands_panes` filters with
/// `withheld_panes` again in the place of `hidden_panes`.
#[tokio::test]
async fn a_pane_whose_profile_became_a_server_is_not_named_with_its_switch() {
    let setup = setup();
    setup.gate.set_pane_session(3, here("pane-3", MADE));
    assert!(setup
        .gate
        .set_simple_commands_unticketed(3, PaneSite::Local, true));
    assert!(setup.gate.simple_commands_panes().contains(&3));

    // The user makes the profile of the pane a server afterwards.
    let server = SshProfile {
        name: "mail".to_owned(),
        host: "10.0.0.9".to_owned(),
        purpose: Some(SshPurpose::Server),
        ..SshProfile::default()
    };
    setup.store.put(PROFILE_KIND, PROFILE, &server).unwrap();
    setup.gate.set_pane_profile(3, PROFILE.to_owned());

    assert!(!setup.gate.simple_commands_panes().contains(&3));
    assert!(!setup.gate.simple_commands_unasked(3));
    let answer = setup.call(Tool::CurrentAccess {}).await;
    let ServerMessage::Access {
        simple_commands_unasked,
        ..
    } = answer
    else {
        panic!("not what a client may do: {answer:?}");
    };
    assert_eq!(simple_commands_unasked, Vec::<u64>::new());
}

#[tokio::test]
async fn the_rights_in_the_panes_are_told_without_the_panes_kept_from_clients() {
    let setup = setup();
    // Pane 1: simple commands and a permission. Pane 2: isolated. Pane 3:
    // on a server. Pane 4: held back, its entry has no seal.
    setup.gate.set_pane_session(1, here("pane-1", MADE));
    assert!(setup
        .gate
        .set_simple_commands_unticketed(1, PaneSite::Local, true));
    *setup.window.answer.lock().unwrap() = Verdict::ForPane;
    assert!(matches!(
        setup.call(Tool::ClosePane { pane: 1 }).await,
        ServerMessage::Done { .. }
    ));
    setup.gate.set_isolated_unticketed(2, true);
    let server = SshProfile {
        name: "mail".to_owned(),
        host: "10.0.0.9".to_owned(),
        purpose: Some(SshPurpose::Server),
        ..SshProfile::default()
    };
    setup.store.put(PROFILE_KIND, PROFILE, &server).unwrap();
    setup.gate.set_pane_profile(3, PROFILE.to_owned());
    let entry = Store::new_id().unwrap();
    setup
        .store
        .put(
            SESSION_KIND,
            &entry,
            &json!({"profile": null, "session": "work", "isolated": false}),
        )
        .unwrap();
    setup.gate.hold_pane(4, entry);

    let answer = setup.call(Tool::ListPaneRights {}).await;

    // One number for all three, and nothing of why.
    assert_eq!(
        answer,
        ServerMessage::PaneRights {
            id: 1,
            panes: vec![PaneRights {
                pane: 1,
                highest: None,
                simple_commands_unasked: true,
                auto_mode: false,
                permissions: 1,
                approval_sets: Vec::new(),
            }],
            isolated: 3,
            // The one that comes with Mimir: it is there and on nowhere.
            approval_sets: vec![SetInfo {
                name: "Review, read only".to_owned(),
                rules: 9,
            }],
        }
    );
    let ServerMessage::Panes {
        panes, isolated, ..
    } = setup.call(Tool::ListPanes {}).await
    else {
        panic!("no panes");
    };
    assert_eq!((panes.len(), isolated), (1, 3), "as list_panes tells it");
    // The page is told which permission; the client is not.
    assert_eq!(
        setup.gate.pane_permissions().get(&1),
        Some(&vec![PanePermission::Tool("close_pane".to_owned())])
    );
    let wire = serde_json::to_string(&answer).unwrap();
    assert!(!wire.contains("close_pane"), "{wire}");
    // It is in the log like every call.
    assert!(setup
        .log
        .0
        .lock()
        .unwrap()
        .iter()
        .any(|entry| entry.tool == "list_pane_rights" && entry.level == Some(1)));

    // Taken away on the page: the next call asks.
    setup.gate.drop_pane_permissions(1);
    assert!(setup.gate.pane_permissions().is_empty());
    *setup.window.answer.lock().unwrap() = Verdict::Refuse;
    assert!(matches!(
        setup.call(Tool::ClosePane { pane: 1 }).await,
        ServerMessage::Refused {
            code: RefusalCode::NotConfirmed,
            ..
        }
    ));
}

#[tokio::test]
async fn the_rights_in_the_panes_need_level_one() {
    let setup = setup();
    setup.gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels {
            read: false,
            navigate: true,
            write: true,
            run: true,
        },
    });
    assert!(matches!(
        setup.call(Tool::ListPaneRights {}).await,
        ServerMessage::Refused {
            code: RefusalCode::Level,
            ..
        }
    ));
}
