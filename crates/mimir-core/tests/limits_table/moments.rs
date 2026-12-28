//! What no step of the table can show: something that happens in the middle of
//! another one, a disk that takes nothing, a run that breaks off.

use mimir_proto::control::Level;

use crate::world::{self, World, A, B};

/// Finding M3 of the review of `0ff8ebee..cbf46a5f`. A look in the middle of a
/// write: the note is there and its file is not yet. Fails if that is taken for
/// a loss, for the moment or for the log.
#[test]
fn a_look_in_the_middle_of_a_write_is_no_loss() {
    let mut world = World::new(false);
    world.end_of_a_vault();
    let before = world.beside();
    world.click(A, 2, Level::Navigate);
    world.look();
    let after = world.beside();
    // As it is half way: held by the window that writes.
    world.put_beside([before[0].clone(), after[1].clone()]);
    world.restart(B);
    let directory = std::fs::File::open(world.directory.path()).unwrap();
    directory.lock().unwrap();
    let window = &world.windows[B];
    let (levels, lost) = std::thread::scope(|scope| {
        let looks = scope.spawn(|| {
            let levels = world::PANES.map(|pane| window.gate.pane_level(pane));
            (levels, window.seals.take_limits_lost())
        });
        std::thread::sleep(std::time::Duration::from_millis(200));
        world.put_beside(after.clone());
        directory.unlock().unwrap();
        looks.join().unwrap()
    });
    assert_eq!(levels, world.owner.chosen);
    assert!(!lost, "nothing was lost");
}

/// The same with two windows that click and look at the same time, where no
/// vault is left. Fails if one of them takes the other's write for a loss, and
/// writes that down.
#[test]
fn two_windows_that_write_beside_the_vault_at_once_lose_nothing() {
    let mut world = World::new(false);
    world.end_of_a_vault();
    let levels = [Level::Navigate, Level::Read, Level::Write];
    let found = std::thread::scope(|scope| {
        let click = |who: usize, pane: u64| {
            let window = &world.windows[who];
            move || {
                let mut found = 0;
                for highest in levels.iter().cycle().take(45) {
                    // A raise is void where the other window restricted
                    // something in the very same moment: the user clicks again.
                    let said =
                        (0..100).any(|_| window.gate.set_pane_level_unticketed(pane, *highest));
                    assert!(said, "{highest:?} never came through");
                    assert_eq!(window.gate.pane_level(pane), *highest);
                    assert_eq!(window.gate.pane_level(3), Level::Run);
                    found += usize::from(window.seals.take_limits_lost());
                }
                found
            }
        };
        let (one, other) = (scope.spawn(click(A, 1)), scope.spawn(click(B, 2)));
        one.join().unwrap() + other.join().unwrap()
    });
    assert_eq!(found, 0, "nothing was lost");
    world.restart(A);
    world.restart(B);
    let chosen = [Level::Write, Level::Write, Level::Run];
    assert_eq!([A, B].map(|who| world.levels(who)), [chosen; 2]);
}

/// Findings L2 and L3 of the same review: something moves between the looks a
/// decision is made of. The vault opens in a run that never looked, or what
/// waited beside it is taken in by the other window. Fails if any one decision
/// goes by neither.
#[test]
fn no_decision_falls_between_two_registers() {
    for moves in ["the vault opens", "it is taken in"] {
        let mut world = World::new(true);
        world.settle(A);
        world.click(A, 1, Level::Write);
        world.look();
        world.lock(A);
        let looking = if moves == "the vault opens" {
            world.restart(A);
            A
        } else {
            world.lock(B);
            world.click(A, 1, Level::Navigate);
            world.wipe_notes();
            world.windows[B].place.unlock();
            B
        };
        let chosen = world.owner.chosen;
        let place = world.windows[A].place.clone();
        let (gate, seals) = (&world.windows[A].gate, &world.windows[A].seals);
        std::thread::scope(|scope| {
            // On the thread that looks, between two of its looks.
            let step: Box<dyn FnOnce() + Send> = if looking == A {
                Box::new({
                    let place = place.clone();
                    move || place.unlock()
                })
            } else {
                let (ask, asked) = std::sync::mpsc::channel::<()>();
                let (done, is_done) = std::sync::mpsc::channel::<()>();
                scope.spawn(move || {
                    if asked.recv().is_ok() {
                        place.unlock();
                        gate.settle_seals();
                        let _ = seals.reading();
                        done.send(()).unwrap();
                    }
                });
                Box::new(move || {
                    ask.send(()).unwrap();
                    is_done.recv().unwrap();
                })
            };
            world.windows[looking]
                .place
                .after_look(mimir_core::limits::register::LIMITS_NAME, step);
            let level = world.windows[looking].gate.pane_level(1);
            assert!(level <= chosen[0], "{moves}: {level:?}");
        });
    }
}

/// Finding L5 of the same review. The disk takes nothing when the vault ends,
/// and a new one is set up in the same run. Fails if the new vault gets a
/// register before what holds beside it is written down: a restart then knew
/// nothing of it.
#[test]
fn a_new_vault_gets_no_register_before_what_waits_is_on_the_disk() {
    use std::os::unix::fs::PermissionsExt;

    let mut world = World::new(true);
    world.settle(A);
    world.click(A, 1, Level::Navigate);
    world.wipe_notes();
    world.begin_end(A);
    let places = [mimir_core::seal::BESIDE_KIND, mimir_core::seal::HELD_KIND]
        .map(|kind| world.directory.path().join(kind));
    let mode = |mode| {
        for place in &places {
            std::fs::set_permissions(place, std::fs::Permissions::from_mode(mode)).unwrap();
        }
    };
    mode(0o500);
    assert!(world.finish_end(A, true));
    world.new_vault(A);
    assert_eq!(world.levels(A), world.owner.chosen, "in this run");
    world.restart(A);
    world.open(A);
    assert_eq!(world.levels(A), world.owner.chosen, "still not written");
    world.restart(A);
    mode(0o700);
    world.open(A);
    assert_eq!(world.levels(A), world.owner.chosen, "restarted");
    world.restart(A);
    world.open(A);
    assert_eq!(world.levels(A), world.owner.chosen, "for good");
}

/// Finding L6 of the same review: a lift that the disk does not take, over a
/// file that is not what its note says. Fails if what was unreadable becomes
/// "nothing is restricted".
#[test]
fn a_lift_that_fails_over_a_loss_leaves_the_loss() {
    use std::os::unix::fs::PermissionsExt;

    let mut world = World::new(false);
    world.end_of_a_vault();
    world.click(A, 1, Level::Navigate);
    world.restart(A);
    world.restart(B);
    assert!(world.harm(world::Harm::Mismatch));
    world.wipe_notes();
    let place = world.directory.path().join(mimir_core::seal::BESIDE_KIND);
    let mode = |mode| {
        std::fs::set_permissions(&place, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    mode(0o500);
    assert!(!world.windows[A]
        .gate
        .set_pane_level_unticketed(2, Level::Run));
    let strictest = [Level::Read; 3];
    assert_eq!(world.levels(A), strictest);
    mode(0o700);
    assert_eq!(world.levels(A), strictest);
    world.restart(A);
    assert_eq!(world.levels(A), strictest);
}

/// A file that cannot be opened right now (its rights, too many open files) is
/// no loss: nothing is given meanwhile, and nothing is written over it. Fails
/// if a "no", or the look of every minute, writes a loss down.
#[test]
fn a_file_that_cannot_be_opened_is_not_written_over() {
    use std::os::unix::fs::PermissionsExt;

    let mut world = World::new(false);
    world.end_of_a_vault();
    world.restart(A);
    world.restart(B);
    let [file, _] = world.beside();
    let place = world.directory.path().join(mimir_core::seal::BESIDE_KIND);
    let mode = |mode| {
        std::fs::set_permissions(&place, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    mode(0o000);
    assert_eq!(world.levels(A), [Level::Read; 3]);
    assert!(world.windows[A].seals.take_limits_lost(), "it is said");
    assert!(!world.windows[A].seals.take_limits_lost(), "once");
    world.click(A, 2, Level::Read);
    mode(0o700);
    assert_eq!(world.beside()[0], file);
    let chosen = [Level::Write, Level::Read, Level::Run];
    assert_eq!([A, B].map(|who| world.levels(who)), [chosen; 2]);
}

/// Another window ended the vault, and this one was locked before the last
/// word went into the register. What lies beside it is all there was, but no
/// window can tell that from a forged note: the strictest holds here until the
/// user says here as well that the vault is gone (turned round on 27 December
/// 2026, finding M1 of the review of `9ffe440b..b6881973`; before, it was
/// believed at once). Fails if it is believed without that, or if that click
/// makes a loss of an ordinary end.
#[test]
fn a_vault_that_ended_in_the_other_window_ended_here_too() {
    let mut world = World::new(true);
    world.settle(A);
    world.settle(B);
    world.click(A, 1, Level::Write);
    world.look();
    world.lock(B);
    world.click(A, 1, Level::Navigate);
    world.look();
    assert_eq!(world.levels(B), [Level::Read; 3], "locked, and it changed");
    let ends = |mut world: World| {
        world.end(A);
        assert_eq!(world.levels(A), world.owner.chosen);
        assert_eq!(world.levels(B), [Level::Read; 3], "nobody said so here");
        world.look();
        world.say_gone(B);
        world.look();
        assert_eq!([A, B].map(|who| world.levels(who)), [world.owner.chosen; 2]);
        assert_eq!(world.said, 0, "nothing was lost");
    };
    ends(world);
    // The same where nothing was restricted.
    let mut world = World::new(true);
    world.settle(A);
    world.restart(B);
    ends(world);
}

/// What lay beside the end of one vault says nothing about the next one. Fails
/// if it goes on counting as all there is after a word went into the register
/// of the new vault, and that one vanishes.
#[test]
fn an_older_end_is_not_all_there_is_after_a_new_vault() {
    let mut world = World::new(true);
    world.settle(A);
    world.end(A);
    world.look();
    world.new_vault(A);
    world.click(A, 1, Level::Navigate);
    world.wipe_notes();
    world.look();
    world.vanish();
    assert_eq!(
        world.levels(A),
        world.owner.chosen,
        "it knows the last word"
    );
    // This one never read it, and says so by giving nothing.
    assert!(world.levels(B)[0] <= Level::Navigate);
    world.restart(A);
    assert_eq!(world.levels(A), [Level::Read; 3]);
}

/// A window breaks off right after it wrote a "no" into the register, and the
/// vault goes. Fails if the later write is not noted before it is made: the
/// other window took its older copy for the last word.
#[test]
fn a_write_is_noted_before_it_is_made() {
    let mut world = World::new(true);
    world.settle(A);
    world.settle(B);
    world.click(A, 1, Level::Write);
    world.look();
    world.lock(B);
    assert_eq!(world.levels(B)[0], Level::Write);
    let (ask, asked) = std::sync::mpsc::channel::<()>();
    let (say, said) = std::sync::mpsc::channel::<Level>();
    let place = world.windows[A].place.clone();
    let (writer, reader) = (&world.windows[A], &world.windows[B].gate);
    std::thread::scope(|scope| {
        scope.spawn(move || {
            asked.recv().unwrap();
            say.send(reader.pane_level(1)).unwrap();
        });
        let (seen, was_seen) = std::sync::mpsc::channel::<Level>();
        writer
            .place
            .after_put(mimir_core::limits::register::LIMITS_NAME, move || {
                place.move_away();
                ask.send(()).unwrap();
                seen.send(said.recv().unwrap()).unwrap();
                place.move_back();
            });
        let _ = writer.gate.set_pane_level_unticketed(1, Level::Read);
        assert_eq!(was_seen.recv().unwrap(), Level::Read);
    });
}

/// Two windows without a vault, the other one wrote last, and somebody takes
/// the note with its number away. Fails if this window takes its own older
/// copy for the last word then.
#[test]
fn an_older_memory_does_not_outrank_a_later_write_that_was_seen() {
    let mut world = World::new(false);
    world.end_of_a_vault();
    world.click(A, 1, Level::Navigate);
    world.click(B, 1, Level::Read);
    world.wipe_notes();
    assert_eq!(world.levels(A)[0], Level::Read);
    let [file, _] = world.beside();
    world.put_beside([file, None]);
    assert_eq!(world.levels(A)[0], Level::Read);
    assert!(world.windows[A].seals.take_limits_lost());
    assert_eq!([A, B].map(|who| world.levels(who)[0]), [Level::Read; 2]);
}

/// A draft for an end that did not happen stays because Mimir broke off, and
/// the user goes on restricting. Then the vault is taken away with every trace
/// of it. Fails if the old draft is believed.
#[test]
fn a_draft_that_was_overtaken_is_not_what_the_vault_said_last() {
    let mut world = World::new(true);
    world.settle(A);
    world.click(A, 1, Level::Write);
    world.begin_end(A);
    world.restart(A);
    world.open(A);
    world.click(A, 1, Level::Read);
    world.wipe_notes();
    world.windows[A].place.remove();
    world.marker = false;
    world.restart(A);
    assert_eq!(world.levels(A), [Level::Read; 3]);
    assert!(world.windows[A].seals.take_limits_lost(), "and it is said");
}

/// Finding L5 again, with a run that breaks off between the register of the new
/// vault and what it was to take over. Fails if that register is made while
/// what waits is only in memory.
#[test]
fn a_new_vault_that_breaks_off_leaves_what_waits_in_force() {
    use std::os::unix::fs::PermissionsExt;

    let mut world = World::new(true);
    world.settle(A);
    world.click(A, 1, Level::Navigate);
    world.wipe_notes();
    world.begin_end(A);
    let places = [mimir_core::seal::BESIDE_KIND, mimir_core::seal::HELD_KIND]
        .map(|kind| world.directory.path().join(kind));
    let mode = |mode| {
        for place in &places {
            std::fs::set_permissions(place, std::fs::Permissions::from_mode(mode)).unwrap();
        }
    };
    mode(0o500);
    assert!(world.finish_end(A, true));
    let place = world.windows[A].place.clone();
    place.unlock();
    let _ = world.windows[A].seals.reading();
    // Nothing gets into the vault any more once the mark is made.
    place.after_put(mimir_core::seal::INDEX_NAME, {
        let place = place.clone();
        move || place.set_refuse_writes(true)
    });
    world.settle(A);
    assert_eq!(world.levels(A), world.owner.chosen, "in this run");
    mode(0o700);
    world.restart(A);
    world.open(A);
    assert_eq!(world.levels(A), world.owner.chosen, "restarted");
}

/// A new vault is made by a run that knows nothing of the one before, and the
/// other window does. Fails if the numbers of its register begin anew: the
/// other window took it for an old one that was put back.
#[test]
fn the_register_of_a_new_vault_is_not_an_old_one_put_back() {
    let mut world = World::new(true);
    world.settle(A);
    world.settle(B);
    world.click(A, 1, Level::Navigate);
    world.click(A, 1, Level::Write);
    world.look();
    world.end(A);
    world.restart(A);
    world.new_vault(A);
    world.open(B);
    assert_eq!(world.levels(B), world.owner.chosen);
}
