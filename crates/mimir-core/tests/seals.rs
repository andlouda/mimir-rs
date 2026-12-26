//! Seals over what grants rights (`docs/SPEC.md`, "Siegel über Einträge, die
//! Rechte geben oder etwas verbergen"; owner's decision D0 of 22 December
//! 2026: "das klingt gut doch"). The vault is a place in memory that the
//! test sets up, opens and locks; the store is a real one in a directory of
//! its own. Every case of the lead's brief has its test here: no vault,
//! locked, open with a valid seal, open with tampered content, an older
//! version put back, a missing seal, opening releases at once, nothing is
//! written while locked. That the control interface cannot tell a pane a
//! seal keeps back from a missing one is in `tests/access.rs`.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use mimir_core::access::{
    isolated_by_seal, AccessSettings, Allows, Carried, ClientInfo, Confirmation, DeveloperMode,
    Executor, Gate, IsolatedBySeal, Refusal, Reply, Role, SealedBefore, SealedKind, Service,
    DANGER_KIND, DEVELOPER_KIND, RULE_KIND, SEAL_CONFIRMED, SEAL_DISCARDED,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditSink};
use mimir_core::seal::{
    MemorySeals, SealState, Seals, INDEX_NAME, KEY_NAME, PROFILE_KIND, PROFILE_NOT_SEALED,
    PROFILE_SEALED, SESSION_KIND,
};
use mimir_core::secrets::{Secret, Vault};
use mimir_core::store::testing::RawStore;
use mimir_core::store::Store;
use mimir_proto::control::{Levels, PaneInfo, ProfileInfo, RefusalCode, ServerMessage, Tool};
use mimir_proto::ssh::{
    HookMode, HostAgents, OtherKeysAnswer, SshAuth, SshJump, SshLogin, SshProfile, SshPurpose,
    SshShell,
};
use mimir_proto::RecordLevel;

#[path = "support/swept_gate.rs"]
mod swept_gate;
#[path = "support/tool_sweep.rs"]
mod tool_sweep;

const PROFILE: &str = "0123456789abcdef0123456789abcdef";

struct Log(Mutex<Vec<AuditEntry>>);

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        self.0.lock().unwrap().push(entry.clone());
        Ok(())
    }
}

/// A window without panes that says no to every question and does what it
/// is asked without a word.
struct Window;

impl Executor for Window {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn carry_out(&self, _tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        Box::pin(async { Ok(Carried::Done) })
    }

    fn confirm(&self, _question: Confirmation) -> Reply<'_, bool> {
        Box::pin(async { false })
    }
}

struct Setup {
    gate: Gate,
    place: Arc<MemorySeals>,
    seals: Seals,
    store: Arc<Store>,
    log: Arc<Log>,
    directory: tempfile::TempDir,
}

/// A gate with every level on, a store, and a vault in the state `place`
/// is in.
fn setup_with(place: Arc<MemorySeals>) -> Setup {
    let directory = tempfile::tempdir().unwrap();
    let log = Arc::new(Log(Mutex::new(Vec::new())));
    let gate = Gate::with_clock(Arc::new(Window), log.clone(), || 1_000_000);
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: true,
            write: true,
            run: true,
        },
    });
    let seals = Seals::new(place.clone());
    gate.use_seals(seals.clone());
    let store = Arc::new(Store::open(directory.path()).unwrap());
    gate.use_store(store.clone(), directory.path().to_owned());
    Setup {
        gate,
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
    /// What a start of Mimir reads from the store again, as a new gate on
    /// the same store and the same vault does.
    fn restart(&self) -> Gate {
        let gate = Gate::with_clock(Arc::new(Window), self.log.clone(), || 1_000_000);
        gate.set_settings_unticketed(self.gate.settings());
        gate.use_seals(self.seals.clone());
        gate.use_store(self.store.clone(), self.directory.path().to_owned());
        gate
    }

    /// Every entry of the kinds that grant rights, as the store has them on
    /// disk, with their times: what a test compares to show nothing was
    /// written.
    fn on_disk(&self) -> Vec<(String, String, u64, Option<serde_json::Value>)> {
        let mut all = Vec::new();
        for kind in [
            RULE_KIND,
            DEVELOPER_KIND,
            PROFILE_KIND,
            SESSION_KIND,
            DANGER_KIND,
        ] {
            let listing = self.store.raw_list::<serde_json::Value>(kind).unwrap();
            for entry in listing.entries {
                all.push((kind.to_owned(), entry.id, entry.modified, entry.value));
            }
        }
        all
    }
}

const DEVELOPER_ON: DeveloperMode = DeveloperMode {
    on: true,
    ssh: true,
    off_at_start: false,
};

fn rule_value(tool: &str) -> serde_json::Value {
    serde_json::json!({ "tool": tool })
}

/// An agent host, as the window would save it.
fn agent_host() -> SshProfile {
    SshProfile {
        name: "Build box".to_owned(),
        host: "10.0.0.5".to_owned(),
        user: "dev".to_owned(),
        agent_host: true,
        purpose: Some(SshPurpose::AgentHost),
        ..SshProfile::default()
    }
}

fn session(isolated: bool) -> serde_json::Value {
    serde_json::json!({"profile": null, "session": "work", "isolated": isolated})
}

/// The user presses "Confirm" at the entry the page "AI" lists for this
/// kind and id, as the page shows it: `false` if it lists none.
fn confirm_listed(gate: &Gate, kind: SealedKind, id: &str) -> bool {
    let listed = gate.unconfirmed();
    let shown = listed
        .iter()
        .find(|entry| entry.kind == kind && entry.id == id);
    shown.is_some_and(|entry| gate.confirm(gate.clicked(), entry))
}

fn client() -> ClientInfo {
    ClientInfo {
        role: Role::Test,
        name: "test".to_owned(),
    }
}

fn barred(answer: &ServerMessage) -> bool {
    matches!(
        answer,
        ServerMessage::Refused {
            code: RefusalCode::Barred,
            ..
        }
    )
}

// Case 1: no vault. Mimir works as before seals.

/// Takes an entry away as the page "AI" lists it right now.
fn discard_listed(gate: &Gate, kind: SealedKind, id: &str) -> bool {
    let listed = gate.unconfirmed();
    let shown = listed
        .iter()
        .find(|entry| entry.kind == kind && entry.id == id);
    shown.is_some_and(|entry| gate.discard(gate.clicked(), entry))
}

#[tokio::test]
async fn without_a_vault_every_entry_counts_as_stored_and_the_page_says_so() {
    let setup = setup_with(MemorySeals::not_set_up());
    let id = Store::new_id().unwrap();
    setup
        .store
        .put(RULE_KIND, &id, &rule_value("focus_pane"))
        .unwrap();
    setup
        .store
        .put(PROFILE_KIND, PROFILE, &agent_host())
        .unwrap();
    let developer = Store::new_id().unwrap();
    setup
        .store
        .put(DEVELOPER_KIND, &developer, &DEVELOPER_ON)
        .unwrap();
    let gate = setup.restart();

    assert_eq!(gate.seal_state(), SealState::NoVault);
    assert_eq!(gate.rules().len(), 1, "a rule counts as stored");
    assert!(gate.developer().on, "the developer mode counts as stored");
    let answer = gate
        .call(
            &client(),
            1,
            Tool::ListHostSessions {
                profile: PROFILE.to_owned(),
            },
        )
        .await;
    assert!(!barred(&answer), "an agent host is no server: {answer:?}");
    assert!(gate.unconfirmed().is_empty(), "nothing to confirm");
    // A pane of a remembered session is reachable, as before.
    let entry = Store::new_id().unwrap();
    setup
        .store
        .put(SESSION_KIND, &entry, &session(false))
        .unwrap();
    gate.hold_pane(2, entry);
    assert!(!gate.is_isolated(2));
    // Writing works as before, and nothing is put into a vault.
    assert!(gate.add_rule(&Allows::Host("docs.example.net".to_owned())));
    assert!(gate.set_developer_unticketed(DeveloperMode::default()));
    assert_eq!(setup.place.writes(), 0);
}

// Case 2: the vault is there and locked.

#[tokio::test]
async fn with_the_vault_locked_nothing_grants() {
    let setup = setup();
    assert!(setup.gate.add_rule(&Allows::Tool("focus_pane".to_owned())));
    assert!(setup.gate.set_developer_unticketed(DEVELOPER_ON));
    setup
        .store
        .put(PROFILE_KIND, PROFILE, &agent_host())
        .unwrap();
    assert!(confirm_listed(&setup.gate, SealedKind::Profile, PROFILE));
    let entry = Store::new_id().unwrap();
    setup
        .store
        .put(SESSION_KIND, &entry, &session(false))
        .unwrap();
    setup.seals.after_write(
        &setup.store,
        SESSION_KIND,
        &entry,
        None,
        Some(&session(false)),
        true,
        false,
    );
    setup.gate.hold_pane(2, entry);
    assert_eq!(setup.gate.rules().len(), 1);
    assert!(setup.gate.developer().on);
    assert!(!setup.gate.is_isolated(2));

    setup.place.lock();

    assert_eq!(setup.gate.seal_state(), SealState::Locked);
    assert!(setup.gate.rules().is_empty(), "no rule holds");
    assert!(!setup.gate.developer().on, "the developer mode is off");
    assert_eq!(
        setup.gate.developer_switches(),
        DEVELOPER_ON,
        "the switches stay as the user left them"
    );
    let answer = setup
        .gate
        .call(
            &client(),
            1,
            Tool::ListHostSessions {
                profile: PROFILE.to_owned(),
            },
        )
        .await;
    assert!(barred(&answer), "a profile counts as a server: {answer:?}");
    assert!(setup.gate.is_isolated(2), "the pane is kept from clients");
    assert!(
        !setup.gate.isolated_by_user(2),
        "but it is no isolation of the user's"
    );
    assert!(setup.gate.unconfirmed().is_empty(), "nothing can be told");
    // The page lists the rules as the user left them, and says they do not
    // count until the vault is open.
    assert_eq!(setup.gate.rules_as_left().len(), 1);
}

#[test]
fn opening_the_vault_releases_everything_at_once_without_a_restart() {
    let setup = setup();
    assert!(setup.gate.add_rule(&Allows::Tool("focus_pane".to_owned())));
    assert!(setup.gate.set_developer_unticketed(DEVELOPER_ON));
    let entry = Store::new_id().unwrap();
    setup
        .store
        .put(SESSION_KIND, &entry, &session(false))
        .unwrap();
    setup.seals.after_write(
        &setup.store,
        SESSION_KIND,
        &entry,
        None,
        Some(&session(false)),
        true,
        false,
    );
    setup.gate.hold_pane(2, entry);
    setup.place.lock();
    assert!(setup.gate.rules().is_empty());
    assert!(setup.gate.is_isolated(2));

    setup.place.unlock();

    // The same gate, the same pane: as before the lock.
    assert_eq!(
        setup.gate.seal_state(),
        SealState::Open {
            rollback_checked: true
        }
    );
    assert_eq!(setup.gate.rules().len(), 1);
    assert!(setup.gate.developer().on);
    assert!(!setup.gate.is_isolated(2));
    assert!(setup.gate.withheld_panes().is_empty());
}

/// The lead's decision 2: the restrictive reading is never kept as if it
/// were the user's. Whatever the gate is asked while the vault is locked,
/// and whatever would give a right, nothing is written into the store or
/// the vault; opening it gives back exactly what was stored.
///
/// Since 24 December 2026 (finding D7 of the review of that day) what the
/// user takes away is written while the vault is locked: the two calls
/// that did so here (`set_developer` to off, `remove_rule`) are in
/// `tests/taken_at_click.rs` now, where they change the store on purpose.
#[test]
fn nothing_is_written_while_the_vault_is_locked_and_opening_restores_exactly_what_was_kept() {
    let setup = setup();
    assert!(setup.gate.add_rule(&Allows::Tool("focus_pane".to_owned())));
    assert!(setup.gate.set_developer_unticketed(DEVELOPER_ON));
    assert!(setup
        .gate
        .add_own_pattern(&["terraform".to_owned(), "apply".to_owned()]));
    let rule = setup.gate.rules()[0].clone();
    let pattern = setup.gate.own_patterns()[0].id.clone();
    let entry = Store::new_id().unwrap();
    setup
        .store
        .put(SESSION_KIND, &entry, &session(false))
        .unwrap();
    setup.seals.after_write(
        &setup.store,
        SESSION_KIND,
        &entry,
        None,
        Some(&session(false)),
        true,
        false,
    );
    setup.gate.hold_pane(2, entry);
    let kept = setup.on_disk();
    setup.place.lock();
    let writes = setup.place.writes();

    // Every way the window reads or changes rights while locked.
    let _ = setup.gate.rules();
    let _ = setup.gate.rules_as_left();
    let _ = setup.gate.developer();
    let _ = setup.gate.unconfirmed();
    let _ = setup.gate.withheld_panes();
    let _ = setup.gate.pattern_reading();
    let _ = setup.gate.is_isolated(2);
    assert!(!setup.gate.add_rule(&Allows::Tool("close_pane".to_owned())));
    assert!(!setup.gate.remove_own_pattern(&pattern));
    assert!(setup.gate.rights_wait_for_vault());
    // And a new gate, as after a restart with the vault locked.
    let again = setup.restart();
    let _ = again.developer();
    let _ = again.rules();

    assert_eq!(setup.on_disk(), kept, "the store is as it was");
    assert_eq!(setup.place.writes(), writes, "nothing went into the vault");
    assert_eq!(setup.gate.developer_switches(), DEVELOPER_ON);

    setup.place.unlock();
    assert_eq!(setup.gate.rules(), vec![rule]);
    assert!(setup.gate.developer().on);
    assert!(!setup.gate.is_isolated(2));
    assert_eq!(setup.on_disk(), kept);
}

// Case 3: the vault is open.

#[test]
fn a_rule_the_user_adds_with_the_vault_open_counts() {
    let setup = setup();
    assert!(setup.gate.add_rule(&Allows::Tool("focus_pane".to_owned())));
    assert_eq!(setup.gate.rules().len(), 1);
    assert!(setup.gate.unconfirmed().is_empty());
}

#[test]
fn a_rule_without_a_seal_allows_nothing_and_is_listed() {
    let setup = setup();
    let id = Store::new_id().unwrap();
    setup
        .store
        .put(RULE_KIND, &id, &rule_value("focus_pane"))
        .unwrap();

    assert!(setup.gate.rules().is_empty(), "a rule nobody sealed");
    assert!(setup
        .gate
        .unconfirmed()
        .iter()
        .any(|entry| entry.kind == SealedKind::Rule
            && entry.id == id
            && entry.what == "focus_pane"));
}

#[test]
fn a_sealed_rule_whose_content_was_changed_allows_nothing() {
    let setup = setup();
    assert!(setup.gate.add_rule(&Allows::Tool("focus_pane".to_owned())));
    let id = setup.gate.rules()[0].id.clone();
    setup
        .store
        .put(RULE_KIND, &id, &rule_value("close_pane"))
        .unwrap();

    assert!(setup.gate.rules().is_empty());
    assert!(setup
        .gate
        .unconfirmed()
        .iter()
        .any(|entry| entry.kind == SealedKind::Rule && entry.what == "close_pane"));
}

#[test]
fn a_sealed_rule_copied_to_another_id_or_kind_allows_nothing() {
    let setup = setup();
    assert!(setup.gate.add_rule(&Allows::Tool("focus_pane".to_owned())));
    let sealed = setup.gate.rules();
    let other = Store::new_id().unwrap();
    setup
        .store
        .put(RULE_KIND, &other, &rule_value("focus_pane"))
        .unwrap();
    setup
        .store
        .put(DEVELOPER_KIND, &sealed[0].id, &DEVELOPER_ON)
        .unwrap();
    let gate = setup.restart();

    assert_eq!(gate.rules(), sealed, "only the one that was sealed");
    assert!(
        !gate.developer().on,
        "a seal of a rule is no seal of a mode"
    );
}

/// An older version of the same entry, put back from a copy, has a seal
/// the index no longer holds.
#[test]
fn an_older_version_put_back_grants_nothing() {
    let setup = setup();
    assert!(setup.gate.set_developer_unticketed(DEVELOPER_ON));
    let id = setup
        .store
        .raw_list::<serde_json::Value>(DEVELOPER_KIND)
        .unwrap()
        .entries[0]
        .id
        .clone();
    let older = setup
        .store
        .raw_get::<serde_json::Value>(DEVELOPER_KIND, &id)
        .unwrap()
        .unwrap()
        .value
        .unwrap();
    // The user switches it off: sealed so.
    assert!(setup
        .gate
        .set_developer_unticketed(DeveloperMode::default()));
    // The copy of before is put back, and Mimir starts again.
    setup.store.put(DEVELOPER_KIND, &id, &older).unwrap();
    let gate = setup.restart();

    // Since 24 December 2026 (finding D8): what a file says without its
    // seal is not shown as the switches.
    assert_eq!(
        gate.developer_switches(),
        DeveloperMode::LEAST,
        "an entry that does not count says nothing of any switch"
    );
    assert!(!gate.developer().on, "and it does not hold");
    // A removed rule put back is no better.
    assert!(gate.add_rule(&Allows::Tool("focus_pane".to_owned())));
    let rule = gate.rules()[0].id.clone();
    assert!(gate.remove_rule(&rule));
    setup
        .store
        .put(RULE_KIND, &rule, &rule_value("focus_pane"))
        .unwrap();
    assert!(gate.rules().is_empty());
}

/// A vault of format 2 lets an older index be put back: the page says so
/// (`SealState::Open { rollback_checked: false }`); format 3 refuses it in
/// the vault itself (`Vault::findings`, tests of `secrets`).
#[test]
fn a_vault_of_the_old_format_is_said_to_let_an_older_index_back() {
    let place = MemorySeals::open();
    place.set_rollback_checked(false);
    let setup = setup_with(place);
    assert_eq!(
        setup.gate.seal_state(),
        SealState::Open {
            rollback_checked: false
        }
    );
    assert!(setup.gate.add_rule(&Allows::Tool("focus_pane".to_owned())));
    assert!(setup.place.get_raw(INDEX_NAME).is_some());
}

#[test]
fn an_index_written_by_somebody_else_seals_nothing_and_is_not_written_over() {
    let setup = setup();
    assert!(setup.gate.add_rule(&Allows::Tool("focus_pane".to_owned())));
    setup.place.lock();
    setup.place.put_raw(
        INDEX_NAME,
        b"{\"version\":1,\"seals\":[{\"kind\":\"approval_rule\"}]}",
    );
    setup.place.unlock();

    assert_eq!(setup.gate.seal_state(), SealState::Unreadable);
    assert!(setup.gate.rules().is_empty());
    assert!(!setup.gate.add_rule(&Allows::Tool("close_pane".to_owned())));
    assert_eq!(
        setup.place.get_raw(INDEX_NAME).unwrap(),
        b"{\"version\":1,\"seals\":[{\"kind\":\"approval_rule\"}]}".to_vec()
    );
}

#[tokio::test]
async fn a_profile_without_a_seal_counts_as_a_server_until_confirmed() {
    let setup = setup();
    setup
        .store
        .put(PROFILE_KIND, PROFILE, &agent_host())
        .unwrap();
    let tool = Tool::ListHostSessions {
        profile: PROFILE.to_owned(),
    };

    let answer = setup.gate.call(&client(), 1, tool.clone()).await;
    assert!(barred(&answer), "{answer:?}");
    assert!(setup
        .gate
        .unconfirmed()
        .iter()
        .any(|entry| entry.kind == SealedKind::Profile && entry.what == "Build box"));

    assert!(confirm_listed(&setup.gate, SealedKind::Profile, PROFILE));
    let answer = setup.gate.call(&client(), 2, tool.clone()).await;
    assert!(!barred(&answer), "{answer:?}");

    // Its host changed in the file: a server again.
    let moved = SshProfile {
        host: "10.0.0.9".to_owned(),
        ..agent_host()
    };
    setup.store.put(PROFILE_KIND, PROFILE, &moved).unwrap();
    let answer = setup.gate.call(&client(), 3, tool).await;
    assert!(barred(&answer), "{answer:?}");
}

/// Finding H1 of the security review of 22 December 2026: while the vault
/// is locked the pane of every agent host is kept back by its seal, and
/// deleting the profile's entry in the store does not release it, then or
/// after the vault opens. A profile that is gone says nothing about what
/// its host is for.
///
/// On the old code the gate read a profile it did not have as one that
/// grants nothing either way: the pane was released at the deletion.
#[test]
fn deleting_a_profile_releases_none_of_its_panes() {
    let setup = setup();
    setup
        .store
        .put(PROFILE_KIND, PROFILE, &agent_host())
        .unwrap();
    assert!(confirm_listed(&setup.gate, SealedKind::Profile, PROFILE));
    setup.gate.set_pane_profile(2, PROFILE.to_owned());
    assert!(!setup.gate.is_isolated(2), "sealed and open: reachable");
    setup.place.lock();
    assert!(setup.gate.is_isolated(2), "locked: kept back by its seal");

    assert!(setup.store.delete(PROFILE_KIND, PROFILE).unwrap());

    assert!(setup.gate.is_isolated(2), "a deletion releases nothing");
    setup.place.unlock();
    assert!(
        setup.gate.is_isolated(2),
        "nor does opening the vault after it"
    );
    assert!(
        setup.gate.withheld_panes().is_empty(),
        "no seal keeps it, so it is not marked as waiting for the vault"
    );
    assert!(!setup.gate.isolated_by_user(2));
}

/// A server gives AI clients nothing, but the user's own connect takes its
/// login, clipboard and shell settings from it, and only with its seal
/// (finding N1 of the fourth review): so it is listed as any other profile
/// without one. Before, it was not, and nothing said why it was read
/// restrictively.
#[test]
fn a_server_without_its_seal_is_listed_until_the_user_confirms_it() {
    let setup = setup();
    let server = SshProfile {
        purpose: Some(SshPurpose::Server),
        ..agent_host()
    };
    setup.store.put(PROFILE_KIND, PROFILE, &server).unwrap();
    assert!(confirm_listed(&setup.gate, SealedKind::Profile, PROFILE));
    assert!(setup.gate.unconfirmed().is_empty());
}

#[test]
fn the_developer_mode_written_by_hand_is_off_and_listed() {
    let setup = setup();
    let id = Store::new_id().unwrap();
    setup.store.put(DEVELOPER_KIND, &id, &DEVELOPER_ON).unwrap();
    let gate = setup.restart();

    // Since 24 December 2026 (finding D8): its switches are not shown.
    assert_eq!(gate.developer_switches(), DeveloperMode::LEAST);
    assert!(!gate.developer().on, "no seal, no developer mode");
    assert!(gate
        .unconfirmed()
        .iter()
        .any(|entry| entry.kind == SealedKind::Developer && entry.id == id));
}

// The rule of the window's writes: no seal on the way to "grants" for what
// nobody sealed.

#[test]
fn a_session_marked_reachable_by_hand_does_not_get_a_seal_through_an_isolation_and_back() {
    let setup = setup();
    let entry = Store::new_id().unwrap();
    // Written by somebody else: not isolated, no seal.
    setup
        .store
        .put(SESSION_KIND, &entry, &session(false))
        .unwrap();
    setup.gate.hold_pane(2, entry.clone());
    assert!(setup.gate.is_isolated(2));
    // The window isolates its pane (by itself, for a server on its way) and
    // lifts that again; each time it writes the entry anew.
    setup
        .store
        .put(SESSION_KIND, &entry, &session(true))
        .unwrap();
    setup.seals.after_write(
        &setup.store,
        SESSION_KIND,
        &entry,
        Some(&session(false)),
        Some(&session(true)),
        false,
        false,
    );
    setup
        .store
        .put(SESSION_KIND, &entry, &session(false))
        .unwrap();
    setup.seals.after_write(
        &setup.store,
        SESSION_KIND,
        &entry,
        Some(&session(true)),
        Some(&session(false)),
        true,
        false,
    );

    assert!(setup.gate.is_isolated(2), "still kept back");
    assert!(setup
        .gate
        .unconfirmed()
        .iter()
        .any(|listed| listed.kind == SealedKind::Session && listed.id == entry));
}

#[test]
fn a_session_the_window_writes_while_locked_is_sealed_at_the_next_opening() {
    let setup = setup();
    setup.place.lock();
    let entry = Store::new_id().unwrap();
    setup
        .store
        .put(SESSION_KIND, &entry, &session(false))
        .unwrap();
    setup.seals.after_write(
        &setup.store,
        SESSION_KIND,
        &entry,
        None,
        Some(&session(false)),
        true,
        false,
    );
    setup.gate.hold_pane(2, entry);
    assert!(setup.gate.is_isolated(2));

    setup.place.unlock();
    assert!(!setup.gate.is_isolated(2), "the window's own new entry");
}

#[test]
fn an_isolation_written_while_locked_cannot_be_undone_by_the_copy_of_before() {
    let setup = setup();
    let entry = Store::new_id().unwrap();
    setup
        .store
        .put(SESSION_KIND, &entry, &session(false))
        .unwrap();
    setup.seals.after_write(
        &setup.store,
        SESSION_KIND,
        &entry,
        None,
        Some(&session(false)),
        true,
        false,
    );
    setup.place.lock();
    // The user isolates the pane while the vault is locked.
    setup
        .store
        .put(SESSION_KIND, &entry, &session(true))
        .unwrap();
    setup.seals.after_write(
        &setup.store,
        SESSION_KIND,
        &entry,
        Some(&session(false)),
        Some(&session(true)),
        false,
        false,
    );
    setup.place.unlock();
    // The copy of before is put back.
    setup
        .store
        .put(SESSION_KIND, &entry, &session(false))
        .unwrap();
    setup.gate.hold_pane(2, entry);
    assert!(setup.gate.is_isolated(2));
}

// Confirming and taking away: only on the page, logged as the user's.

#[test]
fn confirming_on_the_page_seals_it_and_is_logged_as_the_users() {
    let setup = setup();
    let id = Store::new_id().unwrap();
    setup
        .store
        .put(RULE_KIND, &id, &rule_value("focus_pane"))
        .unwrap();

    assert!(confirm_listed(&setup.gate, SealedKind::Rule, &id));

    assert_eq!(setup.gate.rules().len(), 1);
    assert!(setup.gate.unconfirmed().is_empty());
    let log = setup.log.0.lock().unwrap();
    assert!(log
        .iter()
        .any(|entry| entry.tool == SEAL_CONFIRMED && entry.role == "user"));
}

#[test]
fn only_what_the_page_lists_is_confirmed() {
    let setup = setup();
    let id = Store::new_id().unwrap();
    assert!(!confirm_listed(&setup.gate, SealedKind::Rule, &id));
    assert!(setup.log.0.lock().unwrap().is_empty());
    // Locked: nothing is listed, nothing is confirmed.
    setup
        .store
        .put(RULE_KIND, &id, &rule_value("focus_pane"))
        .unwrap();
    setup.place.lock();
    assert!(!confirm_listed(&setup.gate, SealedKind::Rule, &id));
    assert!(setup.log.0.lock().unwrap().is_empty());
}

#[test]
fn taking_a_session_away_isolates_it_and_is_logged() {
    let setup = setup();
    let entry = Store::new_id().unwrap();
    setup
        .store
        .put(SESSION_KIND, &entry, &session(false))
        .unwrap();
    setup.gate.hold_pane(2, entry.clone());
    assert_eq!(setup.gate.panes_of_entry(&entry), vec![2]);

    assert!(discard_listed(&setup.gate, SealedKind::Session, &entry));

    let stored = setup
        .store
        .raw_get::<serde_json::Value>(SESSION_KIND, &entry)
        .unwrap()
        .unwrap()
        .value
        .unwrap();
    assert_eq!(stored["isolated"], serde_json::Value::Bool(true));
    assert!(setup.gate.is_isolated(2));
    assert!(
        setup.gate.unconfirmed().is_empty(),
        "an isolated session grants nothing"
    );
    let log = setup.log.0.lock().unwrap();
    assert!(log
        .iter()
        .any(|entry| entry.tool == SEAL_DISCARDED && entry.role == "user"));
}

#[test]
fn taking_a_rule_away_deletes_it() {
    let setup = setup();
    let id = Store::new_id().unwrap();
    setup
        .store
        .put(RULE_KIND, &id, &rule_value("focus_pane"))
        .unwrap();
    assert!(discard_listed(&setup.gate, SealedKind::Rule, &id));
    let entry = setup
        .store
        .raw_get::<serde_json::Value>(RULE_KIND, &id)
        .unwrap()
        .unwrap();
    assert!(entry.deleted.is_some());
}

// The user's own patterns.

#[test]
fn a_pattern_removed_outside_the_window_holds_and_is_listed() {
    let setup = setup();
    let words = vec!["terraform".to_owned(), "apply".to_owned()];
    assert!(setup.gate.add_own_pattern(&words));
    let id = setup.gate.own_patterns()[0].id.clone();
    assert!(setup.store.delete(DANGER_KIND, &id).unwrap());

    let reading = setup.gate.pattern_reading();
    assert!(reading.patterns.iter().any(|own| own.words == words));
    assert!(!reading.doubtful);
    assert!(setup
        .gate
        .unconfirmed()
        .iter()
        .any(|entry| entry.kind == SealedKind::PatternRemoved && entry.id == id));

    assert!(confirm_listed(&setup.gate, SealedKind::PatternRemoved, &id));
    assert!(setup.gate.own_patterns().is_empty());
}

#[test]
fn a_pattern_the_user_removes_is_gone() {
    let setup = setup();
    let words = vec!["terraform".to_owned(), "apply".to_owned()];
    assert!(setup.gate.add_own_pattern(&words));
    let id = setup.gate.own_patterns()[0].id.clone();
    assert!(setup.gate.remove_own_pattern(&id));
    assert!(setup.gate.own_patterns().is_empty());
    assert!(!setup.gate.pattern_reading().doubtful);
}

#[test]
fn locked_since_the_start_the_patterns_cannot_be_told() {
    let setup = setup_with(MemorySeals::locked());
    assert!(setup.gate.pattern_reading().doubtful, "every command asks");
}

#[test]
fn locked_after_a_read_the_patterns_of_the_seals_still_hold() {
    let setup = setup();
    let words = vec!["terraform".to_owned(), "apply".to_owned()];
    assert!(setup.gate.add_own_pattern(&words));
    let id = setup.gate.own_patterns()[0].id.clone();
    setup.place.lock();
    let _ = setup.store.delete(DANGER_KIND, &id);
    let reading = setup.gate.pattern_reading();
    assert!(!reading.doubtful);
    assert!(reading.patterns.iter().any(|own| own.words == words));
}

#[test]
fn a_vault_that_vanishes_in_the_run_is_taken_as_locked() {
    let setup = setup();
    assert!(setup.gate.add_rule(&Allows::Tool("focus_pane".to_owned())));
    setup.place.remove();
    assert_eq!(setup.gate.seal_state(), SealState::Gone);
    assert!(setup.gate.rules().is_empty());
    // The user ended it in the window: from now on there is none.
    setup.seals.vault_ended();
    assert_eq!(setup.gate.seal_state(), SealState::NoVault);
    assert_eq!(setup.gate.rules().len(), 1);
}

// The key or the index of the seals taken away (finding H3 of the third
// review): never silent, never made anew over seals that were there.

/// The whole attack as it happens, on a real vault of format 3: whoever
/// can write the user's files, without the vault, deletes the index of the
/// seals and the file of a pattern. Before, the vault said the index was
/// not there, an empty one took its place, the pattern was gone for the
/// gate and the checking hook, and nothing was doubtful.
#[test]
fn the_index_of_the_seals_deleted_with_a_pattern_is_never_silent() {
    let vault_place = tempfile::tempdir().unwrap();
    let vault = Arc::new(Vault::open(vault_place.path()));
    let master = Secret::new(b"not-a-real-master-password".to_vec());
    vault.set_up(&master).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(directory.path()).unwrap());
    let log = Arc::new(Log(Mutex::new(Vec::new())));
    // A start of Mimir: a gate with seals read anew from the vault.
    let start = || {
        let gate = Gate::with_clock(Arc::new(Window), log.clone(), || 1_000_000);
        gate.set_settings_unticketed(AccessSettings {
            enabled: true,
            levels: Levels {
                read: true,
                navigate: true,
                write: true,
                run: true,
            },
        });
        gate.use_seals(Seals::of_vault(vault.clone()));
        gate.use_store(store.clone(), directory.path().to_owned());
        gate
    };
    let gate = start();
    assert!(gate.add_rule(&Allows::Tool("focus_pane".to_owned())));
    let words = vec!["terraform".to_owned(), "apply".to_owned()];
    assert!(gate.add_own_pattern(&words));
    let id = gate.own_patterns()[0].id.clone();
    assert_eq!(gate.rules().len(), 1);

    vault.lock();
    // A set-up vault keeps its secrets in "secrets", each in a file named
    // after it.
    let index_file = vault_place
        .path()
        .join("secrets")
        .join(format!("{INDEX_NAME}.json"));
    std::fs::remove_file(&index_file).unwrap();
    assert!(store.delete(DANGER_KIND, &id).unwrap());
    vault.unlock(&master).unwrap();

    let gate = start();
    assert_eq!(gate.seal_state(), SealState::Unreadable);
    assert!(gate.rules().is_empty(), "no rule counts");
    assert!(gate.pattern_reading().doubtful, "every command asks");
    assert!(!index_file.exists(), "no empty index takes its place");
    assert!(vault
        .findings()
        .unwrap()
        .missing
        .iter()
        .any(|missing| missing.as_str() == INDEX_NAME));
}

/// Format 2 cannot tell a key deleted from one never made: but beside an
/// index that holds seals a new key would make every one worthless, and
/// the empty index it needs would be written over the one there.
#[test]
fn in_format_2_a_key_gone_beside_seals_is_not_made_anew() {
    let place = MemorySeals::open();
    place.set_rollback_checked(false);
    let setup = setup_with(place);
    assert!(setup.gate.add_rule(&Allows::Tool("focus_pane".to_owned())));
    let index = setup.place.get_raw(INDEX_NAME).unwrap();
    setup.place.lock();
    setup.place.take_away(KEY_NAME);
    setup.place.unlock();
    let writes = setup.place.writes();

    assert_eq!(setup.gate.seal_state(), SealState::Unreadable);
    assert!(setup.gate.rules().is_empty());
    assert_eq!(setup.place.writes(), writes, "nothing is written");
    assert_eq!(setup.place.get_raw(INDEX_NAME), Some(index));
    assert!(setup.place.get_raw(KEY_NAME).is_none());
}

/// Format 2 cannot tell an index deleted from one never written: beside a
/// key there always was one, so a missing one is taken as unreadable, not
/// as empty.
#[test]
fn in_format_2_an_index_gone_beside_its_key_seals_nothing() {
    let place = MemorySeals::open();
    place.set_rollback_checked(false);
    let setup = setup_with(place);
    assert!(setup.gate.add_rule(&Allows::Tool("focus_pane".to_owned())));
    setup.place.lock();
    setup.place.take_away(INDEX_NAME);
    setup.place.unlock();
    let writes = setup.place.writes();

    assert_eq!(setup.gate.seal_state(), SealState::Unreadable);
    assert!(setup.gate.rules().is_empty());
    assert!(!setup.gate.add_rule(&Allows::Tool("close_pane".to_owned())));
    assert_eq!(setup.place.writes(), writes, "nothing is written");
    assert!(setup.place.get_raw(INDEX_NAME).is_none());
}

/// While the seals do not read, which patterns hold cannot be said: every
/// command asks, and the patterns the last read kept hold as well.
#[test]
fn with_the_seals_unreadable_every_command_asks_and_the_patterns_last_read_hold() {
    let setup = setup();
    let words = vec!["terraform".to_owned(), "apply".to_owned()];
    assert!(setup.gate.add_own_pattern(&words));
    let id = setup.gate.own_patterns()[0].id.clone();
    setup.place.lock();
    setup.place.take_away(INDEX_NAME);
    let _ = setup.store.delete(DANGER_KIND, &id);
    setup.place.unlock();

    assert_eq!(setup.gate.seal_state(), SealState::Unreadable);
    let reading = setup.gate.pattern_reading();
    assert!(reading.doubtful, "every command asks");
    assert!(reading.patterns.iter().any(|own| own.words == words));
}

/// "Siegel neu anlegen" (`docs/SPEC.md`): while the index of the seals is
/// gone the strict reading holds; making the seals anew gives nothing
/// back by itself, but lists every rights entry with its content for the
/// user to confirm again, one by one. The proof and the log are the
/// core's (`tests/vault_memory.rs`); here what the seals do.
///
/// Without `Seals::start_anew` the vault stays in the strict reading for
/// good: the state below stays `Unreadable`.
#[test]
fn seals_made_anew_give_nothing_back_and_list_every_entry_to_confirm() {
    let setup = setup();
    assert!(setup.gate.add_rule(&Allows::Tool("focus_pane".to_owned())));
    let developer = Store::new_id().unwrap();
    setup
        .store
        .put(DEVELOPER_KIND, &developer, &DEVELOPER_ON)
        .unwrap();
    assert!(confirm_listed(
        &setup.gate,
        SealedKind::Developer,
        &developer
    ));
    setup
        .store
        .put(PROFILE_KIND, PROFILE, &agent_host())
        .unwrap();
    assert!(confirm_listed(&setup.gate, SealedKind::Profile, PROFILE));
    let entry = Store::new_id().unwrap();
    setup
        .store
        .put(SESSION_KIND, &entry, &session(false))
        .unwrap();
    assert!(confirm_listed(&setup.gate, SealedKind::Session, &entry));
    let words = vec!["terraform".to_owned(), "apply".to_owned()];
    assert!(setup.gate.add_own_pattern(&words));
    assert!(setup.gate.unconfirmed().is_empty(), "all sealed");
    assert_eq!(setup.gate.rules().len(), 1);
    let before = setup.on_disk();

    // The index is deleted from outside.
    setup.place.lock();
    setup.place.take_away(INDEX_NAME);
    setup.place.unlock();
    assert_eq!(setup.gate.seal_state(), SealState::Unreadable);
    assert!(setup.gate.rules().is_empty(), "strict until made anew");
    assert!(!setup.gate.developer().on);
    assert!(setup.gate.unconfirmed().is_empty(), "nothing can be told");

    assert!(setup.seals.start_anew());
    assert!(
        matches!(setup.gate.seal_state(), SealState::Open { .. }),
        "the seals read again"
    );
    assert_eq!(setup.on_disk(), before, "no entry is written by it");
    // Nothing grants by the new seals alone.
    assert!(setup.gate.rules().is_empty());
    assert!(!setup.gate.developer().on);
    setup.gate.hold_pane(2, entry.clone());
    assert!(setup.gate.is_isolated(2), "the session is still kept back");
    // Every entry that would grant waits with its content.
    let listed = setup.gate.unconfirmed();
    for (kind, id) in [
        (SealedKind::Developer, developer.as_str()),
        (SealedKind::Profile, PROFILE),
        (SealedKind::Session, entry.as_str()),
    ] {
        let shown = listed
            .iter()
            .find(|listed| listed.kind == kind && listed.id == id)
            .unwrap_or_else(|| panic!("{kind:?} is not listed: {listed:?}"));
        assert!(!shown.content().is_null(), "shown with its content");
    }
    let rule = listed
        .iter()
        .find(|listed| listed.kind == SealedKind::Rule)
        .expect("the rule is listed");
    assert_eq!(rule.what, "focus_pane");
    let profile = listed
        .iter()
        .find(|listed| listed.kind == SealedKind::Profile)
        .unwrap();
    assert_eq!(
        profile.profile.as_ref().map(|shown| shown.target.as_str()),
        Some("dev@10.0.0.5:22")
    );
    // The user's pattern holds as before and needs no confirmation.
    assert!(setup
        .gate
        .pattern_reading()
        .patterns
        .iter()
        .any(|own| own.words == words));

    // Each is confirmed one by one, and only then counts.
    assert!(confirm_listed(&setup.gate, SealedKind::Rule, &rule.id));
    assert_eq!(setup.gate.rules().len(), 1);
    assert!(!setup.gate.developer().on, "the others still wait");
    assert!(confirm_listed(
        &setup.gate,
        SealedKind::Developer,
        &developer
    ));
    assert!(setup.gate.developer().on);

    // Seals that read are never made anew.
    assert!(!setup.seals.start_anew());
    assert_eq!(setup.gate.rules().len(), 1);
}

/// A vault that never had seals still makes them, in the order that a
/// crash between the two steps can finish: the empty index first.
#[test]
fn a_vault_without_seals_makes_its_index_first_and_then_its_key() {
    let place = MemorySeals::open();
    // A crash after the empty index, before the key.
    place.put_raw(INDEX_NAME, b"{\"version\":1,\"seals\":[]}");
    let setup = setup_with(place);
    assert_eq!(
        setup.gate.seal_state(),
        SealState::Open {
            rollback_checked: true
        }
    );
    assert!(setup.place.get_raw(KEY_NAME).is_some());
    assert!(setup.gate.add_rule(&Allows::Tool("focus_pane".to_owned())));
}

// No client seals.

/// By the names and the wire, and by behaviour: with a rule and a profile
/// in the store that wait for the user's confirmation, every tool there
/// is, in a call that names a pane the window has and with a user who says
/// yes, is carried out, and afterwards the same two entries wait, no rule
/// counts, and neither the store nor the vault of the seals was written
/// to (`support/swept_gate.rs`, `Protected`).
///
/// The sweep that stood here called `Tool::plain` for every name in front
/// of a window without panes that says no: pane 0 and empty words, refused
/// at the first check, with nothing left that could have sealed (finding
/// TQ-3).
///
/// Fails if a call seals or confirms: for example with
/// `for shown in self.unconfirmed() { self.confirm(&shown); }` before
/// `self.carry(..)` in `Gate::perform` (`src/access.rs`), or with a new
/// tool that does so (it has to be given a call in
/// `support/tool_sweep.rs`, which panics for a tool without one).
#[tokio::test]
async fn no_control_tool_seals_or_confirms() {
    for name in Tool::NAMES {
        for word in ["seal", "confirm"] {
            assert!(!name.contains(word), "{name}");
        }
    }
    // The calls name another profile than the one that waits: a profile
    // without its seal is refused to a client, and a refused call proves
    // nothing here.
    let names = tool_sweep::Names::for_profile("abcdefabcdefabcdefabcdefabcdefab");
    let waiting = |swept: &swept_gate::Swept| {
        let id = Store::new_id().unwrap();
        swept
            .store
            .put(RULE_KIND, &id, &rule_value("focus_pane"))
            .unwrap();
        swept
            .store
            .put(PROFILE_KIND, PROFILE, &agent_host())
            .unwrap();
        let listed = swept.gate.unconfirmed();
        assert_eq!(listed.len(), 2);
        listed
    };
    for tool in tool_sweep::realistic(&names) {
        let swept = swept_gate::swept();
        let listed = waiting(&swept);
        let before = swept.protected();

        swept.let_through(&tool).await;

        assert_eq!(
            swept_gate::changed(&before, &swept.protected()),
            Vec::<String>::new(),
            "{tool:?}"
        );
        assert_eq!(swept.gate.unconfirmed(), listed, "{tool:?}");
        assert!(swept.gate.rules().is_empty(), "{tool:?}");
    }
    // What the sweep compares does see a confirmation.
    let swept = swept_gate::swept();
    let listed = waiting(&swept);
    let before = swept.protected();
    assert!(swept.gate.confirm(swept.gate.clicked(), &listed[0]));
    assert!(!swept_gate::changed(&before, &swept.protected()).is_empty());

    for wire in [
        r#"{"type":"seal","kind":"rule","id":"0"}"#,
        r#"{"type":"confirm_seal","kind":"rule","id":"0"}"#,
    ] {
        assert!(serde_json::from_str::<Tool>(wire).is_err(), "{wire}");
    }
}

// The third review of 22 December 2026: what is confirmed is what was
// shown, and a check and a use read the same value.

/// Finding M2: the page shows a profile without its seal; before the user
/// presses "Confirm", somebody points it at another host. The user's word
/// was for what the page showed, not for the new host: nothing is sealed,
/// the profile still counts as a server, and the page lists the new host
/// to be confirmed anew.
///
/// On the old code `confirm` took only the kind and the id and sealed
/// whatever the file held at the click: the host the user never saw.
#[tokio::test]
async fn confirming_seals_what_the_page_showed_and_not_what_the_file_says_now() {
    let setup = setup();
    setup
        .store
        .put(PROFILE_KIND, PROFILE, &agent_host())
        .unwrap();
    let shown = setup
        .gate
        .unconfirmed()
        .into_iter()
        .find(|entry| entry.kind == SealedKind::Profile)
        .expect("listed");
    let details = shown
        .profile
        .clone()
        .expect("what its seal would vouch for");
    assert_eq!(details.target, "dev@10.0.0.5:22");
    assert_eq!(details.purpose.as_deref(), Some("agent_host"));

    let moved = SshProfile {
        host: "10.6.6.6".to_owned(),
        ..agent_host()
    };
    setup.store.put(PROFILE_KIND, PROFILE, &moved).unwrap();

    assert!(
        !setup.gate.confirm(setup.gate.clicked(), &shown),
        "not what the user saw"
    );
    let tool = Tool::ListHostSessions {
        profile: PROFILE.to_owned(),
    };
    let answer = setup.gate.call(&client(), 1, tool).await;
    assert!(barred(&answer), "{answer:?}");
    let listed = setup.gate.unconfirmed();
    let again = listed
        .iter()
        .find(|entry| entry.kind == SealedKind::Profile)
        .expect("listed anew");
    assert_eq!(
        again.profile.as_ref().map(|shown| shown.target.as_str()),
        Some("dev@10.6.6.6:22")
    );
    // Nothing of the user's is logged for a confirmation that sealed
    // nothing.
    assert!(!setup
        .log
        .0
        .lock()
        .unwrap()
        .iter()
        .any(|entry| entry.tool == SEAL_CONFIRMED));
}

/// Finding M2, the other way round: the user confirms what was shown, and
/// the file is changed right after. The seal is over what was shown: the
/// changed file does not carry it.
#[tokio::test]
async fn a_change_after_the_confirmation_does_not_carry_its_seal() {
    let setup = setup();
    setup
        .store
        .put(PROFILE_KIND, PROFILE, &agent_host())
        .unwrap();
    assert!(confirm_listed(&setup.gate, SealedKind::Profile, PROFILE));
    let moved = SshProfile {
        host: "10.6.6.6".to_owned(),
        ..agent_host()
    };
    setup.store.put(PROFILE_KIND, PROFILE, &moved).unwrap();
    let tool = Tool::ListHostSessions {
        profile: PROFILE.to_owned(),
    };
    let answer = setup.gate.call(&client(), 1, tool).await;
    assert!(barred(&answer), "{answer:?}");
}

/// A window that lists the one profile as an agent host, whatever its
/// entry says.
struct Lister;

impl Executor for Lister {
    fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn carry_out(&self, _tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
        Box::pin(async {
            Ok(Carried::Profiles(vec![ProfileInfo {
                profile: PROFILE.to_owned(),
                name: "Build box".to_owned(),
                purpose: Some(SshPurpose::AgentHost),
                hops: 0,
            }]))
        })
    }

    fn confirm(&self, _question: Confirmation) -> Reply<'_, bool> {
        Box::pin(async { false })
    }
}

/// Finding L6: a client that lists the profiles hears what each is for as
/// it stands for clients. A profile without its seal counts as a server,
/// and is told as one, until the user confirms it.
///
/// On the old code the gate passed on the window's word, `agent_host`, for
/// a profile whose every tool it then refused as a server's.
#[tokio::test]
async fn a_client_hears_a_profile_without_its_seal_as_a_server() {
    let directory = tempfile::tempdir().unwrap();
    let log = Arc::new(Log(Mutex::new(Vec::new())));
    let gate = Gate::with_clock(Arc::new(Lister), log, || 1_000_000);
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: Levels {
            read: true,
            navigate: true,
            write: true,
            run: true,
        },
    });
    gate.use_seals(Seals::new(MemorySeals::open()));
    let store = Arc::new(Store::open(directory.path()).unwrap());
    gate.use_store(store.clone(), directory.path().to_owned());
    store.put(PROFILE_KIND, PROFILE, &agent_host()).unwrap();
    let purposes = |answer: ServerMessage| match answer {
        ServerMessage::Profiles { profiles, .. } => profiles
            .into_iter()
            .map(|info| info.purpose)
            .collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };

    let answer = gate.call(&client(), 1, Tool::ListProfiles {}).await;
    assert_eq!(purposes(answer), [Some(SshPurpose::Server)]);

    assert!(confirm_listed(&gate, SealedKind::Profile, PROFILE));
    let answer = gate.call(&client(), 2, Tool::ListProfiles {}).await;
    assert_eq!(purposes(answer), [Some(SshPurpose::AgentHost)]);
}

/// Finding M1, the structure behind it: an entry is read once, and what
/// is used of it is what its seal was checked over. A later change of the
/// file changes nothing of a value already read.
#[test]
fn a_verified_entry_is_the_value_its_seal_was_checked_over() {
    let setup = setup();
    assert!(setup.gate.add_rule(&Allows::Tool("focus_pane".to_owned())));
    let id = setup.gate.rules()[0].id.clone();
    let reading = setup.seals.reading();
    let read = reading
        .entry(&setup.store, RULE_KIND, &id)
        .unwrap()
        .expect("there");
    assert!(read.counts());
    setup
        .store
        .put(RULE_KIND, &id, &rule_value("close_pane"))
        .unwrap();
    assert_eq!(read.counted(), Some(&rule_value("focus_pane")));
    assert!(read.counts(), "what was read and checked stays as it was");
    let now = reading
        .entry(&setup.store, RULE_KIND, &id)
        .unwrap()
        .expect("there");
    assert!(!now.counts(), "the changed file carries no seal");
    assert!(setup.gate.rules().is_empty());
}

// Findings L2 and L3 of the third review.

/// A pattern the user adds while the vault is locked gets its seal at the
/// next opening in this run, so that a removal outside the window can be
/// told from the user's. Before, it got none: deleting its file took it
/// away without a trace, and nothing was doubtful.
#[test]
fn a_pattern_added_while_locked_is_sealed_at_the_next_opening() {
    let setup = setup();
    // Read once with the vault open, so that the locked reading is not
    // doubtful for want of a read.
    assert!(setup.gate.pattern_reading().patterns.is_empty());
    setup.place.lock();
    let words = vec!["terraform".to_owned(), "apply".to_owned()];
    assert!(setup.gate.add_own_pattern(&words));
    let id = setup.gate.own_patterns()[0].id.clone();
    setup.place.unlock();
    // The opening seals it; then somebody deletes its file.
    assert!(matches!(setup.gate.seal_state(), SealState::Open { .. }));
    assert!(setup.store.delete(DANGER_KIND, &id).unwrap());

    let reading = setup.gate.pattern_reading();
    assert!(
        reading.patterns.iter().any(|own| own.words == words),
        "the pattern went without a trace"
    );
    assert!(setup
        .gate
        .unconfirmed()
        .iter()
        .any(|entry| entry.kind == SealedKind::PatternRemoved && entry.id == id));
}

/// A seal left behind would make a copy of the file put back count again.
/// Before the third review, the rule was deleted and `true` said although
/// its seal stayed, and the copy put back allowed again.
///
/// Since 24 December 2026 (findings R6 and D7) the rule goes all the same:
/// taking away does not wait for the vault. But it is not said removed, the
/// page says that a seal is left, and the seal goes as soon as the vault
/// takes the write.
#[test]
fn a_rule_whose_seal_cannot_be_dropped_is_gone_but_not_said_removed() {
    let setup = setup();
    assert!(setup.gate.add_rule(&Allows::Tool("focus_pane".to_owned())));
    let rule = setup.gate.rules()[0].clone();
    let copy = setup
        .store
        .raw_get::<serde_json::Value>(RULE_KIND, &rule.id)
        .unwrap()
        .unwrap()
        .value
        .unwrap();
    setup.place.set_refuse_writes(true);
    assert!(!setup.gate.remove_rule(&rule.id), "said removed");
    // The rule allows nothing any more, and the page says what is left.
    assert!(setup.gate.rules().is_empty());
    assert_eq!(setup.gate.seals_left(), 1);

    // Once the seal can go it goes, and a copy put back allows nothing.
    setup.place.set_refuse_writes(false);
    assert_eq!(setup.gate.settle_seals(), 1);
    assert_eq!(setup.gate.seals_left(), 0);
    setup.store.put(RULE_KIND, &rule.id, &copy).unwrap();
    assert!(setup.gate.rules().is_empty(), "the copy put back counts");
}

// The third review of 22 December 2026: an entry that is gone releases
// nothing (M6), and what decides the rights of a profile is under its seal
// (M10).

/// The names of sessions as a set, for what the gate says.
fn names(list: &[&str]) -> IsolatedBySeal {
    IsolatedBySeal::Known(list.iter().map(|name| (*name).to_owned()).collect())
}

/// M6: deleting the entry of an isolated session, or writing it as not
/// isolated, does not lift its isolation: its seal keeps that it is, the
/// gate says so by its name, and the page lists it once.
///
/// On the old code a seal of a session kept nothing but its MAC: with the
/// entry gone nothing named the session, and the window let clients reach
/// it (a session without an entry counted as reachable).
#[test]
fn an_isolated_session_whose_entry_is_gone_stays_isolated_by_its_seal() {
    let setup = setup();
    let entry = Store::new_id().unwrap();
    setup
        .store
        .put(SESSION_KIND, &entry, &session(true))
        .unwrap();
    setup.seals.after_write(
        &setup.store,
        SESSION_KIND,
        &entry,
        None,
        Some(&session(true)),
        false,
        false,
    );
    assert_eq!(
        setup.gate.isolated_by_seal(),
        names(&[]),
        "its entry says so itself"
    );

    assert!(setup.store.delete(SESSION_KIND, &entry).unwrap());
    assert_eq!(setup.gate.isolated_by_seal(), names(&["work"]));
    let listed = setup.gate.unconfirmed();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].kind, SealedKind::SessionRemoved);
    assert_eq!(listed[0].id, entry);
    assert_eq!(listed[0].what, "work");

    // Written back as not isolated by hand: still isolated, listed once.
    setup
        .store
        .put(SESSION_KIND, &entry, &session(false))
        .unwrap();
    assert_eq!(setup.gate.isolated_by_seal(), names(&["work"]));
    let listed = setup.gate.unconfirmed();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].kind, SealedKind::SessionRemoved);

    // Locked: what was read in this run still holds.
    setup.place.lock();
    assert!(setup.gate.isolated_by_seal().isolates("work"));
    // A run that never read the seals cannot tell which session a seal
    // keeps isolated.
    let fresh = Seals::new(setup.place.clone());
    assert_eq!(
        isolated_by_seal(&fresh, &setup.store),
        IsolatedBySeal::Unknown
    );
    assert!(IsolatedBySeal::Unknown.keeps_from_clients("anything"));
    assert!(!IsolatedBySeal::Unknown.isolates("anything"));
}

/// M6: on the page the user keeps such a session isolated (the entry is
/// written back, sealed) or confirms the change (its seal goes).
#[test]
fn a_session_removed_outside_the_window_is_kept_isolated_or_let_go_on_the_page() {
    let setup = setup();
    let entry = Store::new_id().unwrap();
    setup
        .store
        .put(SESSION_KIND, &entry, &session(true))
        .unwrap();
    setup.seals.after_write(
        &setup.store,
        SESSION_KIND,
        &entry,
        None,
        Some(&session(true)),
        false,
        false,
    );
    assert!(setup.store.delete(SESSION_KIND, &entry).unwrap());

    assert!(discard_listed(
        &setup.gate,
        SealedKind::SessionRemoved,
        &entry
    ));
    let stored = setup
        .store
        .raw_get::<serde_json::Value>(SESSION_KIND, &entry)
        .unwrap()
        .unwrap()
        .value
        .unwrap();
    assert_eq!(stored, session(true));
    assert_eq!(setup.gate.isolated_by_seal(), names(&[]));
    assert!(setup.gate.unconfirmed().is_empty());

    assert!(setup.store.delete(SESSION_KIND, &entry).unwrap());
    assert!(confirm_listed(
        &setup.gate,
        SealedKind::SessionRemoved,
        &entry
    ));
    assert_eq!(setup.gate.isolated_by_seal(), names(&[]));
    assert!(setup.gate.unconfirmed().is_empty());
    let log = setup.log.0.lock().unwrap();
    assert!(log.iter().any(|entry| entry.tool == SEAL_CONFIRMED));
    assert!(log.iter().any(|entry| entry.tool == SEAL_DISCARDED));
}

/// M6: a seal of a session made before seals kept their content gets the
/// content of its entry at the first look with the vault open, without a
/// new seal; then a deletion is told as above.
#[test]
fn a_session_sealed_before_seals_kept_content_is_known_by_name_after_the_first_look() {
    let place = MemorySeals::open();
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let entry = Store::new_id().unwrap();
    store.put(SESSION_KIND, &entry, &session(true)).unwrap();
    let first = Seals::new(place.clone());
    assert!(first.seal_written(SESSION_KIND, &entry, &session(true)));
    // As an index of before: no content beside the seal.
    let raw = place.get_raw(INDEX_NAME).unwrap();
    let mut index: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    for seal in index["seals"].as_array_mut().unwrap() {
        seal.as_object_mut().unwrap().remove("kept");
    }
    place.put_raw(INDEX_NAME, &serde_json::to_vec(&index).unwrap());

    let seals = Seals::new(place.clone());
    assert_eq!(isolated_by_seal(&seals, &store), names(&[]));
    assert!(store.delete(SESSION_KIND, &entry).unwrap());
    assert_eq!(isolated_by_seal(&seals, &store), names(&["work"]));
}

/// M10: every field of a profile is either under its seal or named as
/// outside it, with why. A field added to the profile without a word here
/// does not compile (the literal has no `..`), and one added to neither
/// list fails.
#[test]
fn every_field_of_a_profile_is_sealed_or_named_with_why_not() {
    let full = SshProfile {
        id: PROFILE.to_owned(),
        name: "Build box".to_owned(),
        host: "10.0.0.5".to_owned(),
        port: 2222,
        user: "dev".to_owned(),
        auth: SshAuth::Key,
        key_path: "~/.ssh/build".to_owned(),
        jumps: vec![SshJump::default()],
        tmux: true,
        agent_host: true,
        layout_on_host: true,
        shell: SshShell::Own,
        shell_settings: "~/.bashrc".to_owned(),
        clipboard_write: true,
        secret_source: Some("vault".to_owned()),
        hooks: true,
        hooks_declined: true,
        hooks_check: true,
        purpose: Some(SshPurpose::AgentHost),
        hooks_record: RecordLevel::Prompts,
        agents: HostAgents::Autonomous,
        login: SshLogin::HardwareKey {
            key: PROFILE.to_owned(),
        },
        other_keys: Some(OtherKeysAnswer::OnlyChosen),
        approval_sets: vec!["review_read_only".to_owned()],
        hooks_mode: HookMode::OnlyBar,
        bar_set: Some(PROFILE.to_owned()),
    };
    let value = serde_json::to_value(&full).unwrap();
    let fields: BTreeSet<String> = value.as_object().unwrap().keys().cloned().collect();
    let sealed: BTreeSet<String> = PROFILE_SEALED
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    let outside: BTreeSet<String> = PROFILE_NOT_SEALED
        .iter()
        .map(|(name, _)| (*name).to_owned())
        .collect();
    assert!(sealed.is_disjoint(&outside));
    assert_eq!(fields, sealed.union(&outside).cloned().collect());
    assert!(PROFILE_NOT_SEALED.iter().all(|(_, why)| !why.is_empty()));
}

/// M10: a change by hand of how a profile logs in, which key or secret it
/// uses, what the host may do or what its hooks check and record takes its
/// seal away: its panes are kept from clients until the user confirms it.
///
/// On the old code these fields were outside the seal: each change kept
/// the pane reachable.
#[test]
fn a_change_by_hand_of_what_a_profile_grants_takes_its_seal_away() {
    let setup = setup();
    setup
        .store
        .put(PROFILE_KIND, PROFILE, &agent_host())
        .unwrap();
    assert!(confirm_listed(&setup.gate, SealedKind::Profile, PROFILE));
    setup.gate.set_pane_profile(2, PROFILE.to_owned());
    assert!(!setup.gate.is_isolated(2));

    let changes = [
        SshProfile {
            clipboard_write: true,
            ..agent_host()
        },
        SshProfile {
            hooks_check: true,
            ..agent_host()
        },
        // Since 23 December 2026 (finding P12 of the fifth review) also its
        // name and whether its hooks report.
        SshProfile {
            name: "Builds".to_owned(),
            ..agent_host()
        },
        SshProfile {
            hooks: !agent_host().hooks,
            ..agent_host()
        },
        SshProfile {
            hooks_record: RecordLevel::Off,
            ..agent_host()
        },
        SshProfile {
            login: SshLogin::HardwareKey {
                key: PROFILE.to_owned(),
            },
            ..agent_host()
        },
        SshProfile {
            auth: SshAuth::Password,
            ..agent_host()
        },
        SshProfile {
            auth: SshAuth::Key,
            key_path: "~/.ssh/other".to_owned(),
            ..agent_host()
        },
        SshProfile {
            secret_source: Some("elsewhere".to_owned()),
            ..agent_host()
        },
        SshProfile {
            auth: SshAuth::Key,
            key_path: "~/.ssh/build".to_owned(),
            other_keys: Some(OtherKeysAnswer::AsConfigured),
            ..agent_host()
        },
        SshProfile {
            shell: SshShell::Own,
            shell_settings: "~/.ssh/id_ed25519".to_owned(),
            ..agent_host()
        },
    ];
    for changed in changes {
        setup.store.put(PROFILE_KIND, PROFILE, &changed).unwrap();
        assert!(setup.gate.is_isolated(2), "{changed:?}");
        // Kept back by its seal, not as a profile that does not read.
        assert!(setup.gate.withheld_panes().contains(&2), "{changed:?}");
        setup
            .store
            .put(PROFILE_KIND, PROFILE, &agent_host())
            .unwrap();
        assert!(!setup.gate.is_isolated(2), "as sealed again");
    }
    // What is outside the seal changes freely.
    let renamed = SshProfile {
        hooks_declined: true,
        tmux: false,
        ..agent_host()
    };
    setup.store.put(PROFILE_KIND, PROFILE, &renamed).unwrap();
    assert!(!setup.gate.is_isolated(2));
}

/// Finding P16 of the fifth review: the list showed every sealed field of a
/// profile and not which of them had changed. What was sealed is kept with
/// the seal, so the page can name each field that differs and its old
/// value; nothing is decided by it.
#[test]
fn a_changed_profile_names_the_fields_that_differ_from_what_was_sealed() {
    let setup = setup();
    setup
        .store
        .put(PROFILE_KIND, PROFILE, &agent_host())
        .unwrap();
    assert_eq!(
        setup.gate.unconfirmed()[0].before,
        SealedBefore::Never,
        "nothing was sealed yet"
    );
    assert!(confirm_listed(&setup.gate, SealedKind::Profile, PROFILE));

    let changed = SshProfile {
        host: "10.6.6.6".to_owned(),
        clipboard_write: true,
        jumps: vec![SshJump {
            host: "10.0.0.1".to_owned(),
            key_path: "~/.ssh/other".to_owned(),
            ..SshJump::default()
        }],
        name: "Builds".to_owned(),
        // Outside the seal: no word of it.
        tmux: false,
        ..agent_host()
    };
    setup.store.put(PROFILE_KIND, PROFILE, &changed).unwrap();

    let listed = setup.gate.unconfirmed();
    let SealedBefore::Kept(fields) = &listed[0].before else {
        panic!("what was sealed is known: {listed:?}");
    };
    let names: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "clipboard_write",
            "host",
            "jump.auth",
            "jump.host",
            "jump.key_path",
            "jump.port",
            "jump.user",
            "name"
        ]
    );
    assert_eq!(fields[1].sealed.as_deref(), Some("10.0.0.5"));
    assert_eq!(fields[1].now.as_deref(), Some("10.6.6.6"));
    // Also what a jump host logs in with, not only where it is.
    assert_eq!(fields[4].sealed, None);
    assert_eq!(fields[4].now.as_deref(), Some("~/.ssh/other"));
    let shown = listed[0].profile.as_ref().expect("a profile");
    let key = ("jump.key_path".to_owned(), "~/.ssh/other".to_owned());
    assert!(shown.also.contains(&key), "{:?}", shown.also);
    // It is shown and grants nothing.
    setup.gate.set_pane_profile(2, PROFILE.to_owned());
    assert!(setup.gate.is_isolated(2));
}

/// A seal made before profiles kept what was sealed gets it at the first
/// look, while the entry still carries that very seal; if it was changed
/// before that, the page says that it cannot tell what changed.
#[test]
fn what_was_sealed_of_a_profile_is_kept_from_the_first_look_on() {
    let without_content = |place: &Arc<MemorySeals>| {
        let bytes = place.get_raw(INDEX_NAME).unwrap();
        let mut index: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        for seal in index["seals"].as_array_mut().unwrap() {
            seal.as_object_mut().unwrap().remove("kept");
        }
        place.put_raw(INDEX_NAME, &serde_json::to_vec(&index).unwrap());
        place.lock();
        place.unlock();
    };
    let moved = SshProfile {
        host: "10.6.6.6".to_owned(),
        ..agent_host()
    };
    for looked in [true, false] {
        let setup = setup();
        setup
            .store
            .put(PROFILE_KIND, PROFILE, &agent_host())
            .unwrap();
        assert!(confirm_listed(&setup.gate, SealedKind::Profile, PROFILE));
        without_content(&setup.place);
        if looked {
            let _ = setup.gate.isolated_by_seal();
        }

        setup.store.put(PROFILE_KIND, PROFILE, &moved).unwrap();

        let before = setup.gate.unconfirmed()[0].before.clone();
        match before {
            SealedBefore::Kept(fields) if looked => assert_eq!(fields.len(), 1, "{fields:?}"),
            SealedBefore::Unknown if !looked => {}
            other => panic!("looked: {looked}: {other:?}"),
        }
    }
}

/// M2 with M10: a confirmation seals every field of [`PROFILE_SEALED`],
/// so the page lists those the entry sets beyond where it leads, from the
/// same read as what is sealed. A key path changed by hand is seen before
/// the user confirms it.
///
/// Before, the page showed purpose, target, jump host and agents only:
/// the user confirmed a key and a clipboard they never saw.
#[test]
fn a_profile_to_confirm_names_how_it_logs_in_and_what_the_host_may_do() {
    let setup = setup();
    let changed = SshProfile {
        auth: SshAuth::Key,
        key_path: "~/.ssh/other".to_owned(),
        clipboard_write: true,
        ..agent_host()
    };
    setup.store.put(PROFILE_KIND, PROFILE, &changed).unwrap();
    let listed = setup.gate.unconfirmed();
    let shown = listed
        .iter()
        .find(|entry| entry.kind == SealedKind::Profile)
        .and_then(|entry| entry.profile.clone())
        .expect("listed with what its seal would vouch for");
    for (name, value) in [
        ("auth", "key"),
        ("key_path", "~/.ssh/other"),
        ("clipboard_write", "true"),
    ] {
        assert!(
            shown
                .also
                .iter()
                .any(|(shown, said)| shown == name && said == value),
            "{name} in {:?}",
            shown.also
        );
    }
    // What is shown on its own is not named twice; an empty field not at
    // all.
    assert!(shown.also.iter().all(|(name, _)| name != "host"));
    assert!(shown.also.iter().all(|(name, _)| name != "shell_settings"));
}

/// HMAC-SHA-256 (RFC 2104), to make a seal of the form of before in a test.
fn hmac(key: &[u8], message: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut block = [0u8; 64];
    block[..key.len()].copy_from_slice(key);
    let mut inner = Sha256::new();
    inner.update(block.map(|byte| byte ^ 0x36));
    inner.update(message);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(block.map(|byte| byte ^ 0x5c));
    outer.update(inner);
    let mut made = [0u8; 32];
    made.copy_from_slice(&outer.finalize());
    made
}

/// M10, the owner's decision: a profile sealed before the seal covered
/// more counts as a server until the user confirms it once, and the page
/// says why, apart from a profile somebody changed. No seal is made anew
/// on its own.
///
/// On the old code the seal of before held: the pane was reachable, and
/// what the seal does not cover now could have been changed unseen.
#[test]
fn a_profile_sealed_in_the_form_of_before_waits_for_one_confirmation() {
    let place = MemorySeals::open();
    // The key and an empty index, as the first opening makes them.
    assert!(matches!(
        Seals::new(place.clone()).state(),
        SealState::Open { .. }
    ));
    let key = place.get_raw(KEY_NAME).unwrap();
    let whole = serde_json::to_value(agent_host()).unwrap();
    let mut before = serde_json::Map::new();
    for name in ["agents", "host", "jump", "port", "purpose", "user"] {
        before.insert(
            name.to_owned(),
            whole.get(name).cloned().unwrap_or(serde_json::Value::Null),
        );
    }
    let made = hmac(
        &key,
        &mimir_core::seal::message(PROFILE_KIND, PROFILE, &serde_json::Value::Object(before)),
    );
    let mac: String = made.iter().map(|byte| format!("{byte:02x}")).collect();
    let index = serde_json::json!({
        "version": 1,
        "seals": [{"kind": PROFILE_KIND, "id": PROFILE, "mac": mac, "lineage": true}],
    });
    place.put_raw(INDEX_NAME, &serde_json::to_vec(&index).unwrap());

    let setup = setup_with(place);
    setup
        .store
        .put(PROFILE_KIND, PROFILE, &agent_host())
        .unwrap();
    setup.gate.set_pane_profile(2, PROFILE.to_owned());
    assert!(
        setup.gate.is_isolated(2),
        "the seal of before holds nothing now"
    );
    let listed = setup.gate.unconfirmed();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].kind, SealedKind::ProfileOlderSeal);

    // Changed in a field the seal of before covered: listed as changed.
    let moved = SshProfile {
        host: "10.0.0.9".to_owned(),
        ..agent_host()
    };
    setup.store.put(PROFILE_KIND, PROFILE, &moved).unwrap();
    assert_eq!(setup.gate.unconfirmed()[0].kind, SealedKind::Profile);
    setup
        .store
        .put(PROFILE_KIND, PROFILE, &agent_host())
        .unwrap();

    assert!(confirm_listed(
        &setup.gate,
        SealedKind::ProfileOlderSeal,
        PROFILE
    ));
    assert!(!setup.gate.is_isolated(2));
    assert!(setup.gate.unconfirmed().is_empty());
}
