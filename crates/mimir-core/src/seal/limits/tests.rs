//! One reading of the registers, with something that moves in the middle of
//! it. What a decision makes of it is `tests/limits_table.rs`.

use std::sync::Arc;

use super::*;
use crate::limits::Shown;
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
