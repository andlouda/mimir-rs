//! One list of everything the user restricted and that no other row of the
//! window shows (`docs/SPEC.md`, "Eine Liste von allem, was eingeschränkt ist";
//! step 12 of the register): nothing may hold without a way to see it and to
//! lift it.
//!
//! What waits for the user's yes because its seal does not fit is in
//! [`Gate::unconfirmed`], the levels and sets of open panes are in the rows of
//! the panes. Only the window calls this; there is no tool for it.

use super::{Clicked, Gate, KeptLimit};
use crate::audit::AuditEntry;
use crate::bar_sets::{bar_without_registers, named_in_log, BAR_KIND};
use crate::limits::MachineItem;
use crate::seal::Reading;
use crate::sets::{one_line, MAX_NAME};
use crate::store::Store;

/// Something taken away on the machine as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TakenOnMachine {
    pub item: MachineItem,
    /// `false`: a file beside the vault says so, or a loss, and the register of
    /// the vault does not. The user can take it on ([`Gate::take_on_machine`])
    /// or give it back.
    pub confirmed: bool,
}

/// Rules of a bar list that only a register still has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptBars {
    pub list: String,
    /// What the list was called. Data.
    pub name: String,
    pub rules: Vec<Vec<String>>,
    /// The list is on the page "Hooks" too, where each rule can be taken out
    /// ([`Gate::remove_bar_rule`]). Else [`Gate::lift_kept_bars`] lifts them.
    pub listed: bool,
}

/// Everything there is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Restrictions {
    pub on_machine: Vec<TakenOnMachine>,
    /// Sessions without an open pane ([`Gate::kept_limits`]).
    pub sessions: Vec<KeptLimit>,
    pub bars: Vec<KeptBars>,
    /// What the user chose was lost: whatever they did not lift since is at its
    /// strictest.
    pub lost: bool,
    /// Something of it is written nowhere and ends with this run.
    pub this_run_only: bool,
}

/// Whether the page "Hooks" lists this bar list: it has an entry or a seal.
fn is_listed(store: &Store, reading: &Reading, list: &str) -> bool {
    let entry = matches!(reading.entry(store, BAR_KIND, list), Ok(Some(_)) | Err(_));
    entry || matches!(reading, Reading::Open(opened) if opened.has_seal(BAR_KIND, list))
}

impl Gate {
    /// What the user restricted, as it holds right now.
    pub fn restrictions(&self) -> Restrictions {
        let seals = self.seals();
        let registers = seals.registers();
        let now = registers.machine();
        let on_machine = MachineItem::ALL
            .into_iter()
            .filter(|item| now.is_taken(*item))
            .map(|item| TakenOnMachine {
                item,
                confirmed: registers.vouch_for(item),
            })
            .collect();
        Restrictions {
            on_machine,
            sessions: self.kept_limits(),
            bars: self.kept_bars(),
            lost: registers.lost(),
            this_run_only: seals.limits_not_kept(),
        }
    }

    /// The rules only a register still has, by their lists. Empty while the
    /// seals cannot be checked: nobody could tell which those are.
    fn kept_bars(&self) -> Vec<KeptBars> {
        let Some(store) = self.store() else {
            return Vec::new();
        };
        let seals = self.seals();
        let reading = seals.reading();
        if matches!(reading, Reading::Withheld(_)) {
            return Vec::new();
        }
        let registers = seals.registers();
        let lists = registers.bar_lists().into_iter();
        lists
            .map(|(list, name)| {
                let known = bar_without_registers(&store, &seals, &list);
                let rules = registers.bars(&list).into_iter();
                KeptBars {
                    rules: rules.filter(|rule| !known.contains(rule)).collect(),
                    name: one_line(&name, MAX_NAME),
                    listed: is_listed(&store, &reading, &list),
                    list,
                }
            })
            .filter(|kept| !kept.rules.is_empty())
            .collect()
    }

    /// Lifts the rules of a bar list that is gone, as the list showed them.
    /// That gives: it is logged first, needs the vault open where there is
    /// one, and is done only while exactly this still holds and nothing was
    /// taken away since `clicked`.
    pub fn lift_kept_bars(&self, clicked: Clicked, shown: &KeptBars) -> bool {
        if shown.listed || self.rights_wait_for_vault() {
            return false;
        }
        let still = || self.kept_bars().contains(shown);
        if !still() {
            return false;
        }
        let entry = AuditEntry {
            pane: None,
            allowed_by: Some(named_in_log(&shown.list)),
            ..self.pane_entry(0, super::BAR_REMOVED)
        };
        if self.audit.record(&entry).is_err() {
            return false;
        }
        self.gives(clicked.seen, |_| {
            still() && self.lift_bar_list(&shown.list, clicked.seen)
        }) == Some(true)
    }
}
