//! What a preset would change: the comparison of a preset with what holds,
//! which the page shows before anything is applied, and which says later
//! whether the chosen preset is still what holds.

use mimir_proto::control::{Level, Levels};
use mimir_proto::{RecordLevel, VaultAutoLock};

use super::{Developer, Preset, Standing};
use crate::access::DeveloperMode;

/// Whether something can be opened right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gives {
    Possible,
    /// There is a vault and it has to be opened first.
    VaultLocked,
    /// The register of restrictions or the seals do not read.
    Unreadable,
}

/// Whether the entry of the checking hook in the settings of Claude Code on
/// this machine fits "asks at dangers".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookEntry {
    Fits,
    /// It was set up with a bar list. While Mimir runs the core asks all the
    /// same; without Mimir the entry decides alone.
    OnlyBars,
    NotSetUp,
    /// The settings file does not read.
    NotKnown,
}

/// What holds on this machine, as the core says it.
///
/// `None` stands for "cannot be said" and never for "nothing": such a thing
/// is restricted where the preset wants it restricted, and opens only with
/// the user's yes where it wants it open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Posture {
    /// The levels that are on: switched on in this run and not off for the
    /// machine. Without the switch of access itself, which no preset has.
    pub levels: Option<Levels>,
    /// What the register says; not what a locked vault leaves of it.
    pub standing: Option<Standing>,
    /// The switches as they stand, also while a locked vault keeps the mode
    /// from counting: opened, it would count again.
    pub developer: Option<DeveloperMode>,
    /// The checking hook of this machine asks at dangers, as the core has it.
    pub hook_asks: bool,
    pub hook_entry: HookEntry,
    pub record: RecordLevel,
    /// The time the user chose, also where a stricter one holds for now;
    /// `None` without a vault.
    pub vault_lock: Option<VaultAutoLock>,
    pub gives: Gives,
}

/// One line of the comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Item {
    Level(Level),
    Standing,
    Developer,
    DeveloperSsh,
    DeveloperEndsAtStart,
    Hook,
    Record,
    VaultLock,
}

/// What a line says holds, or is wanted. The words are the window's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Says {
    /// A level or the developer mode.
    On,
    Off,
    /// The standing approvals.
    Counts,
    Held,
    /// The checking hook.
    AsksAtDangers,
    OnlyBars,
    AsksButEntryOnlyBars,
    NotSetUp,
    Record(RecordLevel),
    /// "At least" what was done.
    RecordOn,
    Locks(VaultAutoLock),
    /// "At most" after this.
    LocksWithin(VaultAutoLock),
    NoVault,
    /// The preset leaves it as it is.
    Untouched,
    NotKnown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Change {
    Same,
    /// Holds with the click.
    Stricter,
    /// Asks the user first.
    Opens,
    /// The preset wants it, and only the user can do it on its own page.
    ByHand,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    pub item: Item,
    pub now: Says,
    pub wanted: Says,
    pub change: Change,
}

/// Something a preset takes away. It never opens anything, whatever holds at
/// the moment it is carried out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Narrowing {
    /// Off for this machine: in this run, in every other window, and after
    /// the next start.
    LevelOff(Level),
    StandingHeld,
    DeveloperSshOff,
    DeveloperOff,
    DeveloperEndsAtStart,
    HookAsks,
    /// Off becomes "what was done"; more than that stays.
    RecordOn,
    /// A longer time becomes this one; a shorter one stays.
    VaultLocksWithin(VaultAutoLock),
}

/// Something a preset opens: only after the user's yes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Opening {
    StandingCounts,
    DeveloperOn,
    DeveloperSshOn,
    LevelOn(Level),
}

impl Opening {
    /// What takes it back.
    pub fn undone_by(self) -> Narrowing {
        match self {
            Opening::StandingCounts => Narrowing::StandingHeld,
            Opening::DeveloperOn => Narrowing::DeveloperOff,
            Opening::DeveloperSshOn => Narrowing::DeveloperSshOff,
            Opening::LevelOn(level) => Narrowing::LevelOff(level),
        }
    }
}

/// What applying a preset would do as things stand. Two plans are the same if
/// the user would see the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    rows: Vec<Row>,
    takes: Vec<Narrowing>,
    opens: Vec<Opening>,
    gives: Gives,
}

/// How what holds differs from the chosen preset.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Deviation {
    /// More is open than the preset says.
    pub looser: Vec<Item>,
    /// Less is open than the preset says: the user took it away, or it went
    /// off with a start and waits for a yes.
    pub stricter: Vec<Item>,
    /// Missing, and to be done by hand.
    pub by_hand: Vec<Item>,
}

impl Deviation {
    /// Whether the active preset is modified. What only the user can set up
    /// by hand is said beside it and is no modification: no click on the
    /// preset would change it.
    pub fn is_modified(&self) -> bool {
        !self.looser.is_empty() || !self.stricter.is_empty()
    }
}

/// The place of a time among the choices, the shortest first.
fn rank(time: VaultAutoLock) -> usize {
    let place = VaultAutoLock::ALL.iter().position(|choice| *choice == time);
    place.unwrap_or(VaultAutoLock::ALL.len())
}

fn on_or_off(on: Option<bool>) -> Says {
    match on {
        Some(true) => Says::On,
        Some(false) => Says::Off,
        None => Says::NotKnown,
    }
}

/// How a switch changes that gives something where it is on.
fn switched(now: Option<bool>, wanted: bool) -> Change {
    match (now, wanted) {
        (Some(now), wanted) if now == wanted => Change::Same,
        (_, true) => Change::Opens,
        (_, false) => Change::Stricter,
    }
}

impl Preset {
    /// What applying this preset would do as things stand.
    pub fn plan(&self, now: &Posture) -> Plan {
        let mut plan = Plan {
            rows: Vec::new(),
            takes: Vec::new(),
            opens: Vec::new(),
            gives: now.gives,
        };
        // In the order they are carried out: what is only in the memory of
        // the run comes last, so that it never opens before the rest holds.
        self.plan_standing(now, &mut plan);
        self.plan_developer(now, &mut plan);
        self.plan_levels(now, &mut plan);
        self.plan_bounds(now, &mut plan);
        plan.rows.sort_by_key(|row| row.item);
        plan
    }

    fn plan_levels(&self, now: &Posture, plan: &mut Plan) {
        for level in Level::ALL {
            let is_on = now.levels.map(|levels| levels.allows(level));
            let wanted = self.levels.allows(level);
            let change = switched(is_on, wanted);
            plan.row(
                Item::Level(level),
                on_or_off(is_on),
                on_or_off(Some(wanted)),
                change,
            );
            // Said also where it is off here already: it may be off only for
            // this run, and on in another window.
            if !wanted {
                plan.takes.push(Narrowing::LevelOff(level));
            } else if change == Change::Opens {
                plan.opens.push(Opening::LevelOn(level));
            }
        }
    }

    fn plan_standing(&self, now: &Posture, plan: &mut Plan) {
        let says = |standing: Option<Standing>| match standing {
            Some(Standing::Counts) => Says::Counts,
            Some(Standing::Held) => Says::Held,
            None => Says::NotKnown,
        };
        let counts = now.standing.map(|standing| standing == Standing::Counts);
        let change = switched(counts, self.standing == Standing::Counts);
        plan.row(
            Item::Standing,
            says(now.standing),
            says(Some(self.standing)),
            change,
        );
        match change {
            Change::Stricter => plan.takes.push(Narrowing::StandingHeld),
            Change::Opens => plan.opens.push(Opening::StandingCounts),
            Change::Same | Change::ByHand => {}
        }
    }

    fn plan_developer(&self, now: &Posture, plan: &mut Plan) {
        let mode = now.developer;
        let is_on = mode.map(|mode| mode.on);
        let change = switched(is_on, self.developer.is_on());
        plan.row(
            Item::Developer,
            on_or_off(is_on),
            on_or_off(Some(self.developer.is_on())),
            change,
        );
        match change {
            Change::Stricter => plan.takes.push(Narrowing::DeveloperOff),
            Change::Opens => plan.opens.push(Opening::DeveloperOn),
            Change::Same | Change::ByHand => {}
        }

        let wants_ssh = self.developer == Developer::WithSsh;
        let ssh = mode.map(DeveloperMode::ssh_free);
        let change = switched(ssh, wants_ssh);
        plan.row(
            Item::DeveloperSsh,
            on_or_off(ssh),
            on_or_off(Some(wants_ssh)),
            change,
        );
        if change == Change::Opens {
            plan.opens.push(Opening::DeveloperSshOn);
        }

        // Every preset has the mode end at the next start.
        let ends = mode.map(|mode| mode.off_at_start);
        let matters = mode.is_none_or(|mode| mode.on && !mode.off_at_start);
        let change = if matters {
            Change::Stricter
        } else {
            Change::Same
        };
        plan.row(
            Item::DeveloperEndsAtStart,
            on_or_off(ends),
            Says::On,
            change,
        );

        // Both switches can be left the looser way under a mode that is off.
        // They give nothing there, so the page shows no difference. But they
        // would come along with the mode, so they go all the same.
        if !wants_ssh && mode.is_none_or(|mode| mode.ssh) {
            plan.takes.push(Narrowing::DeveloperSshOff);
        }
        if ends != Some(true) {
            plan.takes.push(Narrowing::DeveloperEndsAtStart);
        }
    }

    /// The three things a preset only bounds.
    fn plan_bounds(&self, now: &Posture, plan: &mut Plan) {
        let (hook, fits) = match (now.hook_asks, now.hook_entry) {
            (_, HookEntry::NotSetUp) => (Says::NotSetUp, false),
            (_, HookEntry::NotKnown) => (Says::NotKnown, false),
            (false, _) => (Says::OnlyBars, false),
            (true, HookEntry::OnlyBars) => (Says::AsksButEntryOnlyBars, false),
            (true, HookEntry::Fits) => (Says::AsksAtDangers, true),
        };
        let change = if !self.hook_asks || fits {
            Change::Same
        } else if !now.hook_asks {
            plan.takes.push(Narrowing::HookAsks);
            Change::Stricter
        } else {
            Change::ByHand
        };
        let wanted = if self.hook_asks {
            Says::AsksAtDangers
        } else {
            Says::Untouched
        };
        plan.row(Item::Hook, hook, wanted, change);

        let change = if self.record_on && now.record == RecordLevel::Off {
            plan.takes.push(Narrowing::RecordOn);
            Change::Stricter
        } else {
            Change::Same
        };
        let wanted = if self.record_on {
            Says::RecordOn
        } else {
            Says::Untouched
        };
        plan.row(Item::Record, Says::Record(now.record), wanted, change);

        let most = self.vault_locks_within;
        let (says, change) = match now.vault_lock {
            None => (Says::NoVault, Change::ByHand),
            Some(time) if rank(time) > rank(most) => {
                plan.takes.push(Narrowing::VaultLocksWithin(most));
                (Says::Locks(time), Change::Stricter)
            }
            Some(time) => (Says::Locks(time), Change::Same),
        };
        plan.row(Item::VaultLock, says, Says::LocksWithin(most), change);
    }
}

impl Plan {
    fn row(&mut self, item: Item, now: Says, wanted: Says, change: Change) {
        self.rows.push(Row {
            item,
            now,
            wanted,
            change,
        });
    }

    /// Every line, in the order of the page.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// What is taken away with the click.
    pub fn takes(&self) -> &[Narrowing] {
        &self.takes
    }

    /// What asks the user first, in the order it is carried out.
    pub fn opens(&self) -> &[Opening] {
        &self.opens
    }

    pub fn gives(&self) -> Gives {
        self.gives
    }

    /// Whether something the preset restricts is not restricted yet. A level
    /// is asked by its line: it is told to be off in any case.
    pub(super) fn has_more_to_take(&self) -> bool {
        let of_a_level = |what: &Narrowing| matches!(what, Narrowing::LevelOff(_));
        self.takes.iter().any(|what| !of_a_level(what))
            || self.rows.iter().any(|row| row.change == Change::Stricter)
    }

    /// How what holds differs from the preset.
    pub fn deviation(&self) -> Deviation {
        let of = |wanted: Change| {
            let rows = self.rows.iter().filter(|row| row.change == wanted);
            rows.map(|row| row.item).collect()
        };
        Deviation {
            looser: of(Change::Stricter),
            stricter: of(Change::Opens),
            by_hand: of(Change::ByHand),
        }
    }
}

/// What holds and a preset of the user's cannot say, because it would open
/// something a preset must not open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LeftOut {
    /// The developer mode stays on over a start; in a preset it ends.
    DeveloperStays,
    /// The checking hook only bars; the preset leaves it as it is.
    HookOnlyBars,
    /// The record is off; the preset leaves it as it is.
    RecordOff,
    /// The record has the prompts; the preset asks for "what was done".
    RecordPrompts,
}

/// "Save current as …": the preset, and what of the present it leaves out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub preset: Preset,
    pub left_out: Vec<LeftOut>,
}

impl Posture {
    /// The preset that says what holds now. `None` while a part of it cannot
    /// be said: nothing is guessed into a preset.
    pub fn as_preset(&self) -> Option<Saved> {
        let (levels, standing, mode) = (self.levels?, self.standing?, self.developer?);
        let developer = match (mode.on, mode.ssh) {
            (false, _) => Developer::Off,
            (true, false) => Developer::On,
            (true, true) => Developer::WithSsh,
        };
        let left_out = [
            (mode.on && !mode.off_at_start, LeftOut::DeveloperStays),
            (!self.hook_asks, LeftOut::HookOnlyBars),
            (self.record == RecordLevel::Off, LeftOut::RecordOff),
            (self.record == RecordLevel::Prompts, LeftOut::RecordPrompts),
        ];
        Some(Saved {
            preset: Preset {
                levels,
                standing,
                developer,
                hook_asks: self.hook_asks,
                record_on: self.record != RecordLevel::Off,
                // Without a vault there is no time to keep: the longest
                // bounds nothing.
                vault_locks_within: self
                    .vault_lock
                    .unwrap_or(VaultAutoLock::OnlyScreenLockAndSuspend),
            },
            left_out: left_out
                .into_iter()
                .filter_map(|(is_so, what)| is_so.then_some(what))
                .collect(),
        })
    }
}
