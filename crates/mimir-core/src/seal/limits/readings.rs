//! What all registers together say of one thing, at one moment ([`Registers`]):
//! the stricter one counts, whichever it is. The level of a session is in
//! [`super`].

use std::collections::BTreeSet;

use mimir_judge::bar::{destructive, is_bar_words};

use super::Registers;
use crate::limits::{Place, Rule};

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

    /// Whether what lies beside the vault bounds the sets of this session.
    pub(crate) fn beside_bounds_sets(&self, place: &Place) -> bool {
        self.beside
            .iter()
            .any(|kept| kept.sets_at_most(place).is_some())
    }
}
