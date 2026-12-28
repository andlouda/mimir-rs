//! The user says that a missing vault is gone, after somebody wrote beside it,
//! after a run that broke off, and with two windows that know different things
//! (block R5e; review of `0e331409..e6c2b5b2`). And what a loss is counted
//! with, so that no window finds it twice.

use std::time::{SystemTime, UNIX_EPOCH};

use mimir_core::seal::HELD_KIND;
use mimir_core::store::Store;
use mimir_proto::control::Level;
use serde_json::json;

use crate::attacks::one_level_in_the_vault;
use crate::world::{Harm, World, A, B, NOTE, ON_MACHINE};

/// Medium 1. Level 1 stands in the sealed register alone, and this window has
/// read it. The vault is moved away, one note says that there was a later
/// write, and another that a vault ended with that one and left nothing. The
/// window is at the strictest by that, and the user says that the vault is
/// gone. Fails if the forged end is believed then, in this run or in the next,
/// or if that something was left out is not said exactly once.
#[test]
fn a_forged_end_with_a_forged_last_write_gives_nothing_at_the_click() {
    for locked in [false, true] {
        let mut world = one_level_in_the_vault();
        if locked {
            world.lock(A);
        }
        world.vanish();
        assert!(world.harm(Harm::EndForged));
        assert_eq!(world.levels(A), [Level::Read; 3], "it doubts its copy");
        world.look();
        assert_eq!(world.said, 0, "nothing is lost yet");
        world.say_gone(A);
        let chosen = world.owner.chosen;
        assert_eq!(chosen[0], Level::Read);
        assert_eq!(world.levels(A), chosen, "said, locked: {locked}");
        world.look();
        world.look();
        assert_eq!(world.said, 1, "locked: {locked}");
        world.say_gone(B);
        world.look();
        assert_eq!([A, B].map(|who| world.levels(who)), [chosen; 2]);
        assert_eq!(world.said, 1, "once over both windows");
        world.restart(A);
        assert_eq!(world.levels(A), chosen, "restarted, locked: {locked}");
    }
}

/// The honest side of it: this window was locked while the user raised a level
/// in the other one, and the other one deleted the vault. Nobody can tell that
/// from the forged end. Fails if the older copy is dropped without a word, or
/// if the user's next click does not settle it.
#[test]
fn an_overtaken_copy_goes_along_and_that_is_said() {
    let mut world = World::new(true);
    world.settle(A);
    world.settle(B);
    world.click(A, 1, Level::Write);
    world.look();
    world.lock(B);
    world.click(A, 1, Level::Run);
    world.look();
    world.end(A);
    world.look();
    world.say_gone(B);
    let older = [Level::Write, Level::Run, Level::Run];
    assert_eq!([A, B].map(|who| world.levels(who)), [older; 2]);
    world.look();
    world.look();
    assert_eq!(world.said, 1);
    is_settled_by_a_click(world);
}

/// The user raises pane 1 once more: that holds everywhere, for good, and
/// nothing more is said.
fn is_settled_by_a_click(mut world: World) {
    let said = world.said;
    world.click(A, 1, Level::Run);
    world.look();
    assert_eq!([A, B].map(|who| world.levels(who)), [[Level::Run; 3]; 2]);
    world.restart(A);
    world.restart(B);
    world.look();
    assert_eq!([A, B].map(|who| world.levels(who)), [[Level::Run; 3]; 2]);
    assert_eq!(world.said, said);
}

/// L4. The vault is deleted in one window and a level raised there, before the
/// other one looked even once. Its click cannot tell that from a forged end.
/// Fails if that undoes the raise without a word, or for good.
#[test]
fn a_raise_the_other_window_undoes_is_said_once() {
    let mut world = World::new(true);
    world.settle(A);
    world.settle(B);
    world.click(A, 1, Level::Write);
    world.look();
    world.end(A);
    world.click(A, 1, Level::Run);
    assert_eq!(world.levels(A), [Level::Run; 3]);
    world.say_gone(B);
    let older = [Level::Write, Level::Run, Level::Run];
    assert_eq!([A, B].map(|who| world.levels(who)), [older; 2]);
    world.look();
    world.look();
    assert_eq!(world.said, 1);
    is_settled_by_a_click(world);
}

/// L4 again, with the look of every minute between the end and the raise. No
/// client asks in the other window. Fails if that look does not see that
/// everything the window knows lies beside the vault: then the raise was undone
/// however long ago the vault ended.
#[test]
fn the_look_of_every_minute_sees_what_a_vault_left() {
    let mut world = World::new(true);
    world.settle(A);
    world.settle(B);
    world.click(A, 1, Level::Write);
    world.look();
    world.end(A);
    assert!(!world.windows[B].seals.take_limits_lost());
    world.click(A, 1, Level::Run);
    world.say_gone(B);
    world.look();
    assert_eq!([A, B].map(|who| world.levels(who)), [[Level::Run; 3]; 2]);
    assert_eq!(world.said, 0, "nothing was lost");
}

/// A vault whose register holds what is taken away on the machine as a whole,
/// and no session: both windows have read it.
fn all_off_in_the_vault() -> World {
    let mut world = World::new(true);
    world.settle(A);
    world.settle(B);
    for at in 0..ON_MACHINE.len() {
        world.switch(A, at, true);
    }
    world.look();
    assert_eq!([A, B].map(|who| world.off(who)), [[true; 2]; 2]);
    world
}

/// Medium 1, for what is about no session. Fails if a forged end gives a level
/// or the standing approvals back at the click or after it, or if that they
/// were left out is not said exactly once.
#[test]
fn a_forged_end_gives_nothing_back_on_the_machine() {
    for locked in [false, true] {
        let mut world = all_off_in_the_vault();
        if locked {
            world.lock(A);
        }
        world.vanish();
        assert!(world.harm(Harm::EndForged));
        world.look();
        world.say_gone(A);
        assert_eq!(world.off(A), [true; 2], "said, locked: {locked}");
        world.look();
        world.say_gone(B);
        world.look();
        assert_eq!([A, B].map(|who| world.off(who)), [[true; 2]; 2]);
        assert_eq!(world.said, 1, "locked: {locked}");
        world.restart(A);
        assert_eq!(world.off(A), [true; 2], "restarted, locked: {locked}");
    }
}

/// An ordinary end with two windows, and the approvals count again since. Fails
/// if the other window's click finds that what lies beside the vault restricts
/// less than it knew: each such click was a loss then.
#[test]
fn an_honest_end_keeps_what_was_given_back_on_the_machine() {
    let mut world = all_off_in_the_vault();
    world.end(A);
    world.look();
    world.switch(A, 1, false);
    assert_eq!(world.off(A), [true, false]);
    world.say_gone(B);
    world.look();
    assert_eq!([A, B].map(|who| world.off(who)), [[true, false]; 2]);
    assert_eq!(world.said, 0, "nothing was lost");
}

/// L4 for the machine: the other window did not look in between. Fails if its
/// copy is dropped or taken back without a word, or if the user's next click
/// does not settle it.
#[test]
fn what_the_other_window_takes_back_on_the_machine_is_said_once() {
    let mut world = all_off_in_the_vault();
    world.end(A);
    world.switch(A, 1, false);
    assert_eq!(world.off(A), [true, false]);
    world.say_gone(B);
    assert_eq!([A, B].map(|who| world.off(who)), [[true; 2]; 2]);
    world.look();
    world.look();
    assert_eq!(world.said, 1);
    world.switch(A, 1, false);
    world.look();
    assert_eq!([A, B].map(|who| world.off(who)), [[true, false]; 2]);
    assert_eq!(world.said, 1);
}

/// L1. Both windows have only read what lies beside the vault that ended. A
/// pair with the very number is put in its place that fits and says nothing.
/// Fails if it is taken for the one they read, or if that is not said once.
#[test]
fn another_pair_with_the_number_that_was_read_is_a_loss() {
    let mut world = World::new(false);
    world.end_of_a_vault();
    world.restart(A);
    world.restart(B);
    world.look();
    assert_eq!(world.levels(A), world.owner.chosen);
    let text = world.note(NOTE).unwrap();
    let number = text.split(' ').next().unwrap();
    let (_, of) = text.rsplit_once(" of=").expect("it says of which write");
    let [_, note] = world.beside();
    world.put_beside([None, note]);
    world.plant_note(NOTE, &format!("{number} - of={of}"));
    for who in [A, B] {
        assert_eq!(world.levels(who), [Level::Read; 3]);
    }
    for _ in 0..3 {
        world.look();
    }
    assert_eq!(world.said, 1);
    world.restart(A);
    assert_eq!(world.levels(A), [Level::Read; 3], "restarted");
}

/// L2. The note is damaged, and the number in it is the last there is. One
/// window writes the loss down, and the user raises a level there. Fails if the
/// other one, that had read the true number, takes what it finds for one more
/// loss: it was said twice, and the raise was gone.
#[test]
fn a_loss_with_a_used_up_count_is_said_once() {
    let mut world = World::new(false);
    world.end_of_a_vault();
    for _ in 0..4 {
        world.click(A, 2, Level::Navigate);
        world.click(A, 2, Level::Write);
    }
    world.wipe_notes();
    world.restart(A);
    world.restart(B);
    world.look();
    world.plant_note(NOTE, &format!("{} x", 1_u64 << 62));
    // Both see that number before one of them writes.
    for who in [A, B] {
        assert_eq!(world.levels(who), [Level::Read; 3]);
    }
    world.look();
    world.click(A, 1, Level::Write);
    for _ in 0..3 {
        world.look();
    }
    assert_eq!(world.said, 1);
    let raised = [Level::Write, Level::Read, Level::Read];
    assert_eq!([A, B].map(|who| world.levels(who)), [raised; 2]);
}

/// L2 again. The count began while the clock was a day ahead; then the clock is
/// put right, and the note is damaged. Fails if the count begins below what the
/// other window has read, which took that for one more loss.
#[test]
fn a_loss_after_the_clock_was_set_back_is_said_once() {
    let mut world = World::new(false);
    world.end_of_a_vault();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let later = u64::try_from(now.as_millis()).unwrap() + 24 * 60 * 60 * 1000;
    let ahead = Store::open_with_clock(world.directory.path(), move || later + 1000).unwrap();
    let put = |text: &str| {
        let note = json!({"kind": "limits", "entry": text});
        ahead.put(HELD_KIND, NOTE, &note).unwrap();
    };
    let [_, note] = world.beside();
    world.put_beside([None, note]);
    put(&format!("{later} - of=0"));
    world.restart(A);
    world.restart(B);
    world.look();
    assert_eq!(world.said, 0);
    put("nonsense");
    world.restart(A);
    for _ in 0..3 {
        world.look();
    }
    assert_eq!(world.said, 1);
    assert_eq!([A, B].map(|who| world.levels(who)), [[Level::Read; 3]; 2]);
}

/// L3. The vault went, and Mimir broke off before its marker did: the draft is
/// the only place that says what was restricted. The user says that the vault
/// is gone, and that click is refused, as the core does it where the marker
/// cannot go. Fails if the draft goes with it, whichever window was asked: the
/// next click found nothing.
#[test]
fn a_refused_click_leaves_the_draft_of_an_end_that_broke_off() {
    for refused in [A, B] {
        let mut world = World::new(true);
        world.settle(A);
        world.settle(B);
        world.click(A, 1, Level::Write);
        world.click(A, 2, Level::Write);
        world.look();
        // The other window has a copy that restricts something since raised.
        world.lock(B);
        world.click(A, 2, Level::Run);
        world.click(A, 1, Level::Navigate);
        world.look();
        world.begin_end(A);
        world.windows[A].place.remove();
        world.restart(A);
        assert_eq!(world.levels(A), [Level::Read; 3], "nobody said so");
        let window = &world.windows[refused];
        assert!(window.seals.note_end(&window.store));
        window.seals.end_not_done();
        world.say_gone(A);
        let chosen = world.owner.chosen;
        assert_eq!(world.levels(A), chosen, "refused in {refused}");
        assert!(!world.windows[A].seals.take_limits_lost());
        world.restart(A);
        assert_eq!(world.levels(A), chosen, "refused in {refused}, restarted");
    }
}

/// A window that never read the register was to delete the vault, and broke off
/// before the proof: its draft says the strictest. Then the vault goes, and the
/// user says so in a window that knows the last word. Fails if that window
/// takes the draft for what the vault left: a loss without one.
#[test]
fn a_draft_that_knew_nothing_takes_nothing_from_a_window_that_knows() {
    let mut world = World::new(true);
    world.settle(A);
    world.settle(B);
    world.click(A, 1, Level::Write);
    world.look();
    world.lock(A);
    world.restart(A);
    world.begin_end(A);
    world.restart(A);
    world.vanish();
    world.say_gone(B);
    let chosen = world.owner.chosen;
    assert_eq!(world.levels(B), chosen);
    assert!(!world.windows[B].seals.take_limits_lost());
    world.restart(B);
    assert_eq!(world.levels(B), chosen, "restarted");
}

/// This window is locked and sees that the file in the vault is another one.
/// The note of the last write was taken away before it looked, and then the
/// vault goes. Fails if it needs the note to remember what it saw: its older
/// copy was the last word again.
#[test]
fn a_changed_file_in_the_vault_is_enough_to_doubt_a_copy() {
    let mut world = World::new(true);
    world.settle(A);
    world.settle(B);
    world.click(A, 1, Level::Write);
    world.look();
    world.lock(B);
    world.click(A, 1, Level::Read);
    world.wipe_notes();
    assert!(world.take_witness());
    assert_eq!(world.levels(B), [Level::Read; 3], "locked, and it changed");
    world.vanish();
    assert_eq!(world.levels(B)[0], Level::Read);
    world.say_gone(B);
    assert_eq!(world.levels(B)[0], Level::Read, "said");
}

/// The same with a window nobody asks: it sees the changed file in the look of
/// every minute, before it is the older one again. Fails if a locked window
/// reads nothing there (`Seals::take_limits_lost`, which looks twice).
#[test]
fn a_locked_window_nobody_asks_sees_the_changed_file_as_well() {
    let mut world = World::new(true);
    world.settle(A);
    world.settle(B);
    world.click(A, 1, Level::Write);
    world.look();
    world.lock(B);
    world.click(A, 1, Level::Read);
    world.wipe_notes();
    assert!(world.take_witness());
    let _ = world.windows[B].seals.take_limits_lost();
    world.vanish();
    world.say_gone(B);
    assert_eq!(world.levels(B)[0], Level::Read);
}

/// A forged note says that the vault ended and left nothing, the register is
/// damaged while the window has the vault open, and then the vault goes. The
/// user says that it is gone. Fails if what a window could not read is nothing it knew of
/// (`Held::ever_read`): every session would be at its highest level.
#[test]
fn a_register_that_did_not_read_gives_nothing_back_once_the_vault_is_gone() {
    let mut world = one_level_in_the_vault();
    assert!(world.harm(Harm::EndForged));
    world.damage_register();
    assert_eq!(world.levels(A), [Level::Read; 3], "it does not read");
    world.vanish();
    world.say_gone(A);
    assert_eq!(world.levels(A), [Level::Read; 3]);
    world.restart(A);
    assert_eq!(world.levels(A), [Level::Read; 3], "restarted");
}
