//! One reading of the registers, with something that moves in the middle of
//! it. What a decision makes of it is `tests/limits_table.rs`.

use std::fs::File;
use std::sync::Arc;

use super::*;
use crate::limits::{Give, MachineItem, Shown};
use crate::seal::MemorySeals;

fn place() -> Place {
    Place {
        profile: None,
        session: "work".to_owned(),
    }
}

fn at_most(highest: Level) -> [Word; 1] {
    let shown = Shown {
        place: place(),
        made: None,
        ours: false,
        by_profile: BTreeSet::new(),
    };
    [Word::Take(Take::AtMost(shown, highest))]
}

struct Two {
    _directory: tempfile::TempDir,
    places: [Arc<MemorySeals>; 2],
    seals: [Seals; 2],
}

/// Two windows over an open vault with a register that says level 3.
fn two() -> Two {
    let directory = tempfile::tempdir().unwrap();
    let place = MemorySeals::open();
    let other = place.another_window();
    other.unlock();
    let places = [place, other];
    let seals = places.clone().map(|place| {
        let seals = Seals::new(place);
        seals.limits_place(&Arc::new(Store::open(directory.path()).unwrap()));
        seals
    });
    assert!(seals[0].make_limits(&moved::Old::default()));
    assert!(seals[0].limits_say(&at_most(Level::Write), Moment::default()));
    Two {
        _directory: directory,
        places,
        seals,
    }
}

/// Finding L3 of the review of `0ff8ebee..cbf46a5f`: what waits beside the
/// vault is taken in by the other window between the two looks. Fails if it is
/// in neither of them then, as the sets of a pane were read.
#[test]
fn what_is_taken_in_meanwhile_is_in_the_reading() {
    let two = two();
    for place in &two.places {
        place.lock();
    }
    assert!(two.seals[0].limits_say(&at_most(Level::Read), Moment::default()));
    two.places[1].unlock();
    let _ = two.seals[1].limits();
    // Locked for the look at the vault itself, so that what it said before is
    // what counts there.
    let (place_of_other, other) = (two.places[0].clone(), two.seals[0].clone());
    two.places[1].after_look(LIMITS_NAME, move || {
        place_of_other.unlock();
        other.limits_absorb(false, &BTreeSet::from([place()]));
    });
    let said = two.seals[1].registers();
    assert_eq!(said.said(&place()), Some(Level::Read));
}

/// Finding L2 of the same review: the vault opens in a run that never looked,
/// between two looks. Fails if "nothing was read" is then "there is nothing".
#[test]
fn a_vault_that_opens_meanwhile_leaves_nothing_untold() {
    let two = two();
    let late = two.places[0].another_window();
    let seals = Seals::new(late.clone());
    let _ = seals.reading();
    late.after_look(LIMITS_NAME, {
        let late = late.clone();
        move || late.unlock()
    });
    let said = seals.registers();
    assert!(said.vault != InForce::Nothing || !said.told);
}

/// The other way round: the vault ends between the looks. Fails if nobody looks
/// beside it once more: it was not there at the first look, and the vault says
/// nothing at the second.
#[test]
fn what_a_vault_leaves_meanwhile_is_in_the_reading() {
    let two = two();
    let store = Arc::new(Store::open(two._directory.path()).unwrap());
    assert!(two.seals[0].note_end(&store));
    let said = two.seals[0].registers_while(|| {
        two.places[0].remove();
        two.seals[0].vault_ended();
    });
    assert_eq!(said.most(&place()), Level::Write);
}

/// The end of a vault in this window, for both windows, before and after it is
/// said.
#[test]
fn what_a_vault_restricted_is_in_every_reading_of_its_end() {
    let two = two();
    let store = Arc::new(Store::open(two._directory.path()).unwrap());
    assert!(two.seals[0].note_end(&store));
    let level = |seals: &Seals| seals.registers().most(&place());
    assert_eq!(level(&two.seals[0]), Level::Write);
    two.places[0].remove();
    for seals in &two.seals {
        assert_eq!(level(seals), Level::Write, "gone, and nobody said so");
    }
    two.seals[0].vault_ended();
    for seals in &two.seals {
        assert_eq!(level(seals), Level::Write, "ended");
    }
}

/// Finding L2 of the review of `9e941716`. The disk takes nothing any more when
/// the files of the vault are gone. Fails if what says that there was a vault
/// goes all the same (`Seals::vault_ended_with` without the answer of
/// `limits_leave`): a run that breaks off then, with a draft somebody emptied,
/// leaves nothing that holds anything back.
#[test]
fn what_says_that_there_was_a_vault_goes_only_once_the_rest_is_written() {
    use std::os::unix::fs::PermissionsExt;

    for written in [true, false] {
        let two = two();
        let store = Arc::new(Store::open(two._directory.path()).unwrap());
        assert!(two.seals[0].note_end(&store));
        two.places[0].remove();
        let place_beside = two._directory.path().join(crate::seal::BESIDE_KIND);
        let mode = |mode| {
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(&place_beside, mode).unwrap();
        };
        if !written {
            mode(0o500);
        }
        let mut left = false;
        two.seals[0].vault_ended_with(|| left = true);
        mode(0o700);
        assert_eq!(left, written);
        let now = two.seals[0].registers().most(&place());
        assert_eq!(now, Level::Write, "in force either way");
    }
}

/// Finding L6 of the same review. Two requests to delete the vault run at once
/// in one window, and the one that fails takes the draft of the other with it.
/// Fails if that other one goes on without anything to compare
/// (`Seals::limits_end_holds`).
#[test]
fn an_end_whose_draft_was_taken_back_does_not_happen() {
    let two = two();
    let store = Arc::new(Store::open(two._directory.path()).unwrap());
    assert!(two.seals[0].note_end(&store));
    assert!(two.seals[0].note_end(&store), "the second request");
    assert!(two.seals[0].limits_end_holds());
    two.seals[0].end_not_done();
    assert!(!two.seals[0].limits_end_holds());
    // Asked again it goes.
    assert!(two.seals[0].note_end(&store));
    assert!(two.seals[0].limits_end_holds());
    // What was taken back is nothing to a later one that has no draft: there is
    // no vault here any more.
    two.seals[0].end_not_done();
    two.places[0].remove();
    two.seals[0].vault_ended_with(|| {});
    assert!(two.seals[0].note_end(&store));
    assert!(two.seals[0].limits_end_holds());
}

/// Finding L5 of the same review. A write is noted before the vault is asked to
/// take it, and the note goes back if it does not. A locked window looks right
/// in between. Fails if it holds its copy for overtaken from then on
/// (`Held::when_withheld` that goes by one look at the note), or if a note that
/// stays is forgotten once it is gone.
#[test]
fn a_write_the_vault_did_not_take_overtakes_nobody() {
    let two = two();
    let most = |seals: &Seals| seals.registers().most(&place());
    assert_eq!(most(&two.seals[1]), Level::Write);
    two.places[1].lock();
    assert_eq!(most(&two.seals[1]), Level::Write);
    let inner = two.seals[0].inner.as_ref().unwrap();
    let beside = &inner.limits.beside;
    let before = beside.witness().unwrap();
    let next = before.after(&at_most(Level::Read));
    beside.alone(|alone| {
        assert!(alone.is_some());
        beside.bear_witness(next, alone);
        // Another thread, as another window is: it waits for the turn, and
        // gives up.
        let other = two.seals[1].clone();
        let looks = std::thread::spawn(move || other.registers().most(&place()));
        assert_eq!(looks.join().unwrap(), Level::Read, "nobody can say");
        beside.bear_witness(before, alone);
    });
    assert_eq!(most(&two.seals[1]), Level::Write, "it was not taken");
    // One that stays is for good, also where somebody takes it away.
    beside.alone(|alone| beside.bear_witness(next, alone));
    assert_eq!(most(&two.seals[1]), Level::Read);
    beside.alone(|alone| beside.bear_witness(before, alone));
    assert_eq!(most(&two.seals[1]), Level::Read);
}

/// Another program holds the turn of all windows until this is dropped.
fn turn_is_taken(two: &Two) -> File {
    let directory = File::open(two._directory.path()).unwrap();
    directory.lock().unwrap();
    directory
}

fn end_the_vault(two: &Two) {
    let store = Arc::new(Store::open(two._directory.path()).unwrap());
    assert!(two.seals[0].note_end(&store));
    two.places[0].remove();
    two.seals[0].vault_ended();
}

/// Another program holds the turn of all windows: a window may be writing down
/// a "no" in it. Fails if a level is raised all the same, beside the vault
/// (`Beside::say`) or in it (`Seals::write_register`), if what restricts among
/// the same words is dropped with it, or if the yes never counts again.
#[test]
fn without_the_turn_of_all_windows_a_no_counts_and_a_yes_does_not() {
    for ended in [false, true] {
        let two = two();
        if ended {
            end_the_vault(&two);
        }
        let seals = &two.seals[0];
        let most = || seals.registers().most(&place());
        let says = |words: &[Word]| seals.limits_say(words, seals.limits_moment());
        let raise = Word::Give(Give::Level(place(), Level::Run));
        let [lower] = at_most(Level::Navigate);
        assert_eq!(most(), Level::Write, "ended: {ended}");

        let held = turn_is_taken(&two);
        assert!(!says(std::slice::from_ref(&raise)), "ended: {ended}");
        assert_eq!(most(), Level::Write, "ended: {ended}");
        assert!(!says(&[raise.clone(), lower]), "ended: {ended}");
        assert_eq!(most(), Level::Navigate, "ended: {ended}");
        drop(held);

        assert!(says(&[raise]), "ended: {ended}");
        assert_eq!(most(), Level::Run, "ended: {ended}");
    }
}

/// The vault stays, and another window may be writing its own draft right now.
/// Fails if `Beside::undo_draft` clears the place without the turn.
#[test]
fn without_the_turn_a_draft_is_not_taken_back() {
    let two = two();
    let store = Arc::new(Store::open(two._directory.path()).unwrap());
    assert!(two.seals[0].note_end(&store));
    let draft = &two.seals[0].inner.as_ref().unwrap().limits.draft;
    let before = draft.now();
    let held = turn_is_taken(&two);
    two.seals[0].end_not_done();
    drop(held);
    assert_eq!(draft.now(), before);
    // It counts for nothing while there is a vault.
    let most = two.seals[1].registers().most(&place());
    assert_eq!(most, Level::Write);
}

/// The vault is gone while another program holds the turn. Fails if
/// `Beside::take_draft` empties the draft then, if what says that there was a
/// vault goes, or if the draft is not taken over once the turn is free.
#[test]
fn without_the_turn_a_draft_is_not_taken_over() {
    let two = two();
    let store = Arc::new(Store::open(two._directory.path()).unwrap());
    let seals = &two.seals[0];
    let most = || seals.registers().most(&place());
    assert!(seals.note_end(&store));
    two.places[0].remove();
    let held = turn_is_taken(&two);
    let mut left = false;
    seals.vault_ended_with(|| left = true);
    assert!(!left);
    assert_eq!(most(), Level::Write);
    drop(held);
    assert!(!seals.take_limits_lost(), "nothing was lost");
    let draft = &seals.inner.as_ref().unwrap().limits.draft;
    assert_eq!(draft.now(), Now::Is(Said::default()), "taken over");
    assert_eq!(most(), Level::Write);
}

/// The log did not take the word for a loss, and another window is writing.
/// Fails if `Beside::give_back_found` writes over that one without the turn, or
/// if the loss is not said exactly once afterwards.
#[test]
fn a_loss_the_log_refused_is_owed_until_the_turn_is_free() {
    let two = two();
    end_the_vault(&two);
    let seals = &two.seals[0];
    let beside = &seals.inner.as_ref().unwrap().limits.beside;
    let before = beside.now();
    let held = turn_is_taken(&two);
    seals.give_back_limits_lost();
    assert_eq!(beside.now(), before, "nothing was written");
    drop(held);
    assert!(seals.take_limits_lost());
    assert!(!seals.take_limits_lost(), "once");
}

/// Fails if a register that does not read is written over without the turn
/// (`Seals::limits_anew`): another window may be saying a word to it.
#[test]
fn without_the_turn_no_register_is_made_anew() {
    let two = two();
    let seals = &two.seals[0];
    two.places[0].put_raw(LIMITS_NAME, b"nonsense");
    assert_eq!(seals.limits(), InForce::Unreadable);
    let held = turn_is_taken(&two);
    assert!(!seals.start_anew());
    assert_eq!(seals.limits(), InForce::Unreadable);
    drop(held);
    assert!(seals.start_anew());
    assert_eq!(seals.registers().most(&place()), Level::Read);
}

/// The user gives level 1 back in one window, and takes it away in the other
/// one right after the register has the yes, before the note about it is
/// written. Fails if the note says "on" then (`Seals::limits_note_level_1_on`
/// without a look inside the turn): a vault that locks would let level 1 back
/// in.
#[test]
fn the_note_about_level_1_does_not_outrun_a_later_no() {
    let two = two();
    let item = MachineItem::Level(Level::Read);
    let [seals, other] = &two.seals;
    let noted_off = || {
        let inner = seals.inner.as_ref().unwrap();
        inner.limits.beside.level_1_is_noted_off()
    };
    let gives = || seals.limits_say(&[Word::Give(item.give())], seals.limits_moment());
    let _ = seals.limits_take(&[item.take()]);
    assert!(noted_off());
    let other = other.clone();
    two.places[0].after_put(LIMITS_NAME, move || {
        let _ = other.limits_take(&[item.take()]);
    });
    let _ = gives();
    assert!(seals.registers().machine().is_taken(item));
    assert!(noted_off());
    // Clicked with that known, it goes with the yes.
    assert!(gives());
    assert!(!seals.registers().machine().is_taken(item));
    assert!(!noted_off());
}
