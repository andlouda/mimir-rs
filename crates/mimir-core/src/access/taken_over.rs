//! What was taken over once without a vault, as the page "AI" lists it, and
//! what waits for its seal once a vault is set up (`docs/SPEC.md`, "Ohne
//! Tresor"; `crate::seal`, the module `taken_over`).

use super::{Clicked, Gate, SealedKind, Unconfirmed, VoidReason};
use crate::seal::Reading;

/// What the audit log calls the user having every entry sealed at once that
/// counted before the vault was set up (`crate::audit::SEAL_ACTIONS`). One
/// entry `seal_confirmed` follows for each that got its seal.
pub const SEALS_CONFIRMED_TOGETHER: &str = "seals_confirmed_together";

/// What Mimir took over once without a vault ([`Gate::taken_over`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TakenOver {
    /// When, in milliseconds since the Unix epoch, as the marker says; a
    /// file anybody of the user's could have written: data.
    pub at: Option<u64>,
    /// The entries, in the words of the list of entries to confirm.
    pub entries: Vec<Unconfirmed>,
}

/// The kinds of the list of entries to confirm that stand for an entry
/// which gives a right as it is: what a note of the time without a vault
/// can be about.
fn gives_as_it_is(kind: SealedKind) -> bool {
    matches!(
        kind,
        SealedKind::Rule
            | SealedKind::Developer
            | SealedKind::PaneSwitch
            | SealedKind::Profile
            | SealedKind::Session
            | SealedKind::ApprovalSet
            | SealedKind::PaneSets
            | SealedKind::Preset
            | SealedKind::LocalHookMode
    )
}

impl Gate {
    /// The entries that give a right and that Mimir took over at the first
    /// start since such entries need the user's word without a vault: each
    /// with the words the list of entries to confirm has for it, so that
    /// the user can read what counts without having been asked, and the day
    /// it was done. One the user changed, confirmed anew or removed since
    /// is not among them.
    ///
    /// Read from files anybody of the user's could have written: data.
    pub fn taken_over(&self) -> TakenOver {
        let Some(store) = self.store() else {
            return TakenOver::default();
        };
        let (at, taken) = self.seals().taken_over(&store);
        if taken.is_empty() {
            return TakenOver {
                at,
                entries: Vec::new(),
            };
        }
        // The one list that puts entries into words, under a reading in
        // which none of them counts, so that each is in it. Nothing is
        // decided by this reading.
        let entries = self
            .unconfirmed_under(&store, &Reading::nothing_granted())
            .into_iter()
            .filter(|entry| {
                taken
                    .iter()
                    .any(|(kind, id)| entry.kind.store_kind() == kind && entry.id == *id)
            })
            .collect();
        TakenOver { at, entries }
    }

    /// Of the entries the page lists to be confirmed, those that counted
    /// before there was a vault: a note of this device stood for exactly
    /// what each of them says when the vault was set up, in this run
    /// ([`crate::seal::Seals::noted`]). After a restart none is marked, and
    /// each waits for a yes of its own. Only with the vault open. A vault that is set up seals none of them by itself
    /// (finding D2 of the review of 24 December 2026): the page shows each,
    /// and offers one action for all ([`Gate::confirm_noted`]).
    ///
    /// A note is a plain file like the entry it speaks of: this list says
    /// nothing about who wrote either. It is what the user reads before the
    /// one yes.
    pub fn noted_unconfirmed(&self) -> Vec<Unconfirmed> {
        let seals = self.seals();
        if !matches!(seals.reading(), Reading::Open(_)) {
            return Vec::new();
        }
        self.unconfirmed()
            .into_iter()
            .filter(|entry| {
                gives_as_it_is(entry.kind)
                    && seals.noted(entry.kind.store_kind(), &entry.id, &entry.content)
            })
            .collect()
    }

    /// Seals every entry of `shown` that counted before there was a vault,
    /// as the user chose with one action on the page "AI": only those the
    /// page lists so right now with the very content it showed
    /// ([`Gate::noted_unconfirmed`]), each sealed as [`Gate::confirm`]
    /// seals, with its own entry in the log, after one entry that says
    /// they were confirmed together. How many got their seal; their notes
    /// go. Nothing without that first entry in the log. Only the window
    /// calls this: there is no tool for it, and there must never be one.
    pub fn confirm_noted(&self, clicked: Clicked, shown: &[Unconfirmed]) -> usize {
        let Some(store) = self.store() else {
            self.yes_is_void(VoidReason::NoPlace);
            return 0;
        };
        if self.yes_waits_for_vault() {
            return 0;
        }
        let noted = self.noted_unconfirmed();
        let asked: Vec<&Unconfirmed> = shown
            .iter()
            .filter(|entry| {
                noted.iter().any(|now| {
                    now.kind == entry.kind && now.id == entry.id && now.content == entry.content
                })
            })
            .collect();
        if asked.len() < shown.len() {
            self.yes_is_void(VoidReason::Changed);
        }
        if asked.is_empty() || !self.note_user(SEALS_CONFIRMED_TOGETHER) {
            return 0;
        }
        let seals = self.seals();
        let mut sealed = 0;
        for entry in asked {
            if self.confirm(clicked, entry) {
                seals.forget_note(&store, entry.kind.store_kind(), &entry.id);
                sealed += 1;
            }
        }
        sealed
    }
}
