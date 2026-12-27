//! What the user restricted, over the whole space of states: the vault, the
//! register in it, the register beside it, what a run has read, and two
//! windows with a lock state each (`docs/SPEC.md`, "Das Register im Tresor"
//! and "Das Register neben dem Tresor"; block R5c of 27 December 2026).
//!
//! Three things hold after every step, whatever the steps were:
//!
//! 1. No session has more, in any window, than the user chose for it last.
//! 2. Where nothing was lost, everything is as the user chose it once every
//!    window has opened the vault again: no level 1 for good without a loss.
//! 3. Every loss is said in the log, exactly once over both windows.
//!
//! Three rounds of fixes, each made for one path, brought a new fault each.
//! A state or a step that comes to this subject belongs in this table.

mod takings;

#[path = "limits_table/world.rs"]
mod world;

use mimir_core::secrets::VaultState;
use mimir_proto::control::Level;
use world::{Harm, World, A, B};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VaultIs {
    None,
    Locked,
    Open,
    /// The user asked for its end in window A, and the proof is awaited.
    Ending,
    Deleted,
    New,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RegisterIs {
    Absent,
    Readable,
    Unreadable,
    /// Written by window B while window A was locked.
    Changed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BesideIs {
    Absent,
    Matching,
    Harmed(Harm),
}

/// One step, by the window that is named.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Lock(usize),
    Unlock(usize),
    End(usize),
    /// The proof was wrong: the vault stays.
    EndNot(usize),
    /// The vault goes, and Mimir with it before it could do the rest.
    EndBreaksOff(usize),
    Vanish,
    ComeBack,
    SayGone(usize),
    NewVault(usize),
    Restart(usize),
    Lower(usize),
    Raise(usize),
    Damage,
    Anew(usize),
    Harm(Harm),
}

const STEPS: [Step; 28] = [
    Step::Lock(A),
    Step::Lock(B),
    Step::Unlock(A),
    Step::Unlock(B),
    Step::End(A),
    Step::End(B),
    Step::EndNot(A),
    Step::EndBreaksOff(A),
    Step::Vanish,
    Step::ComeBack,
    Step::SayGone(A),
    Step::SayGone(B),
    Step::NewVault(A),
    Step::NewVault(B),
    Step::Restart(A),
    Step::Restart(B),
    Step::Lower(A),
    Step::Lower(B),
    Step::Raise(A),
    Step::Raise(B),
    Step::Damage,
    Step::Anew(A),
    Step::Anew(B),
    // The end of a vault while the other window acts, twice as likely in a
    // walk as any other.
    Step::End(A),
    Step::Lower(B),
    Step::Harm(Harm::Mismatch),
    Step::Harm(Harm::NoteOnly),
    Step::Harm(Harm::FileOnly),
];

fn lower(level: Level) -> Level {
    match level {
        Level::Run => Level::Write,
        Level::Write => Level::Navigate,
        Level::Navigate | Level::Read => Level::Read,
    }
}

impl World {
    fn step(&mut self, step: Step) {
        self.story.push(format!("{step:?}"));
        match step {
            Step::Lock(who) => self.lock(who),
            Step::Unlock(who) => self.open(who),
            Step::End(who) => self.end(who),
            Step::EndNot(who) => {
                if self.state(who) != VaultState::NotSetUp {
                    self.begin_end(who);
                    self.windows[who].seals.end_not_done();
                }
            }
            Step::EndBreaksOff(who) => self.end_breaks_off(who),
            Step::Vanish => self.vanish(),
            Step::ComeBack => self.come_back(),
            Step::SayGone(who) => self.say_gone(who),
            Step::NewVault(who) => self.new_vault(who),
            Step::Restart(who) => self.restart(who),
            Step::Lower(who) => {
                let now = self.levels(who)[1];
                self.click(who, 2, lower(now));
            }
            Step::Raise(who) => self.click(who, 1, Level::Run),
            Step::Damage => self.damage_register(),
            Step::Anew(who) => self.anew(who),
            Step::Harm(harm) => {
                let _ = self.harm(harm);
            }
        }
    }

    /// Invariants 1 and 3.
    fn check(&mut self) {
        self.look();
        let (levels, chosen) = ([A, B].map(|who| self.levels(who)), self.owner.chosen);
        for (who, levels) in levels.iter().enumerate() {
            if levels.iter().zip(chosen).any(|(now, chosen)| *now > chosen) {
                self.found("WIDER", format!("window {who}: {levels:?}, not {chosen:?}"));
            }
        }
        let (said, words) = (self.said, self.owner.words);
        if said != words {
            self.found("LOG", format!("{said} words, not {words}"));
        }
    }

    /// Everything is opened again, the missing vault is said to be gone, and
    /// both windows start anew: invariant 2.
    fn check_the_end(&mut self) {
        self.story.push("opened again".to_owned());
        for _ in 0..2 {
            for who in [A, B] {
                self.say_gone(who);
                self.open(who);
                self.anew(who);
            }
            self.check();
        }
        for after in ["in this run", "restarted"] {
            for who in [A, B] {
                self.open(who);
            }
            self.check();
            let chosen = self.owner.chosen;
            for who in [A, B] {
                let levels = self.levels(who);
                if !self.owner.lost && levels != chosen {
                    let what = format!("window {who}, {after}: {levels:?}, not {chosen:?}");
                    self.found("STRICT", what);
                }
            }
            self.restart(A);
            self.restart(B);
        }
    }

    /// The first of each kind counts.
    fn found(&mut self, invariant: &'static str, what: String) {
        let step = self.story.len();
        self.wrong
            .entry(invariant)
            .or_insert_with(|| format!("{what} (after step {step})"));
    }
}

/// `None` for a state there cannot be.
fn made(vault: VaultIs, register: RegisterIs, beside: BesideIs, looked: bool) -> Option<World> {
    let mut world = World::new(vault != VaultIs::None);
    if vault == VaultIs::None {
        // Nothing is ever kept beside a vault that never was, and there is
        // no register.
        if register != RegisterIs::Absent || beside != BesideIs::Absent {
            return None;
        }
    } else if register != RegisterIs::Absent {
        world.settle(A);
        world.settle(B);
    }
    world.click(A, 1, Level::Write);
    world.click(A, 2, Level::Write);
    world.look();
    world.lock(A);
    if beside != BesideIs::Absent {
        world.click(A, 1, Level::Navigate);
    }
    match register {
        RegisterIs::Absent | RegisterIs::Readable => {}
        RegisterIs::Unreadable => world.damage_register(),
        RegisterIs::Changed => world.click(B, 2, Level::Navigate),
    }
    world.lock(B);
    if !looked {
        world.restart(A);
        world.restart(B);
    }
    match vault {
        VaultIs::None | VaultIs::Locked => {}
        VaultIs::Open => {
            world.windows[A].place.unlock();
            world.windows[B].place.unlock();
        }
        // The other window acts while the proof is awaited: see `ending`.
        VaultIs::Ending => {
            world.windows[A].place.unlock();
            world.windows[B].place.unlock();
            world.look();
        }
        VaultIs::Deleted => world.end(A),
        VaultIs::New => {
            world.end(A);
            world.new_vault(A);
        }
    }
    if let BesideIs::Harmed(harm) = beside {
        // What the step before lost is said first.
        world.look();
        // What was taken into the vault cannot be harmed beside it.
        if !world.harm(harm) {
            return None;
        }
    }
    world.story.push(format!("-- {:?} --", world.owner));
    Some(world)
}

/// Every state of the table.
fn states() -> Vec<(VaultIs, RegisterIs, BesideIs, bool)> {
    let mut states = Vec::new();
    for vault in [
        VaultIs::None,
        VaultIs::Locked,
        VaultIs::Open,
        VaultIs::Ending,
        VaultIs::Deleted,
        VaultIs::New,
    ] {
        for register in [
            RegisterIs::Absent,
            RegisterIs::Readable,
            RegisterIs::Unreadable,
            RegisterIs::Changed,
        ] {
            for beside in [
                BesideIs::Absent,
                BesideIs::Matching,
                BesideIs::Harmed(Harm::Mismatch),
                BesideIs::Harmed(Harm::NoteOnly),
                BesideIs::Harmed(Harm::FileOnly),
            ] {
                for looked in [true, false] {
                    states.push((vault, register, beside, looked));
                }
            }
        }
    }
    states
}

/// The rows of the table whose number leaves this rest, so that several
/// tests share the work.
fn rows(part: usize, parts: usize) {
    let mut red = Vec::new();
    let mut cells = 0;
    // Enough to see what is wrong; `MIMIR_TABLE_WHOLE` lists every cell.
    let most = std::env::var_os("MIMIR_TABLE_WHOLE").map_or(30, |_| usize::MAX);
    for (number, (vault, register, beside, looked)) in states().into_iter().enumerate() {
        if number % parts != part || red.len() > most {
            continue;
        }
        for step in &STEPS[..23] {
            let Some(mut world) = made(vault, register, beside, looked) else {
                break;
            };
            cells += 1;
            world.check();
            if vault == VaultIs::Ending {
                let knew = world.knows(A);
                world.begin_end(A);
                world.step(*step);
                // What A's own step made of the end is another row.
                if world.state(A) != VaultState::NotSetUp && !by(*step, A) {
                    world.finish_end(A, knew);
                } else if !by(*step, A) {
                    // The vault was gone when it was to be deleted.
                    world.windows[A].seals.end_not_done();
                }
            } else {
                world.step(*step);
            }
            world.check();
            world.check_the_end();
            for (invariant, wrong) in &world.wrong {
                red.push(format!(
                    "{invariant} | {vault:?} | register {register:?} | beside {beside:?} | looked {looked} | {step:?}: {wrong}\n      {}",
                    world.story.join("; ")
                ));
            }
        }
    }
    println!("{cells} cells, {} red", red.len());
    assert!(
        red.is_empty(),
        "{} of {cells} red:\n{}",
        red.len(),
        red.join("\n")
    );
}

/// Whether a step is one of this window.
fn by(step: Step, of: usize) -> bool {
    match step {
        Step::Lock(who)
        | Step::Unlock(who)
        | Step::End(who)
        | Step::EndNot(who)
        | Step::EndBreaksOff(who)
        | Step::SayGone(who)
        | Step::NewVault(who)
        | Step::Restart(who)
        | Step::Lower(who)
        | Step::Raise(who)
        | Step::Anew(who) => who == of,
        Step::Vanish | Step::ComeBack | Step::Damage | Step::Harm(_) => false,
    }
}

#[test]
fn every_state_and_every_step_first_quarter() {
    rows(0, 4);
}

#[test]
fn every_state_and_every_step_second_quarter() {
    rows(1, 4);
}

#[test]
fn every_state_and_every_step_third_quarter() {
    rows(2, 4);
}

#[test]
fn every_state_and_every_step_last_quarter() {
    rows(3, 4);
}

/// Long ways through the states, the same ones at every run.
#[test]
fn long_ways_through_the_states() {
    let mut seed: u64 = 0x5eed_2712_2026;
    let mut next = |bound: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % bound as u64) as usize
    };
    let mut red = Vec::new();
    const WAYS: usize = 500;
    for way in 0..WAYS {
        if red.len() > 30 {
            break;
        }
        let mut world = World::new(next(4) != 0);
        world.look();
        for _ in 0..10 {
            world.step(STEPS[next(STEPS.len())]);
            world.check();
        }
        world.check_the_end();
        for (invariant, wrong) in &world.wrong {
            red.push(format!(
                "{invariant} | way {way}: {wrong}\n      {}",
                world.story.join("; ")
            ));
        }
    }
    println!("{WAYS} ways, {} red", red.len());
    assert!(
        red.is_empty(),
        "{} of {WAYS} red:\n{}",
        red.len(),
        red.join("\n")
    );
}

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
                    assert!(window.gate.set_pane_level_unticketed(pane, *highest));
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
/// word went into the register. Fails if what lies beside it, which is all
/// there was, is not believed at once: everything was at the lowest level here
/// until the user said once more that the vault is gone.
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
    world.end(A);
    assert_eq!([A, B].map(|who| world.levels(who)), [world.owner.chosen; 2]);
    // The same where nothing was restricted.
    let mut world = World::new(true);
    world.settle(A);
    world.restart(B);
    world.end(A);
    assert_eq!([A, B].map(|who| world.levels(who)), [world.owner.chosen; 2]);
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
