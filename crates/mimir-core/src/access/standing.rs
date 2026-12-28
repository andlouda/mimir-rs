//! What the user allowed for good, as one list (`docs/SPEC.md`, "Das Ja zu den
//! Freigaben nennt, was zurückkommt"): the yes that has the approvals count
//! again is a yes to exactly this list. The page shows it, the ticket carries
//! it ([`super::Widening::StandingCounts`]), and the gate reads it once more
//! before anything opens. Whatever was added or changed since ends that yes.
//!
//! It is read whether the approvals rest or not, and grants nothing.

use std::collections::BTreeSet;

use super::sets::PaneSetsValue;
use super::{called, stored_switches, Allows, Gate, PanePermission, PaneSite};
use crate::seal::Reading;
use crate::sets::{ApprovalSet, PANE_SETS_KIND};

/// One thing that is allowed for good. Its texts came from files: data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Approval {
    Rule(Allows),
    /// A set that is on somewhere below, with all its rules.
    Set(ApprovalSet),
    /// These sets are on in every pane on this host, by its profile.
    SetsOfHost {
        host: String,
        sets: Vec<String>,
    },
    /// These sets are on in this session, by the user's choice.
    SetsInSession {
        /// `None`: on this machine.
        host: Option<String>,
        session: String,
        sets: Vec<String>,
    },
    /// The same for a pane whose session is not known.
    SetsInPane {
        pane: u64,
        sets: Vec<String>,
    },
    /// Simple commands run without a question in this session.
    UnaskedInSession {
        host: Option<String>,
        session: String,
    },
    /// The same for a pane whose session is not known.
    UnaskedInPane(u64),
    /// Allowed "for this pane".
    InPane {
        pane: u64,
        permission: PanePermission,
    },
}

/// All of it, in a fixed order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StandingList {
    all: Vec<Approval>,
}

impl StandingList {
    /// A list of these, for tests of the window.
    pub fn of(all: Vec<Approval>) -> Self {
        Self { all }
    }

    pub fn all(&self) -> &[Approval] {
        &self.all
    }

    /// How many rules, sets, and panes or sessions with an approval of their
    /// own (a host whose profile switches sets on counts as one).
    pub fn counts(&self) -> (usize, usize, usize) {
        let mut panes = BTreeSet::new();
        let (mut rules, mut sets) = (0, 0);
        for approval in &self.all {
            let place = match approval {
                Approval::Rule(_) => {
                    rules += 1;
                    continue;
                }
                Approval::Set(_) => {
                    sets += 1;
                    continue;
                }
                Approval::SetsOfHost { host, .. } => (Some(host.clone()), None, None),
                Approval::SetsInSession { host, session, .. }
                | Approval::UnaskedInSession { host, session } => {
                    (host.clone(), Some(session.clone()), None)
                }
                Approval::SetsInPane { pane, .. }
                | Approval::UnaskedInPane(pane)
                | Approval::InPane { pane, .. } => (None, None, Some(*pane)),
            };
            panes.insert(place);
        }
        (rules, sets, panes.len())
    }
}

impl Gate {
    /// Everything the user allowed for good and that counts by its seal, or
    /// would once the vault is open. Reads the store: not for the window's own
    /// thread.
    pub fn standing_list(&self) -> StandingList {
        let mut all: Vec<Approval> = (self.rules().into_iter())
            .map(|rule| Approval::Rule(rule.allows))
            .collect();
        let mut places = Vec::new();
        if let Some(store) = self.store() {
            let reading = self.seals().reading();
            let named = |profile: &Option<String>| {
                let profile = profile.as_deref();
                profile.map(|profile| called(&store, profile))
            };
            places.extend(self.sets_of_hosts(&store, &reading));
            let choices = reading.entries(&store, PANE_SETS_KIND).unwrap_or_default();
            for value in (choices.iter()).filter_map(|read| read.counted_as::<PaneSetsValue>()) {
                if !value.sets.is_empty() {
                    places.push(Approval::SetsInSession {
                        host: named(&value.profile),
                        session: value.session,
                        sets: value.sets.into_iter().collect(),
                    });
                }
            }
            let ended = self.state().ended_switches.clone();
            for (value, read) in stored_switches(&store, &reading) {
                if read.counts() && !ended.contains(read.id()) {
                    places.push(Approval::UnaskedInSession {
                        host: named(&value.profile),
                        session: value.session,
                    });
                }
            }
        }
        {
            let state = self.state();
            for (pane, sets) in &state.own_sets {
                if !sets.is_empty() {
                    places.push(Approval::SetsInPane {
                        pane: *pane,
                        sets: sets.iter().cloned().collect(),
                    });
                }
            }
            places.extend(state.simple.keys().copied().map(Approval::UnaskedInPane));
        }
        for (pane, permissions) in self.pane_permissions() {
            let given = permissions.into_iter();
            places.extend(given.map(|permission| Approval::InPane { pane, permission }));
        }

        let on: BTreeSet<&String> = (places.iter())
            .flat_map(|approval| match approval {
                Approval::SetsOfHost { sets, .. }
                | Approval::SetsInSession { sets, .. }
                | Approval::SetsInPane { sets, .. } => sets.as_slice(),
                _ => &[],
            })
            .collect();
        let sets = self.sets().into_iter();
        all.extend(
            sets.filter(|listed| listed.counts && on.contains(&listed.set.id))
                .map(|listed| Approval::Set(listed.set)),
        );
        all.extend(places);
        StandingList { all }
    }

    /// In how many panes on hosts simple commands run without a question: they
    /// end with the developer mode, and do not come back with it.
    pub fn unasked_on_hosts(&self) -> usize {
        let on = self.switched_on();
        on.values().filter(|site| **site == PaneSite::Ssh).count()
    }

    /// The hosts whose profile switches sets on in their panes. By the entry
    /// that counts, a server left out: no client reaches its panes.
    fn sets_of_hosts(&self, store: &crate::store::Store, reading: &Reading) -> Vec<Approval> {
        let entries = reading
            .entries(store, crate::seal::PROFILE_KIND)
            .unwrap_or_default();
        let hosts = entries.iter().filter_map(|read| {
            read.counted()?;
            let sets = super::sets::profile_sets(store, reading, read.id());
            (!sets.is_empty()).then(|| Approval::SetsOfHost {
                host: called(store, read.id()),
                sets: sets.into_iter().collect(),
            })
        });
        hosts.collect()
    }
}
