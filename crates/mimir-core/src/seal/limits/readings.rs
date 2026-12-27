//! What all registers together say of one thing, at one moment ([`Registers`]):
//! the stricter one counts, whichever it is. The level of a session is in
//! [`super`].

use std::collections::{BTreeMap, BTreeSet};

use mimir_judge::bar::{destructive, is_bar_words};

use super::super::Seals;
use super::{InForce, Registers};
use crate::limits::{
    bar_name, hook, Hook, Limits, MachineInForce, MachineItem, Place, Rule,
};

impl Registers {
    /// The rules they add to what the entry and the seal of a bar list say
    /// ([`crate::bar_sets::read_bar`]). What is no rule is left out: it bars
    /// nothing, and a hook entry that has it is none. While the register of the
    /// vault does not read, nobody knows what stood there: the rules that come
    /// with Mimir hold as well.
    pub(crate) fn bars(&self, list: &str) -> BTreeSet<Rule> {
        let mut rules: BTreeSet<Rule> = self
            .all()
            .flat_map(|kept| kept.bars_of(list))
            .filter(|rule| is_bar_words(rule))
            .collect();
        if self.unreadable() {
            rules.extend(destructive());
        }
        rules
    }

    /// Every bar list one of them knows, by its id, with its name there.
    pub(crate) fn bar_lists(&self) -> BTreeMap<String, String> {
        self.all()
            .flat_map(|kept| {
                kept.lists()
                    .filter_map(|id| Some((id.clone(), bar_name(kept, id)?.to_owned())))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// Whether the user's own word stands behind an item that is taken: the
    /// register of the vault has it, or there is no vault. Else a file beside
    /// it says so, and nothing vouches for that one.
    pub(crate) fn vouch_for(&self, item: MachineItem) -> bool {
        match &self.vault {
            InForce::Is(kept) => MachineInForce::of(Some(kept)).is_taken(item),
            InForce::Nothing => self.told,
            InForce::Unreadable => false,
        }
    }

    /// Whether what lies beside the vault bounds the sets of this session.
    pub(crate) fn beside_bounds_sets(&self, place: &Place) -> bool {
        self.beside
            .iter()
            .any(|kept| kept.sets_at_most(place).is_some())
    }

    /// Whether all of them let the checking hook of this machine decide nothing
    /// but this bar list (`None`: the one of Mimir). Without a register in the
    /// vault its entry says it alone; what lies beside the vault holds it back
    /// only where the user said there that it asks.
    pub(crate) fn hook_may_only_bar(&self, list: Option<&str>) -> bool {
        let vault = match &self.vault {
            InForce::Is(kept) => {
                hook(Some(kept), &[]) == Hook::OnlyBar(list.map(str::to_owned))
            }
            InForce::Nothing => self.told,
            InForce::Unreadable => false,
        };
        vault && self.beside.iter().all(|kept| kept.lets_hook_only_bar(list))
    }

    /// What is taken on this machine as a whole. Where there is a register in
    /// the vault that this run never read, or that does not read, the strictest,
    /// and what lies beside can only add to it.
    pub(crate) fn machine(&self) -> MachineInForce {
        let untold = self.vault == InForce::Nothing && !self.told;
        let nothing = Limits::default();
        let begins = (!untold && !self.unreadable()).then_some(&nothing);
        let mut now = self.all().fold(MachineInForce::of(begins), |now, kept| {
            now.narrowed(kept)
        });
        // The one item for which the strictest there is would be more than the
        // user left.
        now.levels.read &= !(self.level_1_noted_off && !self.is_sure());
        now
    }

    /// Whether the registers say it themselves: they were read, and nothing of
    /// them was lost.
    pub(super) fn is_sure(&self) -> bool {
        self.told && !self.unreadable() && !self.lost()
    }
}

impl Seals {
    /// What the user took away on this machine as a whole, by every register,
    /// at this moment. Nobody who has no word of theirs is asked: the levels
    /// that are switched on in a run are the gate's.
    pub fn machine(&self) -> MachineInForce {
        self.registers().machine()
    }
}
