//! The words of the user, of either kind, and which of the two secrets of the
//! register each is about ([`super::register`]).

use super::{Give, Limits, Refused, Take};

/// A word of either kind, for several in one write
/// ([`super::register::Register::say`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Word {
    Take(Take),
    Give(Give),
}

impl Word {
    pub(crate) fn is_about_bars(&self) -> bool {
        matches!(
            self,
            Word::Take(Take::Bar { .. }) | Word::Give(Give::Unbar { .. } | Give::BarGone(_))
        )
    }

    /// Whether it is a "no" of the user's. A pane that is let go is none:
    /// a client can do that.
    pub(crate) fn is_a_no(&self) -> bool {
        matches!(self, Word::Take(take) if !matches!(take, Take::LetGo(_)))
    }

    /// Whether it switches a set on in a session this state says nothing of: the
    /// state would bound the session to that one set by it. Beside the vault,
    /// where a state is no whole register, it is left out.
    pub(crate) fn would_bound(&self, limits: &Limits) -> bool {
        matches!(self, Word::Give(Give::SetOn(shown, _))
            if limits.sets_at_most(&shown.place).is_none())
    }

    pub(crate) fn apply(&self, limits: &mut Limits) -> Result<(), Refused> {
        match self {
            Word::Take(take) => limits.take(take),
            Word::Give(give) => limits.give(give),
        }
    }
}

/// The same words, each about one of the two secrets alone: another state
/// ([`Take::AsWell`]) has sessions and bar lists in one.
pub(crate) fn apart(words: &[Word]) -> Vec<Word> {
    let mut apart = Vec::with_capacity(words.len());
    for word in words {
        let Word::Take(Take::AsWell(other)) = word else {
            apart.push(word.clone());
            continue;
        };
        let (rest, bars) = other.as_ref().clone().bars_apart();
        if rest.says_something() {
            apart.push(Word::Take(Take::AsWell(Box::new(rest))));
        }
        let lists = bars.bars.iter().filter(|(_, list)| !list.rules.is_empty());
        apart.extend(lists.map(|(id, list)| {
            Word::Take(Take::Bar {
                list: id.clone(),
                name: list.name.clone(),
                rules: list.rules.clone(),
            })
        }));
    }
    apart
}
