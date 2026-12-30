//! What the user took away on this machine as a whole, and in no session
//! (`docs/SPEC.md`, "Der ganze Rechner im Register"): a level switched off by
//! hand, and the standing approvals, which rest while they are held.
//!
//! Five items, each with a word of its own that takes it and one that gives it
//! back. A register that never heard of them is one from before, and nothing
//! was taken. After a loss each is taken until the user gives it back, except
//! level 1: that is the strictest there is everywhere in the register.
//!
//! # The count
//!
//! Each item counts how often it was taken, and the count never goes back. A
//! window that switched a level on notes it, and finds another one where the
//! level was taken and given back since. States that come together add their
//! counts ([`Machine::as_well`]), and so does a reading of several registers
//! ([`MachineInForce::narrowed`]): what moves from one to the other changes
//! nothing in the sum, and where a state is counted twice for a moment the sum
//! is higher, which ends what was switched on and never lets it go on.

use std::collections::BTreeSet;

use mimir_proto::control::{Level, Levels};
use serde::{Deserialize, Serialize};

use super::writes::{MOST_BELIEVED, MOST_WRITES};
use super::{Give, Limits, Note, Take};

/// One thing the user can take away for the whole machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MachineItem {
    /// This level of the control interface is not switched off by hand.
    Level(Level),
    /// What the user allowed for good counts: rules, sets, simple commands
    /// without a question, and what is allowed for a pane.
    Standing,
}

impl MachineItem {
    /// In the order of [`MachineInForce::taken`].
    pub const ALL: [MachineItem; 5] = [
        MachineItem::Level(Level::Read),
        MachineItem::Level(Level::Navigate),
        MachineItem::Level(Level::Write),
        MachineItem::Level(Level::Run),
        MachineItem::Standing,
    ];

    /// Its place in [`MachineItem::ALL`].
    pub fn at(self) -> usize {
        match self {
            MachineItem::Level(Level::Read) => 0,
            MachineItem::Level(Level::Navigate) => 1,
            MachineItem::Level(Level::Write) => 2,
            MachineItem::Level(Level::Run) => 3,
            MachineItem::Standing => 4,
        }
    }

    /// The word that takes it away.
    pub fn take(self) -> Take {
        match self {
            MachineItem::Level(level) => Take::MachineLevelOff(level),
            MachineItem::Standing => Take::StandingHeld,
        }
    }

    /// The word that gives it back.
    pub fn give(self) -> Give {
        match self {
            MachineItem::Level(level) => Give::MachineLevel(level),
            MachineItem::Standing => Give::StandingCounts,
        }
    }
}

/// Whether what the user allowed for good counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    /// All of it is kept and allows nothing.
    Held,
    Counts,
}

/// What is kept of one item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Kept {
    /// `None`: the user never said a word about it. `Some(false)` only after a
    /// loss: they gave it back since.
    taken: Option<bool>,
    /// How often it was taken.
    takings: u64,
}

/// All of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Machine {
    items: [Kept; 5],
}

/// A count and more of it; it stops at a bound nobody reaches by clicks, so
/// that a register always reads back.
fn more(takings: u64, by: u64) -> u64 {
    takings.saturating_add(by).min(MOST_WRITES)
}

impl Machine {
    fn is_taken(&self, item: MachineItem, rebuilt: bool) -> bool {
        let unknown = rebuilt && item != MachineItem::Level(Level::Read);
        self.items[item.at()].taken.unwrap_or(unknown)
    }

    pub(super) fn take(&mut self, item: MachineItem) {
        let kept = &mut self.items[item.at()];
        if kept.taken != Some(true) {
            kept.taken = Some(true);
            kept.takings = more(kept.takings, 1);
        }
    }

    pub(super) fn give(&mut self, item: MachineItem, rebuilt: bool) {
        if self.is_taken(item, rebuilt) {
            self.items[item.at()].taken = rebuilt.then_some(false);
        }
    }

    /// What either of two states took is taken. `rebuilt`: each of them was
    /// lost and made anew.
    pub(super) fn as_well(&self, other: &Self, rebuilt: (bool, bool)) -> Self {
        let mut both = Self::default();
        for item in MachineItem::ALL {
            let (ours, theirs) = (self.items[item.at()], other.items[item.at()]);
            let was = self.is_taken(item, rebuilt.0);
            let taken = was || other.is_taken(item, rebuilt.1);
            // One that is taken by this is a taking, also where the other state
            // lost its count.
            let by = theirs.takings.max(u64::from(taken && !was));
            both.items[item.at()] = Kept {
                taken: if taken {
                    Some(true)
                } else {
                    (rebuilt.0 || rebuilt.1).then_some(false)
                },
                takings: more(ours.takings, by),
            };
        }
        both
    }

    /// Whether the user took anything that they did not give back.
    pub(super) fn takes_something(&self) -> bool {
        self.items.iter().any(|kept| kept.taken == Some(true))
    }

    /// Whether they ever took anything.
    pub(super) fn has_counted(&self) -> bool {
        self.items.iter().any(|kept| kept.takings > 0)
    }

    /// Whether everything the other state takes is taken here.
    pub(super) fn takes_no_less_than(&self, other: &Self, rebuilt: (bool, bool)) -> bool {
        MachineItem::ALL
            .into_iter()
            .all(|item| self.is_taken(item, rebuilt.0) || !other.is_taken(item, rebuilt.1))
    }

    /// What this run took itself, with every count that takes nothing, and the
    /// rest: nothing vouches for that, so it holds where it is.
    pub(super) fn parted(&self, clicked: &BTreeSet<MachineItem>) -> (Self, Self) {
        let (mut mine, mut others) = (Self::default(), Self::default());
        for item in MachineItem::ALL {
            let kept = self.items[item.at()];
            let goes = clicked.contains(&item) || kept.taken != Some(true);
            let part = if goes { &mut mine } else { &mut others };
            part.items[item.at()] = kept;
        }
        (mine, others)
    }

    /// Every count begins no lower than here.
    pub(super) fn counting_from(mut self, begins: u64) -> Self {
        for kept in &mut self.items {
            kept.takings = kept.takings.max(begins).min(MOST_BELIEVED);
        }
        self
    }

    /// Whether no count is higher than a file without a key is believed.
    pub(super) fn is_believed(&self) -> bool {
        self.items.iter().all(|kept| kept.takings <= MOST_BELIEVED)
    }

    /// With counts that are believed where nothing vouches for them.
    pub(super) fn believed(mut self) -> Self {
        for kept in &mut self.items {
            kept.takings = kept.takings.min(MOST_BELIEVED);
        }
        self
    }

    pub(super) fn as_written(&self) -> Vec<ItemOnDisk> {
        MachineItem::ALL
            .into_iter()
            .map(|item| (item, self.items[item.at()]))
            .filter(|(_, kept)| *kept != Kept::default())
            .map(|(item, kept)| ItemOnDisk {
                level: match item {
                    MachineItem::Level(level) => Some(level.number()),
                    MachineItem::Standing => None,
                },
                taken: kept.taken,
                takings: kept.takings,
            })
            .collect()
    }

    /// `None` for anything Mimir did not write: an item it does not know, one
    /// that is there twice, a count nobody reaches.
    pub(super) fn read(written: Vec<ItemOnDisk>) -> Option<Self> {
        let mut machine = Self::default();
        let mut seen = BTreeSet::new();
        for one in written {
            let item = match one.level {
                Some(number) => MachineItem::Level(
                    Level::ALL
                        .into_iter()
                        .find(|level| level.number() == number)?,
                ),
                None => MachineItem::Standing,
            };
            if !seen.insert(item) || one.takings > MOST_WRITES {
                return None;
            }
            machine.items[item.at()] = Kept {
                taken: one.taken,
                takings: one.takings,
            };
        }
        Some(machine)
    }
}

/// One item as it is written.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ItemOnDisk {
    /// Absent: the standing approvals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    level: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    taken: Option<bool>,
    takings: u64,
}

/// What holds of it at one moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MachineInForce {
    /// The levels nobody switched off by hand. Whether one is switched on is
    /// the gate's to say: the register never switches a level on.
    pub levels: Levels,
    pub standing: Standing,
    /// How often each item was taken, in the order of [`MachineItem::ALL`].
    pub taken: [u64; 5],
}

impl MachineInForce {
    /// By this state alone; `None` is one that cannot be read: the strictest.
    pub(crate) fn of(limits: Option<&Limits>) -> Self {
        Self {
            levels: machine_levels(limits, &[]),
            standing: standing(limits, &[]),
            taken: MachineItem::ALL
                .map(|item| limits.map_or(0, |limits| machine_taken(limits, item))),
        }
    }

    /// The stricter of this and another state.
    pub(crate) fn narrowed(self, limits: &Limits) -> Self {
        let other = Self::of(Some(limits));
        let mut taken = self.taken;
        for (count, theirs) in taken.iter_mut().zip(other.taken) {
            *count = count.saturating_add(theirs);
        }
        Self {
            levels: Levels {
                read: self.levels.read && other.levels.read,
                navigate: self.levels.navigate && other.levels.navigate,
                write: self.levels.write && other.levels.write,
                run: self.levels.run && other.levels.run,
            },
            standing: self.standing.min(other.standing),
            taken,
        }
    }

    /// Whether this item is taken.
    pub fn is_taken(&self, item: MachineItem) -> bool {
        match item {
            MachineItem::Level(level) => !self.levels.allows(level),
            MachineItem::Standing => self.standing == Standing::Held,
        }
    }
}

/// Whether an item is taken by this state and these notes. A note that says
/// neither what it is about nor what it restricts takes all there is.
fn is_taken(limits: Option<&Limits>, notes: &[Note], item: MachineItem) -> bool {
    let strictest = item != MachineItem::Level(Level::Read);
    let Some(limits) = limits else {
        return strictest;
    };
    limits.machine.is_taken(item, limits.rebuilt)
        || (strictest && notes.contains(&Note::Unreadable))
}

/// The levels the user did not switch off by hand. `limits` is `None` where the
/// state cannot be read: level 1 alone.
pub fn machine_levels(limits: Option<&Limits>, notes: &[Note]) -> Levels {
    let on = |level| !is_taken(limits, notes, MachineItem::Level(level));
    Levels {
        read: on(Level::Read),
        navigate: on(Level::Navigate),
        write: on(Level::Write),
        run: on(Level::Run),
    }
}

/// Whether the standing approvals count.
pub fn standing(limits: Option<&Limits>, notes: &[Note]) -> Standing {
    if is_taken(limits, notes, MachineItem::Standing) {
        Standing::Held
    } else {
        Standing::Counts
    }
}

/// Whether this state holds the user's word that took this item. Not where it
/// only counts as taken because nobody can tell any more.
pub fn machine_taken_by_word(limits: &Limits, item: MachineItem) -> bool {
    limits.machine.items[item.at()].taken == Some(true)
}

/// How often this item was taken, as this state counts it.
pub fn machine_taken(limits: &Limits, item: MachineItem) -> u64 {
    limits.machine.items[item.at()].takings
}
