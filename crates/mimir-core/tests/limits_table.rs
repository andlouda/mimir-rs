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

#[path = "limits_table/moments.rs"]
mod moments;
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
