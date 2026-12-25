//! Without a vault, what exists at the first start with notes is taken over
//! once, and the page "AI" lists it (`docs/SPEC.md`, "Ohne Tresor"; finding
//! C6 of the review of 24 December 2026, as the owner's lead decided it).
//!
//! Before, every entry that gives a right waited for a yes of its own after
//! the update.
//!
//! When a vault is set up, nothing is sealed by the set-up (finding D2 of
//! the second review of that day): what counted before is shown on the page
//! "AI", marked, with one action for all of it.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use std::sync::Mutex;

use mimir_core::access::{
    Allows, Carried, Confirmation, Executor, Gate, Refusal, Reply, SealedKind, RULE_KIND,
};
use mimir_core::audit::{AuditEntry, AuditError, AuditSink};
use mimir_core::seal::{MemorySeals, SealState, Seals, TAKEN_OVER_FILE};
use mimir_core::store::Store;
use mimir_proto::control::{PaneInfo, Tool};
use serde_json::{json, Value};

const OWN: &str = "aa11aa11aa11aa11aa11aa11aa11aa11";
const PLANTED: &str = "bb11bb11bb11bb11bb11bb11bb11bb11";

struct Log;

impl AuditSink for Log {
    fn record(&self, _entry: &AuditEntry) -> Result<(), AuditError> {
        Ok(())
    }
}

/// A log that keeps the words of its entries.
#[derive(Default)]
struct Kept {
    said: Mutex<Vec<&'static str>>,
}

impl AuditSink for Kept {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        self.said.lock().unwrap().push(entry.tool);
        Ok(())
    }
}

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

/// The data of a device and its state, in two directories as on a real one.
struct Device {
    data: tempfile::TempDir,
    state: tempfile::TempDir,
    store: Arc<Store>,
}

fn device() -> Device {
    let data = tempfile::tempdir().unwrap();
    Device {
        store: Arc::new(Store::open(data.path()).unwrap()),
        state: tempfile::tempdir().unwrap(),
        data,
    }
}

impl Device {
    fn marker(&self) -> PathBuf {
        self.state.path().join(TAKEN_OVER_FILE)
    }

    /// A start of the core without a vault, as `Core::start` does it: the
    /// seals, what waits, and the taking over. The seals, and how many
    /// entries this start took over.
    fn start(&self) -> (Seals, usize) {
        self.start_on(MemorySeals::not_set_up(), false)
    }

    fn start_on(&self, place: Arc<MemorySeals>, ended: bool) -> (Seals, usize) {
        let seals = Seals::new(place);
        seals.load_held(&self.store, ended);
        let taken = seals.take_over_once(&self.store, &self.marker());
        (seals, taken)
    }

    fn plant(&self, id: &str, rule: &Value) {
        self.store.put(RULE_KIND, id, rule).unwrap();
    }

    fn counts(&self, seals: &Seals, id: &str) -> bool {
        let read = seals.reading().entry(&self.store, RULE_KIND, id);
        read.unwrap().expect("there").counts()
    }
}

fn rule() -> Value {
    json!({"tool": "focus_pane"})
}

/// Fails if `Seals::take_over_once` is not called or does nothing (every
/// entry waits, as before), if it takes over at a second start (then a file
/// put there between two starts counts unasked), or if the marker alone
/// decides (then removing it has everything taken over again).
#[test]
fn what_exists_at_the_first_start_is_taken_over_once_and_never_again() {
    let device = device();
    device.plant(OWN, &rule());
    let (seals, taken) = device.start();
    assert_eq!(taken, 1);
    assert_eq!(seals.state(), SealState::NoVault);
    assert!(device.counts(&seals, OWN), "not asked about");
    assert!(device.marker().is_file(), "bound to a marker in the state");
    let (at, listed) = seals.taken_over(&device.store);
    assert_eq!(
        listed,
        [(RULE_KIND.to_owned(), OWN.to_owned())],
        "and listed"
    );
    assert!(at.is_some_and(|at| at > 0), "with the day it was done");

    // From here on the rule of the notes: what is new outside the window
    // waits.
    device.plant(PLANTED, &rule());
    assert!(!device.counts(&seals, PLANTED));
    let (next, taken) = device.start();
    assert_eq!(taken, 0);
    assert!(device.counts(&next, OWN) && !device.counts(&next, PLANTED));
    let (at_next, listed) = next.taken_over(&device.store);
    assert_eq!(listed.len(), 1, "read from the marker");
    assert_eq!(at_next, at, "and the day with it");

    // The marker alone is not the witness: the store knows of notes.
    fs::remove_file(device.marker()).unwrap();
    let (third, taken) = device.start();
    assert_eq!(taken, 0);
    assert!(!device.counts(&third, PLANTED));
    assert!(
        !device.marker().exists(),
        "nor is one written behind the user"
    );

    // Changed by hand it waits, and is no longer what was taken over.
    device.plant(OWN, &json!({"tool": "write_text"}));
    assert!(!device.counts(&next, OWN));
    assert!(next.taken_over(&device.store).1.is_empty());
}

/// A device with nothing on it has its first start too. Fails if the marker
/// is only written where something was taken over: a later start would
/// take over what was put there since.
#[test]
fn a_first_start_with_nothing_to_take_over_is_the_first_start_all_the_same() {
    let device = device();
    let (_, taken) = device.start();
    assert_eq!(taken, 0);
    assert!(device.marker().is_file());
    device.plant(PLANTED, &rule());
    let (next, taken) = device.start();
    assert_eq!(taken, 0);
    assert!(!device.counts(&next, PLANTED));

    // Finding D10 of the review of 24 December 2026: where no note of an
    // entry was left, removing the marker alone made the next start a first
    // one again. Fails if `take_over_once` leaves no note of its own in the
    // store (`known::keep_first_start`).
    fs::remove_file(device.marker()).unwrap();
    let (third, taken) = device.start();
    assert_eq!(taken, 0, "the store knows that the first start is over");
    assert!(!device.counts(&third, PLANTED));
}

/// What waits by a note of its own (a copy from another instance, an
/// import) waits on: nobody said yes to it. Fails if the taking over skips
/// `HeldEntries::has`.
#[test]
fn an_entry_that_waits_for_a_confirmation_is_not_taken_over() {
    let device = device();
    device.plant(OWN, &rule());
    device.plant(PLANTED, &rule());
    // An earlier run copied it and noted that it waits.
    let earlier = Seals::new(MemorySeals::not_set_up());
    earlier.load_held(&device.store, false);
    assert!(earlier.hold(
        &device.store,
        vec![(RULE_KIND.to_owned(), PLANTED.to_owned())]
    ));

    let (seals, taken) = device.start();
    assert_eq!(taken, 1);
    assert!(device.counts(&seals, OWN) && !device.counts(&seals, PLANTED));
}

/// Where a vault ended, or is there, nothing is taken over: after a vault
/// every start asks, and with one the seals decide. Fails if the taking
/// over does not ask whether a vault ever was here.
#[test]
fn nothing_is_taken_over_after_a_vault_or_beside_one() {
    let after = device();
    after.plant(OWN, &rule());
    let (seals, taken) = after.start_on(MemorySeals::not_set_up(), true);
    assert_eq!(taken, 0);
    assert_eq!(seals.state(), SealState::AfterVault);
    assert!(!after.counts(&seals, OWN));
    assert!(!after.marker().exists());

    let beside = device();
    beside.plant(OWN, &rule());
    let (seals, taken) = beside.start_on(MemorySeals::open(), false);
    assert_eq!(taken, 0);
    assert!(!beside.counts(&seals, OWN), "no seal, no right");
}

/// Finding D2 of the review of 24 December 2026: setting up a vault sealed
/// whatever counted by a note, and showed none of it. A note beside an
/// entry is two plain files: a planted rule with its own note went into the
/// vault unseen.
///
/// The set-up is the vault of the test being opened for the first time,
/// which is all the core does about rights when it sets one up. Fails if
/// anything gets a seal by the set-up alone, if `Gate::noted_unconfirmed`
/// leaves out an entry that counted before (then it is sealed nowhere and
/// shown nowhere as such), if `Gate::confirm_noted` seals an entry the page
/// did not show or one that says something else by now, or if it is not in
/// the log with each entry it sealed.
#[test]
fn setting_up_a_vault_seals_nothing_until_the_user_saw_it_and_said_so() {
    let device = device();
    let place = MemorySeals::not_set_up();
    let (seals, _) = device.start_on(place.clone(), false);
    let log = Arc::new(Kept::default());
    let gate = Gate::new(Arc::new(Window), log.clone());
    gate.use_seals(seals);
    gate.use_store(device.store.clone(), device.data.path().to_owned());
    // Two rules the user gave without a vault, and one somebody planted
    // without a note.
    assert!(gate.add_rule(&Allows::Host("example.org".to_owned())));
    assert!(gate.add_rule(&Allows::Host("example.net".to_owned())));
    device.plant(PLANTED, &rule());
    assert_eq!(gate.rules().len(), 2);
    assert!(
        gate.noted_unconfirmed().is_empty(),
        "no vault, nothing to seal"
    );

    // The vault is set up and open.
    place.unlock();
    assert!(gate.rules().is_empty(), "nothing is sealed by the set-up");
    assert_eq!(gate.unconfirmed().len(), 3, "all of it is shown");
    let shown = gate.noted_unconfirmed();
    assert_eq!(shown.len(), 2, "and what counted before is marked");
    assert!(shown.iter().all(|entry| entry.kind == SealedKind::Rule));
    assert!(shown.iter().all(|entry| entry.id != PLANTED));

    // Somebody changes one of them between the page and the click, into
    // another rule that can be (one that can be none is not listed).
    let changed = shown[0].id.clone();
    device.plant(&changed, &json!({"host": "example.com"}));
    assert_eq!(
        gate.confirm_noted(gate.clicked(), &shown),
        1,
        "only what still says it"
    );
    assert_eq!(gate.rules().len(), 1);
    assert_eq!(gate.unconfirmed().len(), 2, "the two others wait on");
    assert!(gate.noted_unconfirmed().is_empty());
    let said = log.said.lock().unwrap().clone();
    let count = |word: &str| said.iter().filter(|said| **said == word).count();
    assert_eq!(count("seals_confirmed_together"), 1, "{said:?}");
    assert_eq!(count("seal_confirmed"), 1, "{said:?}");

    // Asked for something the page never listed: nothing, and no entry.
    let before = log.said.lock().unwrap().len();
    assert_eq!(gate.confirm_noted(gate.clicked(), &gate.unconfirmed()), 0);
    assert_eq!(log.said.lock().unwrap().len(), before);
}

/// Finding E5 of the third review of 24 December 2026: the mark "counted
/// already before the vault was there", with its one action for all, asked
/// for a note as it is now. A process planted a rule and its note beside a
/// vault that was there for long, and Mimir said of it that the user had
/// written it.
///
/// Fails if `Seals::noted` asks the notes on the disk, or if a vault that
/// was there at the start is taken for one set up now.
#[test]
fn an_entry_and_a_note_planted_beside_a_vault_are_not_said_to_be_the_users() {
    // What a run without a vault leaves for one entry, to be planted.
    let device = device();
    let (seals, _) = device.start();
    device.plant(PLANTED, &rule());
    assert!(seals.seal_written(RULE_KIND, PLANTED, &rule()));
    assert!(device.counts(&seals, PLANTED), "the note is a good one");
    drop(seals);

    let gate_of = |seals: Seals| {
        let gate = Gate::new(Arc::new(Window), Arc::new(Log));
        gate.use_seals(seals);
        gate.use_store(device.store.clone(), device.data.path().to_owned());
        gate
    };
    // A vault that is there at the start.
    let place = MemorySeals::open();
    let (seals, _) = device.start_on(place.clone(), false);
    let gate = gate_of(seals);
    assert_eq!(gate.unconfirmed().len(), 1, "it waits like any other");
    assert!(gate.noted_unconfirmed().is_empty(), "and nobody vouches");
    drop(gate);
    // And at every start after that.
    let (seals, _) = device.start_on(place, false);
    let gate = gate_of(seals);
    assert_eq!(gate.unconfirmed().len(), 1);
    assert!(gate.noted_unconfirmed().is_empty());

    // Planted after the set-up, in the run that made the vault.
    let device = self::device();
    let place = MemorySeals::not_set_up();
    let (seals, _) = device.start_on(place.clone(), false);
    let gate = Gate::new(Arc::new(Window), Arc::new(Log));
    gate.use_seals(seals);
    gate.use_store(device.store.clone(), device.data.path().to_owned());
    assert!(gate.add_rule(&Allows::Host("example.org".to_owned())));
    place.unlock();
    assert_eq!(gate.noted_unconfirmed().len(), 1);
    let other = Seals::new(MemorySeals::not_set_up());
    other.load_held(&device.store, false);
    device.plant(PLANTED, &rule());
    assert!(other.seal_written(RULE_KIND, PLANTED, &rule()));
    assert_eq!(gate.unconfirmed().len(), 2);
    assert_eq!(gate.noted_unconfirmed().len(), 1, "not the planted one");
}

/// An opening of a vault that exists is no set-up, and a note beside a
/// planted entry is worth nothing there either: nothing is sealed, and the
/// entry waits like any other. Fails if anything reads a note as a seal.
#[test]
fn a_note_beside_an_entry_is_never_a_seal() {
    let device = device();
    let place = MemorySeals::not_set_up();
    let (seals, _) = device.start_on(place.clone(), false);
    let gate = Gate::new(Arc::new(Window), Arc::new(Log));
    gate.use_seals(seals.clone());
    gate.use_store(device.store.clone(), device.data.path().to_owned());
    assert!(gate.add_rule(&Allows::Host("example.org".to_owned())));
    let id = gate.rules()[0].id.clone();
    place.unlock();
    place.lock();
    place.unlock();
    assert!(!device.counts(&seals, &id));
    assert!(gate.rules().is_empty());
}

/// The page "AI" lists what was taken over, in the words of its entries.
/// Fails if `Gate::taken_over` is empty for an entry that counts by having
/// been taken over, or lists one the user removed since.
#[test]
fn the_gate_names_what_was_taken_over() {
    let device = device();
    // A rule from before the notes: written by a gate that knows of none.
    let old = Gate::new(Arc::new(Window), Arc::new(Log));
    old.use_store(device.store.clone(), device.data.path().to_owned());
    assert!(old.add_rule(&Allows::Host("example.org".to_owned())));
    drop(old);

    let (seals, taken) = device.start();
    assert_eq!(taken, 1);
    let gate = Gate::new(Arc::new(Window), Arc::new(Log));
    gate.use_seals(seals);
    gate.use_store(device.store.clone(), device.data.path().to_owned());
    assert_eq!(gate.rules().len(), 1, "it counts");
    assert!(gate.unconfirmed().is_empty(), "and nothing is asked");
    let taken_over = gate.taken_over();
    let listed = &taken_over.entries;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].kind, SealedKind::Rule);
    assert_eq!(listed[0].what, "example.org");
    assert!(taken_over.at.is_some(), "with its day");

    let id = gate.rules()[0].id.clone();
    assert!(gate.remove_rule(&id));
    assert!(gate.taken_over().entries.is_empty());
}
