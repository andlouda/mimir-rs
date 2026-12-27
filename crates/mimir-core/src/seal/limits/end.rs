//! The end of a vault, for the register in it (`docs/SPEC.md`, "Das Register
//! neben dem Tresor"): what it says is written as a draft before the proof,
//! compared once more right before the files go ([`Seals::limits_end_holds`]),
//! and holds from then on beside the vault that is no more.

use super::super::beside::{Now, Said};
use super::super::{lock, Inner, Reading, SealState, Seals, LEVEL_KIND};
use super::InForce;
use crate::limits::register::LIMITS_NAME;
use crate::limits::{Limits, Take};

/// What the draft of an end was made from.
pub(super) enum Drafted {
    /// Nobody knew: the strictest, whatever is written meanwhile.
    Lost,
    /// The file with this stamp.
    From(Option<String>),
}

impl Seals {
    /// The vault of the draft is gone, by the user's word: the draft is what
    /// is kept beside it from now on, with what was there already. One after
    /// which the register was written again is not all it said. `false` if it
    /// goes on counting as the draft.
    pub(in crate::seal) fn limits_from_draft(&self, inner: &Inner) -> bool {
        let held = &inner.limits;
        let lost = || Said {
            limits: Some(Limits::after_a_loss()),
            of: Some(held.last_write().sessions),
            unsaid: true,
        };
        let draft = match held.draft.now() {
            Now::Is(said) if said == Said::default() => return true,
            Now::Is(said) if said.of.is_some_and(|write| held.was_the_last(write)) => said,
            Now::Is(_) | Now::Lost => lost(),
            Now::Unread => return false,
        };
        held.beside.take_over(draft) && held.draft.clear()
    }

    /// The vault is about to end: what its register and the seals of before
    /// restrict in any session is written as a draft. Where this run cannot
    /// say what that is, every session is at the lowest level without a set
    /// until the user lifts it. `false` if it could not be written.
    pub(in crate::seal) fn limits_draft(&self) -> bool {
        let Some(inner) = self.inner.as_ref() else {
            return true;
        };
        let held = &inner.limits;
        let reading = self.reading();
        let old = match &reading {
            Reading::Unsealed | Reading::Held(_) => return true,
            Reading::Open(opened) => Some(crate::access::sealed_limits(opened)),
            Reading::Withheld(SealState::Gone) if held.ended_elsewhere() => return true,
            Reading::Withheld(_) => self
                .remembered_of(LEVEL_KIND)
                .map(|levels| crate::access::sealed_levels(&levels)),
        };
        // Before the look: what is written meanwhile changes it.
        let stamp = inner.vault.stamp(LIMITS_NAME);
        let kept = match self.limits_told(inner) {
            (InForce::Is(kept), _) => Some((*kept).clone()),
            // There never was one, and the seals are all there is.
            (InForce::Nothing, true) => Some(Limits::default()),
            (InForce::Nothing, false) | (InForce::Unreadable, _) => None,
        };
        let known = kept.zip(old).and_then(|(mut kept, old)| {
            let old = Box::new(old.as_limits());
            kept.take(&Take::AsWell(old)).ok().map(|()| kept)
        });
        *lock(&held.drafted) = Some(match known {
            Some(_) => Drafted::From(stamp),
            None => Drafted::Lost,
        });
        let last = held.last_write();
        let unsaid = known.is_none();
        let limits = known.unwrap_or_else(Limits::after_a_loss);
        held.beside
            .alone(|alone| held.beside.bear_witness(last, alone));
        held.draft.replace(Said {
            limits: limits.restricts_sessions().then_some(limits),
            of: Some(last.sessions),
            unsaid,
        })
    }

    /// Asked right before the vault is deleted, with its files held: whether
    /// the draft still says what the register does. If not, another window said
    /// a word since, and the vault has to stay.
    pub fn limits_end_holds(&self) -> bool {
        self.inner
            .as_ref()
            .is_none_or(|inner| match lock(&inner.limits.drafted).as_ref() {
                Some(Drafted::From(stamp)) => *stamp == inner.vault.stamp(LIMITS_NAME),
                Some(Drafted::Lost) | None => true,
            })
    }

    /// The vault is gone, at the user's word: its register goes, and the draft
    /// takes its place.
    pub(in crate::seal) fn limits_leave(&self) {
        let Some(inner) = self.inner.as_ref() else {
            return;
        };
        if matches!(self.reading(), Reading::Unsealed | Reading::Held(_)) {
            return;
        }
        if lock(&inner.limits.drafted).take().is_none() {
            let _ = self.limits_draft();
            *lock(&inner.limits.drafted) = None;
        }
        let _ = self.limits_from_draft(inner);
    }

    /// The vault did not end after all (a wrong proof, a log that took
    /// nothing): the draft goes again. It never counted.
    pub fn end_not_done(&self) {
        if let Some(inner) = self.inner.as_ref() {
            *lock(&inner.limits.drafted) = None;
            let _ = inner.limits.draft.clear();
        }
    }
}
