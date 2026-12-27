//! Somebody who can write the user's files, and has no key, works at the notes
//! beside the vault (block R5d; review of `9ffe440b..b6881973`). Each finding
//! as the review tells it; the steps by themselves are in the table.

use std::collections::BTreeSet;

use mimir_core::limits::register::{Register, LIMITS_NAME};
use mimir_core::limits::Take;
use mimir_proto::control::Level;
use serde_json::json;

use crate::world::{World, A, B, DRAFT_NOTE, FORGED, NOTE, WITNESS};

/// A window that read level 1 for pane 1 from the register of the vault,
/// where alone it stands.
pub fn one_level_in_the_vault() -> World {
    let mut world = World::new(true);
    world.settle(A);
    world.settle(B);
    world.click(A, 1, Level::Read);
    world.wipe_notes();
    world.look();
    world
}

/// Finding M1. The vault is moved away, and one note says that it ended and
/// left nothing. Fails if a window that knows better believes it, at once or
/// when the user says that the vault is gone.
#[test]
fn a_planted_end_takes_nothing_from_a_window_that_knew() {
    for locked in [false, true] {
        for true_number in [false, true] {
            let case = format!("locked: {locked}, the true number: {true_number}");
            let mut world = one_level_in_the_vault();
            if locked {
                world.lock(A);
            }
            // The strongest there is: it names the very last write.
            let last = world.note(WITNESS).unwrap();
            let last = last.split(' ').next().unwrap();
            let of = if true_number { last } else { "999999" };
            world.vanish();
            world.plant_note(NOTE, &format!("1 - of={of}"));
            assert_eq!(world.levels(A), world.owner.chosen, "{case}");
            world.look();
            assert_eq!(world.levels(A), world.owner.chosen, "{case}, looked");
            world.say_gone(A);
            assert_eq!(world.levels(A), world.owner.chosen, "{case}, said");
            world.restart(A);
            assert_eq!(world.levels(A), world.owner.chosen, "{case}, restarted");
        }
    }
}

/// The same for a window that never read the register: it knows nothing, and a
/// note does not change that. Fails if the note alone gives something.
#[test]
fn a_planted_end_gives_nothing_to_a_window_that_never_knew() {
    let mut world = one_level_in_the_vault();
    world.restart(A);
    world.vanish();
    // A number no window has seen: by that alone it would be the last word.
    world.plant_note(NOTE, "1099511627776 - of=9999999999999");
    assert_eq!(world.levels(A), [Level::Read; 3]);
    // Nor by the user's word that the vault is gone: no vault ever wrote that
    // number.
    world.say_gone(A);
    assert_eq!(world.levels(A), [Level::Read; 3], "said");
    world.restart(A);
    assert_eq!(world.levels(A), [Level::Read; 3], "restarted");
}

/// Finding M2. A window that wrote nothing has read what lies beside the vault
/// that ended. Both files go, or an older pair is put back that fits. Fails if
/// it believes that, or if the loss is not said exactly once.
#[test]
fn a_window_that_only_read_notices_what_is_taken_or_put_back() {
    for put_back in [false, true] {
        let mut world = World::new(false);
        world.end_of_a_vault();
        let older = world.beside();
        world.click(A, 1, Level::Read);
        world.wipe_notes();
        world.restart(A);
        world.restart(B);
        world.look();
        assert_eq!(world.levels(A), world.owner.chosen);
        world.put_beside(if put_back { older } else { [None, None] });
        for who in [A, B] {
            assert_eq!(world.levels(who), [Level::Read; 3], "put back: {put_back}");
        }
        let said = world.said;
        world.look();
        world.look();
        assert_eq!(world.said, said + 1, "put back: {put_back}");
        world.restart(A);
        assert_eq!(world.levels(A), [Level::Read; 3], "restarted");
    }
}

/// Finding M3. The number in the note of the last write is forged, and a new
/// vault is set up. Fails if that number gets into the sealed register: every
/// later "no" broke off before it was kept anywhere.
#[test]
fn a_forged_number_never_reaches_a_new_register() {
    // The highest there almost is, and one that reads.
    let one_that_reads = format!("{} 0", 1_u64 << 61);
    for forged in [FORGED, &one_that_reads] {
        let mut world = World::new(true);
        world.settle(A);
        world.click(A, 1, Level::Write);
        world.look();
        world.end(A);
        world.plant_note(WITNESS, forged);
        world.restart(A);
        world.new_vault(A);
        world.click(A, 1, Level::Navigate);
        world.click(A, 2, Level::Read);
        assert_eq!(world.levels(A), world.owner.chosen, "{forged}");
        world.wipe_notes();
        world.restart(A);
        world.open(A);
        assert_eq!(world.levels(A), world.owner.chosen, "{forged}, restarted");
        let register = world.windows[A].place.get_raw(LIMITS_NAME).unwrap();
        let register: serde_json::Value = serde_json::from_slice(&register).unwrap();
        assert!(register["revision"].as_u64().unwrap() < 1 << 60, "{forged}");
    }
}

/// The same for "Siegel neu anlegen", which counts on as well.
#[test]
fn a_forged_number_never_reaches_a_register_made_anew() {
    let mut world = one_level_in_the_vault();
    world.lock(A);
    world.lock(B);
    world.plant_note(WITNESS, FORGED);
    world.damage_register();
    world.restart(A);
    world.windows[A].place.unlock();
    world.anew(A);
    assert_eq!(world.levels(A), [Level::Read; 3]);
    world.click(A, 1, Level::Navigate);
    world.click(A, 1, Level::Read);
    world.click(A, 2, Level::Write);
    world.restart(A);
    world.open(A);
    assert_eq!(world.levels(A), [Level::Read, Level::Write, Level::Read]);
}

/// A register a Mimir before this one sealed with such a number. Fails if a
/// "no" breaks off over it, or if there is no way out: it does not read, and is
/// made anew.
#[test]
fn a_register_with_a_number_nobody_reaches_does_not_read() {
    let mut world = one_level_in_the_vault();
    let spoiled = json!({"v": 1, "revision": u64::MAX, "takes": 0, "rebuilt": false,
        "sessions": []});
    let place = world.windows[A].place.clone();
    place.put_raw(LIMITS_NAME, spoiled.to_string().as_bytes());
    world.owner.damaged = true;
    assert_eq!(world.levels(A), [Level::Read; 3]);
    world.click(A, 2, Level::Read);
    world.restart(A);
    world.open(A);
    assert_eq!(world.levels(A), [Level::Read; 3]);
    world.anew(A);
    world.click(A, 2, Level::Write);
    world.restart(A);
    world.open(A);
    assert_eq!(world.levels(A), [Level::Read, Level::Write, Level::Read]);
}

/// The number of the pair beside the vault is the highest there is. Fails if
/// the next "no" breaks off, if the loss is not said once, or if the user can
/// never raise anything again.
#[test]
fn a_forged_number_beside_the_vault_stops_no_click() {
    let mut world = World::new(false);
    world.windows[A]
        .store
        .put(
            mimir_core::seal::HELD_KIND,
            NOTE,
            &json!({"kind": "limits", "entry": "18446744073709551615 - of=0"}),
        )
        .unwrap();
    world.click(A, 1, Level::Read);
    assert_eq!(world.levels(A)[0], Level::Read);
    world.look();
    assert_eq!(world.said, 1);
    world.wipe_notes();
    world.restart(A);
    world.restart(B);
    assert_eq!(world.levels(A)[0], Level::Read);
    world.click(A, 1, Level::Write);
    world.click(A, 2, Level::Run);
    world.restart(A);
    let raised = [Level::Write, Level::Run, Level::Read];
    assert_eq!([A, B].map(|who| world.levels(who)), [raised; 2]);
}

/// The last number that reads, with a pair that fits: the count has to begin
/// anew. Fails if the click is lost by that, or if the window that saw the high
/// number takes what is there then for the last word.
#[test]
fn a_count_that_is_used_up_begins_anew() {
    let mut world = World::new(false);
    world.plant_note(NOTE, &format!("{} - of=0", 1_u64 << 62));
    assert_eq!([A, B].map(|who| world.levels(who)), [[Level::Run; 3]; 2]);
    world.click(A, 1, Level::Navigate);
    world.wipe_notes();
    assert_eq!(world.levels(A), world.owner.chosen);
    assert_eq!(world.levels(B), [Level::Read; 3], "the number went down");
    world.restart(A);
    assert_eq!(world.levels(A), world.owner.chosen);
    world.click(A, 1, Level::Write);
    world.restart(A);
    assert_eq!(world.levels(A), world.owner.chosen, "and it can be raised");
}

/// This window was overtaken while it was locked, and has seen that. Then the
/// vault goes, and the note that says so goes as well. Fails if its older copy
/// is the last word again by that.
#[test]
fn an_overtaken_window_stays_overtaken_without_the_note() {
    let mut world = World::new(true);
    world.settle(A);
    world.settle(B);
    world.click(A, 1, Level::Write);
    world.look();
    world.lock(B);
    world.click(A, 1, Level::Read);
    world.wipe_notes();
    assert_eq!(world.levels(B), [Level::Read; 3]);
    world.vanish();
    assert!(world.take_witness());
    assert_eq!(world.levels(B)[0], Level::Read);
    // The files come back as they were: it is locked, and knows no more.
    world.come_back();
    assert_eq!(world.levels(B), [Level::Read; 3]);
    world.open(B);
    assert_eq!(world.levels(B), world.owner.chosen);
}

/// The note is damaged, and before the window that wrote it looks, another one
/// that starts now says "no". It counts from the beginning. Fails if the first
/// one takes its own older memory, with the higher number, for all there is.
#[test]
fn a_no_after_a_loss_is_not_outranked_by_an_older_memory() {
    let mut world = World::new(false);
    world.end_of_a_vault();
    world.click(B, 2, Level::Navigate);
    world.plant_note(NOTE, "nonsense");
    world.restart(A);
    world.click(A, 1, Level::Read);
    world.wipe_notes();
    assert_eq!(world.levels(B)[0], Level::Read);
    world.look();
    assert_eq!(world.levels(B)[0], Level::Read);
    world.restart(A);
    world.restart(B);
    assert_eq!([A, B].map(|who| world.levels(who)[0]), [Level::Read; 2]);
}

/// What the note itself says is under its digest as well. Fails if somebody can
/// change a word of it, here up to which write the vault that ended is all
/// there, and it goes on counting.
#[test]
fn a_note_that_was_edited_is_a_loss() {
    let mut world = World::new(false);
    world.end_of_a_vault();
    world.restart(A);
    world.restart(B);
    let note = world.note(NOTE).unwrap();
    let (kept, of) = note.rsplit_once(" of=").expect("it says of which write");
    world.plant_note(NOTE, &format!("{kept} of={of}1"));
    assert_eq!(world.levels(A), [Level::Read; 3]);
    world.look();
    world.look();
    assert_eq!(world.said, 1);
}

/// An older pair that fits is put back in the place of what this window wrote
/// last. Nobody can tell that from a "no" of a window that had to count anew
/// and got a lower number. Fails if the window takes its own memory for all
/// there is.
#[test]
fn a_pair_with_a_lower_number_restricts_as_well() {
    let mut world = World::new(false);
    world.end_of_a_vault();
    world.click(B, 1, Level::Read);
    let lower = world.beside();
    world.click(B, 1, Level::Write);
    world.wipe_notes();
    assert_eq!(world.levels(B)[0], Level::Write);
    world.put_beside(lower);
    assert_eq!(world.levels(B)[0], Level::Read);
    world.look();
    assert_eq!([A, B].map(|who| world.levels(who)[0]), [Level::Read; 2]);
}

/// The note is damaged. A window that starts then finds that and writes the
/// loss down, and one that only read before looks after it. Fails if the number begins
/// so low that the second one takes it for one more loss.
#[test]
fn a_loss_is_not_found_again_by_the_number_it_gets() {
    let mut world = World::new(false);
    world.end_of_a_vault();
    // A number the first few writes of a new count do not reach.
    for _ in 0..4 {
        world.click(A, 2, Level::Navigate);
        world.click(A, 2, Level::Write);
    }
    world.wipe_notes();
    world.restart(B);
    world.look();
    world.plant_note(NOTE, "nonsense");
    world.restart(A);
    for _ in 0..3 {
        world.look();
    }
    assert_eq!(world.said, 1);
}

/// The draft of an end is damaged once the vault is gone, while Mimir runs.
/// Fails if the strictest holds then and nobody says why, or says it twice.
#[test]
fn a_draft_damaged_after_the_end_is_said_once() {
    let mut world = World::new(false);
    world.end_of_a_vault();
    world.restart(A);
    world.restart(B);
    world.look();
    world.plant_note(DRAFT_NOTE, "nonsense");
    assert_eq!(world.levels(A), [Level::Read; 3]);
    for _ in 0..3 {
        world.look();
    }
    assert_eq!(world.said, 1);
    assert_eq!([A, B].map(|who| world.levels(who)), [[Level::Read; 3]; 2]);
    assert!(world.windows[B]
        .gate
        .set_pane_level_unticketed(1, Level::Write));
    world.restart(A);
    assert_eq!(world.levels(A), [Level::Write, Level::Read, Level::Read]);
}

/// Finding L2. Another program holds the turn, and the files are half written.
/// Fails if a loss is written down or said without the turn.
#[test]
fn without_the_turn_no_loss_is_written_down() {
    let mut world = World::new(false);
    world.end_of_a_vault();
    let before = world.beside();
    world.click(A, 2, Level::Navigate);
    world.look();
    let after = world.beside();
    let half = [before[0].clone(), after[1].clone()];
    world.put_beside(half.clone());
    world.restart(B);
    let directory = std::fs::File::open(world.directory.path()).unwrap();
    directory.lock().unwrap();
    assert_eq!(world.levels(B), [Level::Read; 3], "until it is known");
    assert!(!world.windows[B].seals.take_limits_lost());
    assert_eq!(world.beside(), half);
    world.put_beside(after);
    directory.unlock().unwrap();
    assert_eq!(world.levels(B), world.owner.chosen);
    assert!(
        !world.windows[B].seals.take_limits_lost(),
        "nothing was lost"
    );
}

/// Nobody does anything: the user has a bar list, and ends the vault. What is
/// kept beside it is the sessions alone. Fails if the window that wrote it
/// remembers more than it reads back: it took that for a change by somebody
/// else, and said so every minute.
#[test]
fn a_bar_list_makes_no_loss_of_an_ordinary_end() {
    let mut world = World::new(true);
    world.settle(A);
    let bar = Take::Bar {
        list: "aa11aa11aa11aa11aa11aa11aa11aa11".to_owned(),
        name: "mine".to_owned(),
        rules: BTreeSet::from([vec!["shutdown".to_owned()]]),
    };
    let register = Register::new(world.windows[A].place.clone());
    register.take(&bar).unwrap();
    world.click(A, 1, Level::Write);
    world.look();
    world.end(A);
    for _ in 0..3 {
        world.look();
    }
    assert_eq!(world.said, 0);
    assert_eq!(world.levels(A), world.owner.chosen);
}
