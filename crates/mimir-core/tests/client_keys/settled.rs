//! What was taken from a client is forgotten beside the vault only once the
//! seals say it, and a yes is written only in the turn of all windows (review
//! of 28 December 2026, findings M1 and L1 to L3).

use std::fs::File;

use mimir_core::seal::{BESIDE_KIND, HELD_KIND};
use serde_json::json;

use super::kept::another_window;
use super::*;

/// The file of the entry of a client.
fn file_of(setup: &Setup, id: &str) -> std::path::PathBuf {
    let place = setup.directory.path().join(CLIENT_KIND);
    let named = |path: &std::path::PathBuf| {
        let name = path.file_name().and_then(|name| name.to_str());
        name.is_some_and(|name| name.starts_with(id))
    };
    std::fs::read_dir(place)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(named)
        .expect("the file of the entry")
}

fn to(made: &MadeClient, highest: Level) -> UserChange {
    UserChange::ClientLevel {
        client: made.id.clone(),
        highest,
    }
}

/// How a program changes the entry of a client.
#[derive(Debug, Clone, Copy)]
enum Altered {
    /// Another time in it: it reads, and fits no seal.
    Time,
    Garbage,
    Gone,
}

/// Finding M1: a client is lowered while the vault is locked, Mimir starts
/// anew, and its entry is altered while the seals are settled. Fails if the
/// lower level is forgotten although the seal over the higher one stands: the
/// old file, put back, would have the old level without a yes.
#[tokio::test]
async fn an_entry_altered_while_it_is_settled_does_not_bring_the_old_level_back() {
    for altered in [Altered::Time, Altered::Garbage, Altered::Gone] {
        let mut setup = setup();
        let made = setup.makes("laptop", Level::Run);
        let kept = setup.makes("kept", Level::Read);
        let old = setup.on_disk(&made.id);
        setup.place.lock();
        assert!(setup.does(to(&made, Level::Read)));
        setup.restart();
        match altered {
            Altered::Time => {
                let mut other = setup.on_disk(&made.id);
                other["made"] = json!(7);
                setup.store.put(CLIENT_KIND, &made.id, &other).unwrap();
            }
            Altered::Garbage => std::fs::write(file_of(&setup, &made.id), b"{").unwrap(),
            Altered::Gone => std::fs::remove_file(file_of(&setup, &made.id)).unwrap(),
        }
        setup.place.unlock();
        setup.gate.settle_seals();

        setup.store.put(CLIENT_KIND, &made.id, &old).unwrap();
        for step in 0..2 {
            let answer = setup.hello(1, Some(&made.key.for_hello())).await;
            assert_eq!(
                refused(&answer),
                Some(RefusalCode::Key),
                "{altered:?} {step}"
            );
            setup.restart();
            setup.gate.settle_seals();
        }
        assert!(!setup.gate.clients_in_doubt(), "{altered:?}");
        setup.enters(2, &kept).await;
    }
}

/// Finding L9 of the review of `9e941716`: the entry of a lowered client cannot
/// be opened for a moment, right when the seals are settled. Fails if that
/// counts as an entry that is gone (`sealed_at_most`): its seal went, and the
/// user had to make the client anew. Not as root.
#[tokio::test]
async fn an_entry_that_cannot_be_opened_for_a_moment_costs_no_client() {
    use std::os::unix::fs::PermissionsExt as _;
    let mut setup = setup();
    let made = setup.makes("laptop", Level::Run);
    setup.place.lock();
    assert!(setup.does(to(&made, Level::Read)));
    setup.restart();
    let file = file_of(&setup, &made.id);
    let mode = |mode| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(&file, mode).unwrap();
    };
    mode(0o000);
    setup.place.unlock();
    setup.gate.settle_seals();
    mode(0o600);
    setup.restart();
    setup.gate.settle_seals();
    setup.enters(1, &made).await;
    assert_eq!(setup.gate.ai_clients()[0].highest, Level::Read);
}

/// The entry does not read at the moment the user lowers the client. Fails if
/// nothing is kept of it: the old file, put back, has the old level then.
#[tokio::test]
async fn a_client_whose_entry_does_not_read_is_lowered_all_the_same() {
    for locked in [false, true] {
        let setup = setup();
        let made = setup.makes("laptop", Level::Run);
        setup.enters(1, &made).await;
        let old = setup.on_disk(&made.id);
        if locked {
            setup.place.lock();
        }
        std::fs::write(file_of(&setup, &made.id), b"{").unwrap();
        assert!(!setup.does(to(&made, Level::Read)), "not said to be done");
        setup.store.put(CLIENT_KIND, &made.id, &old).unwrap();
        let answer = setup.code_of(1, Tool::MinimizePane { pane: 1 }).await;
        assert_eq!(answer, Some(RefusalCode::Level), "locked {locked}");
    }
}

/// Finding L1: another program holds the lock of all windows. Fails if a yes is
/// written all the same, or if a no waits for it.
#[test]
fn without_the_turn_of_all_windows_only_a_no_is_written() {
    let setup = setup();
    let made = setup.makes("laptop", Level::Write);
    let gate = &setup.gate;
    let held = File::open(setup.store.directory()).unwrap();
    held.lock().unwrap();

    assert!(!gate.finish(gate.begin_unticketed(to(&made, Level::Run))));
    assert_eq!(setup.on_disk(&made.id)["highest"], json!(3));
    assert!(gate.make_client_unticketed("two", Level::Read).is_none());
    assert_eq!(gate.ai_clients().len(), 1);
    assert!(setup.does(to(&made, Level::Navigate)), "a no is a no");
    assert_eq!(gate.ai_clients()[0].highest, Level::Navigate);

    held.unlock().unwrap();
    assert!(gate.finish(gate.begin_unticketed(to(&made, Level::Run))));
    assert_eq!(gate.ai_clients()[0].highest, Level::Run);
    setup.makes("two", Level::Read);
}

/// The same for the lowering itself: another window may be writing a lower level
/// into the entry right now. Fails if `Gate::lower_client` writes the entry it
/// read without the turn, or if the entry never follows the lower level.
#[test]
fn without_the_turn_of_all_windows_a_lowering_leaves_the_entry_to_later() {
    let mut setup = setup();
    let made = setup.makes("laptop", Level::Run);
    let before = setup.on_disk(&made.id);
    let held = File::open(setup.store.directory()).unwrap();
    held.lock().unwrap();
    assert!(setup.does(to(&made, Level::Read)));
    assert_eq!(setup.on_disk(&made.id), before);
    assert_eq!(setup.gate.ai_clients()[0].highest, Level::Read);

    held.unlock().unwrap();
    setup.restart();
    assert_eq!(setup.gate.ai_clients()[0].highest, Level::Read);
    setup.gate.settle_seals();
    assert_eq!(setup.on_disk(&made.id)["highest"], json!(1));
    assert_eq!(setup.gate.ai_clients()[0].highest, Level::Read);
}

/// The list is written as a whole, and whoever has the turn may be writing it
/// right now. Fails if a lowering without the turn writes it as well
/// (`InTurn::say`), if the lower level is kept nowhere else
/// (`ClientsBeside::say_alone`), or if it outlives the user's next yes.
#[test]
fn a_lowering_without_the_turn_survives_a_list_written_over() {
    let mut setup = setup();
    let made = setup.makes("laptop", Level::Run);
    let held = File::open(setup.store.directory()).unwrap();
    held.lock().unwrap();
    assert!(setup.does(to(&made, Level::Read)));
    held.unlock().unwrap();
    // There was none yet, and there is none now.
    for (kind, id) in [
        (BESIDE_KIND, "11a1750be51de07e11a1750be51de090"),
        (HELD_KIND, "11a1750be51de07e11a1750be51de091"),
    ] {
        let file = setup
            .store
            .directory()
            .join(kind)
            .join(format!("{id}.json"));
        assert!(!file.exists(), "{kind}");
    }
    setup.restart();
    assert_eq!(setup.gate.ai_clients()[0].highest, Level::Read);
    assert!(setup
        .gate
        .finish(setup.gate.begin_unticketed(to(&made, Level::Run))));
    setup.restart();
    setup.gate.settle_seals();
    assert_eq!(setup.gate.ai_clients()[0].highest, Level::Run);
}

/// Finding L1: both windows show a client at level 1, and the user raises it in
/// each, to level 4 and to level 3. Fails if the older of the two goes past the
/// smaller one (`from` in `Gate::give_client`), whichever is written first
/// (`Gate::lowers_after_all`), or if a ticket goes by the level the client has
/// when its turn comes and not by the one the user was asked at.
#[test]
fn of_two_raises_of_a_client_the_smaller_one_stands() {
    for smaller_first in [true, false] {
        for ticketed in [false, true] {
            let case = format!("smaller first {smaller_first}, ticketed {ticketed}");
            let setup = setup();
            let made = setup.makes("laptop", Level::Read);
            let (_place, other) = another_window(&setup);
            let gate = &setup.gate;
            let most = to(&made, Level::Run);
            let less = other.begin_unticketed(to(&made, Level::Write));
            if ticketed {
                let raised = Widening::ClientLevelRaised {
                    client: made.id.clone(),
                    highest: Level::Run,
                };
                assert!(gate.ask_to_widen(Ticket(1), raised));
                if smaller_first {
                    assert!(other.finish(less), "{case}");
                    setup.now.fetch_add(WIDENING_REST_MS, Ordering::SeqCst);
                    let yes = gate.confirm_widening(Ticket(1), AnswerWay::Click);
                    assert!(yes.is_ok(), "{case}: {yes:?}");
                    let begun = gate.begin_ticketed(most, gate.clicked());
                    assert!(!gate.finish(begun.expect("asked")), "{case}");
                } else {
                    setup.now.fetch_add(WIDENING_REST_MS, Ordering::SeqCst);
                    let yes = gate.confirm_widening(Ticket(1), AnswerWay::Click);
                    assert!(yes.is_ok(), "{case}: {yes:?}");
                    let begun = gate.begin_ticketed(most, gate.clicked());
                    assert!(gate.finish(begun.expect("asked")), "{case}");
                    assert!(other.finish(less), "{case}");
                }
            } else {
                let most = gate.begin_unticketed(most);
                if smaller_first {
                    assert!(other.finish(less), "{case}");
                    assert!(!gate.finish(most), "{case}");
                } else {
                    assert!(gate.finish(most), "{case}");
                    assert!(other.finish(less), "{case}");
                }
            }
            for window in [gate, &other] {
                window.settle_seals();
                assert_eq!(window.ai_clients()[0].highest, Level::Write, "{case}");
            }
            // Asked again, with that seen, it goes up.
            let again = gate.begin_unticketed(to(&made, Level::Run));
            assert!(gate.finish(again), "{case}");
        }
    }
}

/// Finding L8: a client is removed while another program holds the turn of all
/// windows, with the vault open or locked, and somebody puts its entry back.
/// Fails if the removal stands in the shared list alone, or nowhere
/// (`InTurn::keep` in `Gate::drop_client`): the client is let in again, or the
/// user can raise it; or if it does not go into the seals at the next settling.
#[tokio::test]
async fn a_removal_without_the_turn_sticks() {
    for locked in [false, true] {
        let mut setup = setup();
        let made = setup.makes("laptop", Level::Read);
        let old = setup.on_disk(&made.id);
        // Still sealed in the open vault: it takes no write either.
        setup.place.set_refuse_writes(!locked);
        if locked {
            setup.place.lock();
        }
        let held = File::open(setup.store.directory()).unwrap();
        held.lock().unwrap();
        setup.gate.remove_client(&made.id);
        held.unlock().unwrap();
        setup.place.set_refuse_writes(false);
        setup.place.unlock();

        setup.store.put(CLIENT_KIND, &made.id, &old).unwrap();
        for settled in [false, true] {
            // Another run, which knows only what is on the disk.
            setup.restart();
            if settled {
                setup.gate.settle_seals();
                setup.store.put(CLIENT_KIND, &made.id, &old).unwrap();
            }
            let case = format!("locked {locked}, settled {settled}");
            let gate = setup.gate.clone();
            assert!(gate.ai_clients().iter().all(|one| !one.counts), "{case}");
            let raised = gate.finish(gate.begin_unticketed(to(&made, Level::Run)));
            assert!(!raised, "{case}");
            let answer = setup.hello(1, Some(&made.key.for_hello())).await;
            assert_eq!(refused(&answer), Some(RefusalCode::Key), "{case}");
            assert!(!gate.clients_in_doubt(), "{case}");
        }
    }
}

/// A client is lowered in the other window while its vault is open, so the
/// entry and the seal say it, and a yes to more still waits here. The copy of
/// the seals this window had would refuse that yes by accident: it is read anew
/// first. Fails if the lowering is not told to the other windows
/// (`InTurn::took` in `Gate::lower_client`): the older yes writes over it.
#[test]
fn a_lowering_with_the_vault_open_is_told_to_the_other_window() {
    let setup = setup();
    let made = setup.makes("laptop", Level::Write);
    let (_place, other) = another_window(&setup);
    let gate = &setup.gate;
    let begun = gate.begin_unticketed(to(&made, Level::Run));

    assert!(other.finish(other.begin(to(&made, Level::Read))));
    setup.place.lock();
    setup.place.unlock();

    assert!(!gate.finish(begun));
    assert_eq!(setup.on_disk(&made.id)["highest"], json!(1));
    // Clicked with that known, a yes is one.
    assert!(gate.finish(gate.begin_unticketed(to(&made, Level::Navigate))));
    assert_eq!(gate.ai_clients()[0].highest, Level::Navigate);
}

/// Both windows have the vault open, and the first one has a copy of its seals.
/// A client is lowered or removed in the other one, and then somebody puts the
/// old file back. Fails if the first window goes by its copy, in which the old
/// seal still stands (`Seals::look_again`), for a connection it has or for a new
/// one. Each of the two is asked first once: the first look brings the copy up
/// to date for the one after it.
#[tokio::test]
async fn a_seal_taken_away_in_the_other_window_does_not_count_in_this_one() {
    for (removes, door_first) in [(false, false), (true, false), (false, true), (true, true)] {
        let setup = setup();
        let made = setup.makes("laptop", Level::Run);
        let (_place, other) = another_window(&setup);
        setup.enters(1, &made).await;
        let call = Tool::MinimizePane { pane: 1 };
        let before = setup.code_of(1, call.clone()).await;
        assert_ne!(before, Some(RefusalCode::Key), "let through to the pane");
        let old = setup.on_disk(&made.id);

        let no = if removes {
            UserChange::ClientRemoved(made.id.clone())
        } else {
            to(&made, Level::Read)
        };
        assert!(other.finish(other.begin(no)));
        setup.store.put(CLIENT_KIND, &made.id, &old).unwrap();

        if door_first {
            let answer = setup.hello(3, Some(&made.key.for_hello())).await;
            assert_eq!(refused(&answer), Some(RefusalCode::Key), "{removes}");
        }
        let answer = setup.code_of(1, call).await;
        assert_eq!(answer, Some(RefusalCode::Key), "removes {removes}");
        let answer = setup.hello(2, Some(&made.key.for_hello())).await;
        assert_eq!(refused(&answer), Some(RefusalCode::Key), "{removes}");
    }
}

/// Another program holds the lock of all windows while the seals are settled: a
/// window may be lowering this very client in it. Fails if an entry is written
/// and sealed all the same (`Gate::settle_clients`), or if the lower level is
/// forgotten meanwhile.
#[test]
fn without_the_turn_of_all_windows_no_client_is_settled() {
    let mut setup = setup();
    let made = setup.makes("laptop", Level::Run);
    let old = setup.on_disk(&made.id);
    setup.place.lock();
    assert!(setup.does(to(&made, Level::Read)));
    setup.restart();
    setup.store.put(CLIENT_KIND, &made.id, &old).unwrap();
    setup.place.unlock();

    let held = File::open(setup.store.directory()).unwrap();
    held.lock().unwrap();
    setup.gate.settle_seals();
    assert_eq!(setup.on_disk(&made.id), old, "nothing is written");
    assert_eq!(setup.gate.ai_clients()[0].highest, Level::Read);

    held.unlock().unwrap();
    setup.gate.settle_seals();
    assert_eq!(setup.on_disk(&made.id)["highest"], json!(1));
    assert_eq!(setup.gate.ai_clients()[0].highest, Level::Read);
}

/// Finding L2: a lower level is kept beside the vault, and the vault still
/// takes no write when the user raises the client again. Fails if the lower
/// level is lifted before the new entry has its seal.
#[test]
fn a_raise_that_gets_no_seal_lifts_nothing() {
    let setup = setup();
    let made = setup.makes("laptop", Level::Run);
    let old = setup.on_disk(&made.id);
    let gate = &setup.gate;
    setup.place.set_refuse_writes(true);
    assert!(!setup.does(to(&made, Level::Read)));
    setup.store.put(CLIENT_KIND, &made.id, &old).unwrap();

    assert!(!gate.finish(gate.begin_unticketed(to(&made, Level::Run))));
    setup.store.put(CLIENT_KIND, &made.id, &old).unwrap();
    assert_eq!(gate.ai_clients()[0].highest, Level::Read);

    // With the vault taking it the raise is one.
    setup.place.set_refuse_writes(false);
    assert!(gate.finish(gate.begin_unticketed(to(&made, Level::Run))));
    assert_eq!(gate.ai_clients()[0].highest, Level::Run);
}

/// The same where the list itself cannot be written. Fails if the lower level
/// is gone from the memory of this run although it could not be lifted. Not as
/// root.
#[test]
fn a_level_that_could_not_be_lifted_holds_on() {
    use std::os::unix::fs::PermissionsExt as _;
    let setup = setup();
    let made = setup.makes("laptop", Level::Run);
    let old = setup.on_disk(&made.id);
    let gate = &setup.gate;
    setup.place.set_refuse_writes(true);
    assert!(!setup.does(to(&made, Level::Read)));
    setup.place.set_refuse_writes(false);
    setup.store.put(CLIENT_KIND, &made.id, &old).unwrap();
    // The note goes on, and the list it is about cannot be taken away.
    let lists = setup.directory.path().join(BESIDE_KIND);
    let mode = |mode| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(&lists, mode).unwrap();
    };
    mode(0o500);
    let done = gate.finish(gate.begin_unticketed(to(&made, Level::Run)));
    let highest = gate.ai_clients()[0].highest;
    mode(0o700);
    assert!(!done);
    assert_eq!(highest, Level::Read);
}

/// Takes every entry, and does something once when a client is made: after the
/// name was looked at, and before the client is written.
struct Between(Mutex<Option<Step>>);

impl AuditSink for Between {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        if entry.tool == "ai_client_made" {
            let step = self.0.lock().unwrap().take();
            if let Some(step) = step {
                step();
            }
        }
        Ok(())
    }
}

/// Finding L3: two windows make a client of the same name at the same time.
/// Fails if the name is looked at only before the turn of all windows: the two
/// would share their limits and their name in the log.
#[test]
fn two_windows_never_make_two_clients_of_one_name() {
    let setup = setup();
    let (_place, other) = another_window(&setup);
    let step: Step = Box::new(move || {
        other
            .make_client_unticketed("Laptop", Level::Read)
            .expect("the other window is first");
    });
    let log = Arc::new(Between(Mutex::new(Some(step))));
    let gate = Gate::new(setup.window.clone(), log);
    gate.use_seals(Seals::new(setup.place.clone()));
    gate.use_store(setup.store.clone(), setup.directory.path().to_owned());

    assert!(gate.make_client_unticketed("laptop", Level::Run).is_none());

    let listed = gate.ai_clients();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, "Laptop");
}
