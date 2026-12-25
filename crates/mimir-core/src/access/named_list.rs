//! The bar list another entry names: the mode of this machine's hook and the
//! SSH profiles (`docs/SPEC.md`, "Nur sperren auf diesem Rechner").
//!
//! Naming a list says "decide by this one", which is a right as good as the
//! list is. So whoever gives it, by choosing the mode in the window or by
//! confirming an entry on the page "AI", asks the one question here: does the
//! list carry its seal, and is it at the moment of the write still the one it
//! was when it was asked? (Finding H4 of the review of 25 December 2026: a
//! confirmation sealed the mode without a look at its list.)

use serde_json::Value;

use super::bars::name_in;
use super::Gate;
use crate::bar_sets::{BarValue, BAR_KIND};
use crate::seal::Reading;
use crate::store::Store;

/// The bar list an entry names, for the page "AI".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedList {
    pub id: String,
    /// Its name, or its id where it has none or is not there. Read from a
    /// file: data.
    pub name: String,
    /// It carries its seal. Where it does not, the entry that names it cannot
    /// be confirmed.
    pub stands: bool,
}

/// The id of the list in the content of an entry. A value that is no text
/// names a list that never stands.
fn named_in(content: &Value) -> Option<&str> {
    let named = content.get("bar_set").filter(|named| !named.is_null())?;
    Some(named.as_str().unwrap_or_default())
}

/// What the list of this id says, if it counts as the user's word.
fn standing(store: &Store, reading: &Reading, id: &str) -> Option<Value> {
    under_its_seal(store, reading, id).filter(|says| BarValue::sound_in(says).is_some())
}

/// What the entry of this id says, if it carries its seal: also one that is no
/// list the window could have made.
pub(super) fn under_its_seal(store: &Store, reading: &Reading, id: &str) -> Option<Value> {
    let read = reading.entry(store, BAR_KIND, id).ok()??;
    read.counted().cloned()
}

/// Whether the bar list this content names carries its seal; `true` where it
/// names none.
pub(crate) fn stands_as_named(store: &Store, reading: &Reading, content: &Value) -> bool {
    named_in(content).is_none_or(|id| standing(store, reading, id).is_some())
}

impl NamedList {
    /// The list this content names, if it names one, and what it says where
    /// it stands.
    pub(super) fn in_content(
        store: &Store,
        reading: &Reading,
        content: &Value,
    ) -> Option<(Self, Option<Value>)> {
        let id = named_in(content)?;
        let entry = Reading::Unsealed.entry(store, BAR_KIND, id).ok().flatten();
        let says = standing(store, reading, id);
        let list = Self {
            id: id.to_owned(),
            name: entry.map_or_else(|| id.to_owned(), |entry| name_in(entry.shown_only(), id)),
            stands: says.is_some(),
        };
        Some((list, says))
    }
}

/// The list a right is given with, as it stood when that was asked: its id
/// and what it said. `None` for the one that comes with Mimir.
#[derive(Debug, Clone)]
pub struct ListInForce(Option<(String, Value)>);

impl ListInForce {
    /// The id of the list; `None` for the one of Mimir.
    pub(super) fn id(&self) -> Option<&str> {
        self.0.as_ref().map(|(id, _)| id.as_str())
    }

    /// Whether it says what the page had when the user pressed (`shown`;
    /// `None`: it did not stand then).
    pub(super) fn is_as_shown(&self, shown: Option<&Value>) -> bool {
        self.0.as_ref().is_none_or(|(_, says)| shown == Some(says))
    }
}

impl Gate {
    /// The list the user has just chosen, as it stands at the click: for the
    /// window's thread, before anything is queued. What waits in front of the
    /// choice may confirm or change the list, and that is not what was chosen
    /// (finding H4.1 of the review of the fixes of 25 December 2026). `None`
    /// for a list that does not stand.
    pub fn list_at_click(&self, id: Option<&str>) -> Option<ListInForce> {
        let store = self.store()?;
        self.list_in_force(&store, id)
    }

    /// The list of this id as it stands now, to give a right with; without an
    /// id the one of Mimir. `None` for a list that does not stand: then
    /// nothing may be given.
    pub(super) fn list_in_force(&self, store: &Store, id: Option<&str>) -> Option<ListInForce> {
        let Some(id) = id else {
            return Some(ListInForce(None));
        };
        let says = standing(store, &self.seals().reading(), id)?;
        Some(ListInForce(Some((id.to_owned(), says))))
    }

    /// The same for the list the content of an entry names.
    pub(super) fn list_in_force_of(&self, store: &Store, content: &Value) -> Option<ListInForce> {
        self.list_in_force(store, named_in(content))
    }

    /// Whether the list still says what it said, under its seal: asked in the
    /// one step with the write ([`Gate::gives`]).
    pub(super) fn still_in_force(&self, store: &Store, list: &ListInForce) -> bool {
        match &list.0 {
            None => true,
            Some((id, says)) => standing(store, &self.seals().reading(), id).as_ref() == Some(says),
        }
    }
}
