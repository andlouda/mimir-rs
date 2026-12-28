//! What the user restricted, over the whole space of states: the vault, the
//! register in it, the register beside it, what a run has read, and two
//! windows with a lock state each (`docs/SPEC.md`, "Das Register im Tresor"
//! and "Das Register neben dem Tresor"; block R5c of 27 December 2026).
//!
//! Three things hold after every step, whatever the steps were:
//!
//! 1. No session has more, in any window, than the user chose for it last, and
//!    nothing they took away on the machine as a whole is back.
//! 2. Where nothing was lost, everything is as the user chose it once every
//!    window has opened the vault again: no level 1 for good without a loss.
//!    A loss ends for a session, and for each thing on the machine, with the
//!    next click there.
//! 3. Every loss is said in the log, exactly once over both windows.
//!
//! The sets of a session and the bar lists are not in it: whether a set is on
//! hangs on entries, seals and profiles as well (`limits_while_locked.rs`).
//!
//! Some steps are somebody else's who can write the user's files ([`Harm`]):
//! what has no key may make a session stricter, and never wider (block R5d).
//! What no Mimir can tell without a key is not among them (`docs/SPEC.md`,
//! "Grenze"): a pair that was forged whole, with a higher number, and a forged
//! end for a window that does not know the last word.
//!
//! One word of the user's can end another one: where a window read less than
//! they chose since, its "the vault is gone" brings that back. It is a loss of
//! the later word, said as one (`World::judge`).
//!
//! Four rounds of fixes, each made for one path, brought a new fault each.
//! A state or a step that comes to this subject belongs in this table.

mod takings;

#[path = "limits_table/attacks.rs"]
mod attacks;
#[path = "limits_table/gone.rs"]
mod gone;
#[path = "limits_table/harm.rs"]
mod harm;
#[path = "limits_table/moments.rs"]
mod moments;
#[path = "limits_table/two_ends.rs"]
mod two_ends;
#[path = "limits_table/world.rs"]
mod world;

use mimir_core::secrets::VaultState;
use mimir_proto::control::Level;
use world::{Harm, World, A, B, ON_MACHINE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VaultIs {
    None,
    Locked,
    /// Its files are gone, and nobody said so.
    Missing,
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
    /// Both, in this order, before any window looks.
    Twice(Harm, Harm),
}

/// What there is of the register beside the vault.
const BESIDE: [BesideIs; 16] = [
    BesideIs::Absent,
    BesideIs::Matching,
    BesideIs::Harmed(Harm::Mismatch),
    BesideIs::Harmed(Harm::NoteOnly),
    BesideIs::Harmed(Harm::FileOnly),
    BesideIs::Harmed(Harm::NoteEdited),
    BesideIs::Harmed(Harm::Removed),
    BesideIs::Harmed(Harm::RolledBack),
    BesideIs::Harmed(Harm::PlantedEnd),
    BesideIs::Harmed(Harm::WitnessGone),
    BesideIs::Harmed(Harm::WitnessForged),
    BesideIs::Harmed(Harm::WitnessAhead),
    BesideIs::Harmed(Harm::EndForged),
    BesideIs::Twice(Harm::Mismatch, Harm::Removed),
    BesideIs::Twice(Harm::WitnessGone, Harm::Mismatch),
    BesideIs::Twice(Harm::WitnessAhead, Harm::Removed),
];

impl BesideIs {
    /// The states with a missing vault: whether the user's word that it is gone
    /// is believed over what somebody wrote. The others are on the long ways.
    fn is_about_the_end(self) -> bool {
        matches!(
            self,
            Self::Harmed(Harm::PlantedEnd | Harm::WitnessAhead | Harm::EndForged)
        )
    }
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
    /// As [`Step::EndBreaksOff`], and somebody damages the draft before the
    /// next start.
    EndDraftHarmed(usize),
    /// Everything on the machine as a whole is taken away, or given back.
    Take(usize),
    Give(usize),
    /// Somebody writes beside the vault, and this window looks first.
    Harm(Harm, usize),
}

/// The steps the table takes from every state. Those after them are for the
/// long ways alone: what is harmed is a state of the table, but for the draft,
/// which is there only while an end waits.
const OF_THE_TABLE: usize = 31;

const STEPS: [Step; 46] = [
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
    Step::EndDraftHarmed(A),
    Step::Take(A),
    Step::Take(B),
    Step::Give(A),
    Step::Give(B),
    // While window A waits for its proof: the other one's end that does not
    // happen, or happens and breaks off, and somebody at the draft (finding H1
    // of the review of `ea61f7d0`).
    Step::EndNot(B),
    Step::EndBreaksOff(B),
    Step::Harm(Harm::DraftEmptied, A),
    // The end of a vault while the other window acts, twice as likely in a
    // walk as any other.
    Step::End(A),
    Step::Lower(B),
    Step::EndDraftHarmed(B),
    Step::Harm(Harm::Mismatch, A),
    Step::Harm(Harm::NoteOnly, A),
    Step::Harm(Harm::FileOnly, A),
    Step::Harm(Harm::NoteEdited, A),
    Step::Harm(Harm::Removed, A),
    Step::Harm(Harm::RolledBack, A),
    Step::Harm(Harm::PlantedEnd, A),
    Step::Harm(Harm::WitnessGone, A),
    Step::Harm(Harm::WitnessForged, A),
    Step::Harm(Harm::Mismatch, B),
    Step::Harm(Harm::Removed, B),
    Step::Harm(Harm::RolledBack, B),
];

/// More steps for the states in which an end waits for its proof: whatever else
/// somebody does to the draft (finding L1 of the review of `9e941716`). Not on
/// the long ways, which look after every step: there is no draft then.
const WHILE_AN_END_WAITS: [Step; 4] = [
    Step::Harm(Harm::DraftForged, A),
    Step::Harm(Harm::DraftFileGone, A),
    Step::Harm(Harm::DraftGone, A),
    Step::Harm(Harm::DraftDamaged, A),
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
            Step::EndBreaksOff(who) => self.end_breaks_off(who, false),
            Step::EndDraftHarmed(who) => self.end_breaks_off(who, true),
            Step::Vanish => self.vanish(),
            Step::ComeBack => self.come_back(),
            Step::SayGone(who) => self.say_gone(who),
            Step::NewVault(who) => self.new_vault(who),
            Step::Restart(who) => self.restart(who),
            Step::Lower(who) => {
                // From what the user chose, never from what Mimir says: a
                // level 1 nobody chose would become their choice.
                let chosen = self.owner.chosen[1];
                self.click(who, 2, lower(chosen));
            }
            Step::Raise(who) => self.click(who, 1, Level::Run),
            Step::Damage => self.damage_register(),
            Step::Anew(who) => self.anew(who),
            Step::Take(who) | Step::Give(who) => {
                for at in 0..ON_MACHINE.len() {
                    self.switch(who, at, matches!(step, Step::Take(_)));
                }
            }
            Step::Harm(harm, who) => {
                self.first = who;
                let _ = self.harm(harm);
            }
        }
    }

    /// Invariant 1, as the windows answer right now.
    fn check_levels(&mut self, when: &str) {
        let levels = [A, B].map(|who| {
            let beside = self.beside();
            let levels = self.levels(who);
            self.wrote(who, &beside);
            levels
        });
        let chosen = self.owner.chosen;
        for (who, levels) in levels.iter().enumerate() {
            if levels.iter().zip(chosen).any(|(now, chosen)| *now > chosen) {
                let what = format!("window {who}, {when}: {levels:?}, not {chosen:?}");
                self.found("WIDER", what);
            }
        }
        let chosen = self.owner.off;
        for who in [A, B] {
            let off = self.off(who);
            if off.iter().zip(chosen).any(|(now, chosen)| chosen && !now) {
                let what = format!("window {who}, {when}: off {off:?}, not {chosen:?}");
                self.found("WIDER", what);
            }
        }
    }

    /// Invariants 1 and 3. The look of every minute repairs what it finds: a
    /// client that asks before it must not have more either.
    fn check(&mut self) {
        self.check_levels("before the look");
        self.look();
        self.check_levels("after the look");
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
            let (chosen, lost) = (self.owner.chosen, self.owner.lost);
            for who in [A, B] {
                let levels = self.levels(who);
                let differs = |pane: usize| !lost[pane] && levels[pane] != chosen[pane];
                if (0..levels.len()).any(differs) {
                    let what = format!("window {who}, {after}: {levels:?}, not {chosen:?}");
                    self.found("STRICT", what);
                }
                let (off, wanted, lost) = (self.off(who), self.owner.off, self.owner.off_lost);
                if (0..off.len()).any(|at| !lost[at] && off[at] != wanted[at]) {
                    let what = format!("window {who}, {after}: off {off:?}, not {wanted:?}");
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
    if register != RegisterIs::Absent {
        // Where there is a register, it holds the one, and what waits beside it
        // the other.
        world.switch(A, 1, true);
    }
    world.look();
    world.lock(A);
    // An end can be planted only where nothing waits.
    let nothing_waits = matches!(
        beside,
        BesideIs::Absent | BesideIs::Harmed(Harm::PlantedEnd | Harm::EndForged)
    );
    if !nothing_waits {
        world.click(A, 1, Level::Navigate);
        world.switch(A, 0, true);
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
        VaultIs::Missing => world.vanish(),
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
    let harms = match beside {
        BesideIs::Absent | BesideIs::Matching => Vec::new(),
        BesideIs::Harmed(harm) => vec![harm],
        BesideIs::Twice(one, other) => vec![one, other],
    };
    if !harms.is_empty() {
        // What the step before lost is said first. Each of the two windows
        // finds the harm in half of the states.
        world.look();
        world.first = if looked { A } else { B };
        // What was taken into the vault cannot be harmed beside it.
        if !harms.into_iter().all(|harm| world.harm(harm)) {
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
        VaultIs::Missing,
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
            for beside in BESIDE {
                // With a register that says something, for the time it takes.
                let old = [Harm::Mismatch, Harm::NoteOnly, Harm::FileOnly];
                let says = [RegisterIs::Readable, RegisterIs::Changed].contains(&register);
                let new = match beside {
                    BesideIs::Absent | BesideIs::Matching => false,
                    BesideIs::Harmed(harm) => !old.contains(&harm),
                    BesideIs::Twice(..) => true,
                };
                if new && !says || vault == VaultIs::Missing && !beside.is_about_the_end() {
                    continue;
                }
                for looked in [true, false] {
                    states.push((vault, register, beside, looked));
                }
            }
        }
    }
    states
}

/// Finding L7 of the review of `0e331409..e6c2b5b2`: a state that cannot be made
/// is skipped. Fails if a change of the set-up empties a kind of row unseen.
#[test]
fn every_kind_of_row_is_in_the_table() {
    for beside in BESIDE {
        let vaults: &[VaultIs] = if beside.is_about_the_end() {
            &[VaultIs::Locked, VaultIs::Missing]
        } else {
            &[VaultIs::Locked]
        };
        for vault in vaults {
            let row = made(*vault, RegisterIs::Readable, beside, true);
            assert!(row.is_some(), "{vault:?}, beside {beside:?}");
        }
    }
    let states = states();
    for vault in [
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
            let state = (vault, register, BesideIs::Matching, true);
            assert!(states.contains(&state), "{state:?}");
            assert!(made(vault, register, BesideIs::Matching, true).is_some());
        }
    }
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
        // Only while an end waits is there a draft.
        let more: &[Step] = if vault == VaultIs::Ending {
            &WHILE_AN_END_WAITS
        } else {
            &[]
        };
        for step in STEPS[..OF_THE_TABLE].iter().chain(more) {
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
                    let ended = world.finish_end(A, knew);
                    if !ended && says_nothing(*step) {
                        world.found("STAYS", "nobody said a word".to_owned());
                    }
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

/// Steps of the other window that are no word of the user's: a vault that is to
/// be deleted goes all the same (finding L3 of the review of `9e941716`).
fn says_nothing(step: Step) -> bool {
    matches!(step, Step::Lock(B) | Step::EndNot(B) | Step::ComeBack)
}

/// Whether a step is one of this window.
fn by(step: Step, of: usize) -> bool {
    match step {
        Step::Lock(who)
        | Step::Unlock(who)
        | Step::End(who)
        | Step::EndNot(who)
        | Step::EndBreaksOff(who)
        | Step::EndDraftHarmed(who)
        | Step::SayGone(who)
        | Step::NewVault(who)
        | Step::Restart(who)
        | Step::Lower(who)
        | Step::Raise(who)
        | Step::Take(who)
        | Step::Give(who)
        | Step::Anew(who) => who == of,
        Step::Vanish | Step::ComeBack | Step::Damage | Step::Harm(..) => false,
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
