//! A data directory that does not open is not "no data directory" (finding
//! SF-1 of the audit of 25 December 2026, `docs/SPEC.md`, "Ein
//! Datenverzeichnis, das sich nicht öffnen lässt").
//!
//! Each test damages a real directory the way it really happens, with no
//! knowledge of any entry: one byte more in the file `device`, or the
//! directory writable for its group. The gate is then handed the place as
//! the program hands it over (`Gate::use_place`).
//!
//! Every test here fails where `DataPlace::at` answers `NoPlace` for a
//! directory that does not open, or where `Gate::use_place` does nothing
//! for `Unusable`: that is how it was, with `Store::open(..).ok()` and a
//! gate that was simply never given a store.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex};

use mimir_core::access::{
    AccessSettings, Carried, ClientInfo, Confirmation, Executor, Gate, IsolatedBySeal, PaneSession,
    Refusal, Reply, Role, Service,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditSink};
use mimir_core::data_place::{Damage, DataPlace};
use mimir_proto::control::{Level, Levels, PaneInfo, RefusalCode, ServerMessage, Tool};

/// Long before these tests run, and long after, in seconds since 1970.
const LONG_AGO: u64 = 1_000_000_000;
const LATER: u64 = 40_000_000_000;

const ALL: Levels = Levels {
    read: true,
    navigate: true,
    write: true,
    run: true,
};

#[derive(Default)]
struct Log {
    entries: Mutex<Vec<AuditEntry>>,
}

impl AuditSink for Log {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        self.entries.lock().unwrap().push(entry.clone());
        Ok(())
    }
}

/// A window with the panes 1 to 3, whose user says yes.
struct Window;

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

    fn shell_waits(&self, _pane: u64) -> Reply<'_, Option<bool>> {
        Box::pin(async { Some(true) })
    }
}

/// A gate with AI access on at every level, handed this place.
fn gate_at(place: &DataPlace) -> Gate {
    let gate = Gate::with_clock(Arc::new(Window), Arc::new(Log::default()), || 1_000_000);
    gate.set_settings_unticketed(AccessSettings {
        enabled: true,
        levels: ALL,
    });
    gate.use_place(place);
    gate
}

/// A data directory as a run leaves it: with the user's own pattern
/// `terraform destroy`, and with pane 1 (session `work`) capped at level 1.
fn used() -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let place = DataPlace::of_program(Some(directory.path()));
    assert!(matches!(place, DataPlace::Open(_)));
    let gate = gate_at(&place);
    let words = ["terraform".to_owned(), "destroy".to_owned()];
    assert!(gate.add_own_pattern(&words));
    gate.set_pane_place(1, None, "work".to_owned());
    assert!(gate.set_pane_level_unticketed(1, Level::Read));
    assert_eq!(gate.pane_level(1), Level::Read);
    assert_eq!(gate.pane_level(2), Level::Run);
    assert!(!gate.pattern_reading().doubtful);
    assert_eq!(gate.own_patterns().len(), 1);
    directory
}

/// One byte more in `device`: what any process of the user's can do.
fn damage_device(directory: &Path) {
    let device = directory.join("device");
    let mut bytes = std::fs::read(&device).unwrap();
    assert_eq!(bytes.len(), 33);
    bytes.push(b'\n');
    std::fs::write(&device, bytes).unwrap();
}

/// `chmod g+w` of the directory.
fn open_to_group(directory: &Path) {
    std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o770)).unwrap();
}

async fn call(gate: &Gate, tool: Tool) -> ServerMessage {
    let client = ClientInfo {
        role: Role::Test,
        name: "test".to_owned(),
    };
    gate.call(&client, 1, tool).await
}

fn code(answer: &ServerMessage) -> Option<RefusalCode> {
    match answer {
        ServerMessage::Refused { code, .. } => Some(*code),
        _ => None,
    }
}

/// The panes a client is told of, and how many are kept from it.
async fn listed(gate: &Gate) -> (Vec<u64>, u32) {
    match call(gate, Tool::ListPanes {}).await {
        ServerMessage::Panes {
            panes, isolated, ..
        } => (panes.into_iter().map(|info| info.pane).collect(), isolated),
        other => panic!("no list of panes: {other:?}"),
    }
}

/// What has to hold for a gate whose place does not open.
async fn everything_strict_is_in_doubt(place: &DataPlace) {
    let gate = gate_at(place);
    assert!(gate.data_unusable());

    // The user's own patterns: none can be read, so every command asks.
    let reading = gate.pattern_reading();
    assert!(reading.doubtful, "the patterns are in doubt");
    assert!(reading.patterns.is_empty());

    // No rule gives a right, and nothing can be added.
    assert!(gate.rules().is_empty());
    assert!(gate.rules_place().is_none());

    // Levels: the capped pane, and every other one, at level 1.
    for pane in 1..=3 {
        assert_eq!(gate.pane_level(pane), Level::Read, "pane {pane}");
    }

    // Isolation: no pane reaches a client, also one the gate was never
    // told of, and no session without a pane is named.
    for pane in [1, 2, 3, 77] {
        assert!(gate.is_isolated(pane), "pane {pane}");
    }
    assert_eq!(listed(&gate).await, (Vec::new(), 3));
    assert_eq!(gate.isolated_by_seal(), IsolatedBySeal::Unknown);
    assert!(IsolatedBySeal::Unknown.keeps_from_clients("mimir-1"));
    let read = Tool::ReadPane {
        pane: 2,
        what: mimir_proto::control::ReadWhat::Screen,
        lines: None,
        since: None,
    };
    assert_eq!(
        code(&call(&gate, read).await),
        Some(RefusalCode::UnknownPane)
    );

    // Finding SO-2 of the review of 25 December 2026: the user's word in
    // the window ended the isolation of any pane, also of one that was
    // there before this run and may have been isolated under a seal. Now
    // it ends it only for a pane this run made: one whose session tmux
    // made after the gate began. Fails where `State::lacks` lets a pane go
    // for the word alone.
    let session = |name: &str, created: u64| PaneSession {
        profile: None,
        session: name.to_owned(),
        created,
    };
    gate.set_pane_session(3, session("mimir-3", LONG_AGO));
    for pane in [1, 3] {
        gate.set_isolated_unticketed(pane, false);
        assert!(
            gate.is_isolated(pane),
            "pane {pane} is from before this run"
        );
    }
    assert_eq!(listed(&gate).await, (Vec::new(), 3));
    // Let go before its session is known: free once it is, not before.
    gate.set_isolated_unticketed(2, false);
    assert!(gate.is_isolated(2));
    gate.set_pane_session(2, session("mimir-9", LATER));
    assert!(!gate.is_isolated(2));
    assert!(gate.is_isolated(1) && gate.is_isolated(3));
    assert_eq!(listed(&gate).await, (vec![2], 2));
    // Its level stays the lowest: what was kept for it cannot be read.
    let _ = gate.set_pane_level_unticketed(2, Level::Run);
    assert_eq!(gate.pane_level(2), Level::Read);
    let write = Tool::WriteText {
        pane: 2,
        text: "ls".to_owned(),
    };
    assert_eq!(code(&call(&gate, write).await), Some(RefusalCode::Level));
    // And the user isolates it again.
    gate.set_isolated_unticketed(2, true);
    assert!(gate.is_isolated(2));
}

#[tokio::test]
async fn a_device_file_with_one_byte_more_puts_everything_strict_in_doubt() {
    let directory = used();
    damage_device(directory.path());
    let place = DataPlace::of_program(Some(directory.path()));
    let damage = place.unusable().map(|unusable| unusable.damage);
    assert_eq!(damage, Some(Damage::Device));
    everything_strict_is_in_doubt(&place).await;
}

#[tokio::test]
async fn a_group_writable_data_directory_puts_everything_strict_in_doubt() {
    let directory = used();
    open_to_group(directory.path());
    let place = DataPlace::of_program(Some(directory.path()));
    let damage = place.unusable().map(|unusable| unusable.damage);
    assert_eq!(damage, Some(Damage::Directory));
    everything_strict_is_in_doubt(&place).await;
    // Mended as the window says, the next start reads what was kept.
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let gate = gate_at(&DataPlace::of_program(Some(directory.path())));
    gate.set_pane_place(1, None, "work".to_owned());
    assert!(!gate.data_unusable());
    assert_eq!(gate.own_patterns().len(), 1);
    assert_eq!(gate.pane_level(1), Level::Read);
    assert!(!gate.is_isolated(2));
}

/// Finding SO-3 of the review of 25 December 2026: the program started
/// without `HOME` had "no place", with nothing strict and no word, while
/// the tmux sessions of the real data were attached all the same. Fails
/// where `DataPlace::of_program(None)` is anything but unusable.
#[tokio::test]
async fn the_program_without_a_data_directory_is_as_strict() {
    let place = DataPlace::of_program(None);
    let damage = place.unusable().map(|unusable| unusable.damage);
    assert_eq!(damage, Some(Damage::NoDirectory));
    everything_strict_is_in_doubt(&place).await;
}

/// A core built directly without a data directory (tests, embedders) is as
/// it was: nothing was ever kept, so nothing strict can be missing.
#[tokio::test]
async fn without_a_place_nothing_is_in_doubt() {
    let gate = gate_at(&DataPlace::of_embedded(None));
    assert!(!gate.data_unusable());
    assert!(!gate.pattern_reading().doubtful);
    assert_eq!(gate.pane_level(1), Level::Run);
    assert!(!gate.is_isolated(1));
    assert_eq!(listed(&gate).await, (vec![1, 2, 3], 0));
    assert_eq!(gate.isolated_by_seal(), IsolatedBySeal::default());
}
