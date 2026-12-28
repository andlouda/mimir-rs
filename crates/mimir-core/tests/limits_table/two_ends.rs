//! Two windows that both want to end the vault, somebody at the draft of an
//! end, and an older file that comes back under a locked window (findings H1
//! and M1 of the review of `ea61f7d0`).

use mimir_core::limits::register::LIMITS_NAME;
use mimir_proto::control::Level;

use crate::attacks::one_level_in_the_vault;
use crate::harm::AT_THE_DRAFT;
use crate::world::{World, A, B};

/// The window that is not this one.
fn other(who: usize) -> usize {
    1 - who
}

/// H1, scenario A. Both windows ask for the end, and one gets a wrong proof.
/// Fails if that takes the draft of the other one away (`Beside::undo_draft`
/// without a look at whose it is, or without what was there before), and with
/// it everything that was restricted; or if a loss is said where there is none.
#[test]
fn an_end_that_does_not_happen_leaves_the_draft_of_the_other_window() {
    for ends in [A, B] {
        for first in [A, B] {
            let mut world = one_level_in_the_vault();
            let chosen = world.owner.chosen;
            assert_eq!(chosen[0], Level::Read);
            world.begin_end(first);
            world.begin_end(other(first));
            world.windows[other(ends)].seals.end_not_done();
            let case = format!("ends in {ends}, asked first in {first}");
            assert!(world.finish_end(ends, true), "{case}");
            assert_eq!(world.levels(ends), chosen, "{case}");
            world.look();
            world.say_gone(other(ends));
            world.look();
            assert_eq!([A, B].map(|who| world.levels(who)), [chosen; 2], "{case}");
            assert_eq!(world.said, 0, "{case}: nothing was lost");
            world.restart(ends);
            assert_eq!(world.levels(ends), chosen, "{case}, restarted");
        }
    }
}

/// The same, and the window whose end happens breaks off right after the files
/// went. Its memory is gone, so the draft on the disk is all there is. Fails if
/// `Beside::undo_draft` leaves nothing in its place.
#[test]
fn the_draft_that_is_left_outlives_a_break() {
    for first in [A, B] {
        let mut world = one_level_in_the_vault();
        let chosen = world.owner.chosen;
        world.begin_end(first);
        world.begin_end(other(first));
        world.windows[B].seals.end_not_done();
        world.windows[A].place.remove();
        world.marker = false;
        world.ended = true;
        world.restart(A);
        assert_eq!(world.levels(A), chosen, "asked first in {first}");
        world.look();
        assert_eq!(world.said, 0, "nothing was lost");
    }
}

/// H1, scenario B. The other window's end happens and breaks off before it took
/// its draft. This one's delete fails then, for there is no vault any more.
/// Fails if `end_not_done` clears a draft this window did not write.
#[test]
fn a_delete_that_comes_too_late_leaves_the_draft_of_the_end_that_broke_off() {
    let mut world = one_level_in_the_vault();
    let chosen = world.owner.chosen;
    world.begin_end(A);
    world.begin_end(B);
    world.windows[B].place.remove();
    world.marker = false;
    world.ended = true;
    world.windows[A].seals.end_not_done();
    world.restart(A);
    world.restart(B);
    assert_eq!([A, B].map(|who| world.levels(who)), [chosen; 2]);
    world.look();
    assert_eq!(world.said, 0, "nothing was lost");
}

/// H1, scenario C. While the proof is awaited, somebody puts a draft there that
/// fits, has a higher number and says that nothing was restricted, or takes the
/// draft away, or spoils it (finding L1 of the review of `9e941716`). Fails if
/// `Beside::take_draft` believes the disk over what the window itself wrote, or
/// if that somebody was there is not said exactly once: for a draft that is gone
/// or spoiled if it only looks at the number (`Beside::stands`), for a forged one
/// if the right number of the vault is enough (`left_so`).
#[test]
fn a_draft_somebody_was_at_gives_nothing_and_is_said() {
    for harm in AT_THE_DRAFT {
        for ends in [A, B] {
            let case = format!("{harm:?}, ends in {ends}");
            let mut world = one_level_in_the_vault();
            let chosen = world.owner.chosen;
            world.begin_end(ends);
            assert!(world.harm_the_draft(harm), "{case}");
            assert!(world.finish_end(ends, true), "{case}");
            assert_eq!(world.levels(ends), chosen, "{case}");
            for _ in 0..3 {
                world.look();
            }
            assert_eq!(world.said, 1, "{case}");
            world.say_gone(other(ends));
            world.look();
            assert_eq!([A, B].map(|who| world.levels(who)), [chosen; 2], "{case}");
            assert_eq!(world.said, 1, "{case}: once over both windows");
            world.restart(ends);
            assert_eq!(world.levels(ends), chosen, "{case}, restarted");
        }
    }
}

/// Finding L3 of the review of `9e941716`. The vault has no register yet, and
/// the end the other window asked for does not happen: it puts the draft back as
/// it was, under a number of its own. Fails if that keeps the vault
/// (`Beside::is_there` by the number alone): nobody said a word.
#[test]
fn a_wrong_proof_in_the_other_window_does_not_keep_a_vault_without_a_register() {
    let mut world = World::new(true);
    world.click(A, 1, Level::Write);
    world.look();
    assert!(world.register().is_none());
    let chosen = world.owner.chosen;
    world.begin_end(A);
    world.begin_end(B);
    world.windows[B].seals.end_not_done();
    assert!(world.finish_end(A, true), "nobody said a word");
    world.look();
    world.say_gone(B);
    world.look();
    assert_eq!([A, B].map(|who| world.levels(who)), [chosen; 2]);
    assert_eq!(world.said, 0, "nothing was lost");
}

/// M1. A locked window knows level 3. The directory of the entries is renamed
/// away and a copy put in its place, the user lowers the level in the other
/// window, and then the first directory comes back: the very file this window
/// read. Fails if `Held::when_withheld` forgets then that it was overtaken
/// (`looked`), or does not ask the note of the last write (not `looked`).
#[test]
fn an_older_file_that_comes_back_is_not_the_last_word_again() {
    for looked in [true, false] {
        let mut world = World::new(true);
        world.settle(A);
        world.settle(B);
        world.click(A, 1, Level::Write);
        world.wipe_notes();
        world.look();
        world.lock(B);
        assert_eq!(world.levels(B)[0], Level::Write);
        let files = world.windows[A].place.clone();
        let older = files.file_of(LIMITS_NAME).expect("a register");
        world.click(A, 1, Level::Navigate);
        world.wipe_notes();
        let newest = files.file_of(LIMITS_NAME).expect("a register");
        if looked {
            assert_eq!(world.levels(B), [Level::Read; 3], "it changed");
            assert!(world.take_witness());
        }
        files.put_file_back(LIMITS_NAME, older);
        assert_eq!(world.levels(B), [Level::Read; 3], "looked: {looked}");
        if !looked {
            // What the note said once is not forgotten without it.
            assert!(world.take_witness());
            assert_eq!(world.levels(B), [Level::Read; 3]);
        }
        // Until the vault is opened, and the register read with its key.
        files.put_file_back(LIMITS_NAME, newest);
        assert_eq!(world.levels(B), [Level::Read; 3], "looked: {looked}");
        world.open(B);
        assert_eq!(world.levels(B), world.owner.chosen, "looked: {looked}");
    }
}

/// The vault has no register yet. While one window waits for its proof the user
/// raises a level in the other one, which takes the draft over to say so. Fails
/// if the end happens all the same (`Seals::limits_end_holds` without a look at
/// the draft): the later click was undone.
#[test]
fn a_word_in_the_other_window_keeps_a_vault_without_a_register() {
    let mut world = World::new(true);
    world.click(A, 1, Level::Write);
    world.look();
    world.windows[A].place.unlock();
    world.windows[B].place.unlock();
    world.look();
    assert!(world.register().is_none());
    world.begin_end(A);
    world.click(B, 1, Level::Run);
    assert!(!world.finish_end(A, true), "the vault stays");
    // The proof for the end locked it here.
    world.open(A);
    world.look();
    assert_eq!(world.said, 0, "nothing was lost");
    assert_eq!([A, B].map(|who| world.levels(who)[0]), [Level::Run; 2]);
}
