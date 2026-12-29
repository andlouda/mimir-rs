//! The end of a vault, for the register in it (`docs/SPEC.md`, "Das Register
//! neben dem Tresor"): what it says is written as a draft before the proof,
//! compared once more right before the files go ([`Seals::limits_end_holds`]),
//! and holds from then on beside the vault that is no more.

use std::sync::atomic::Ordering;

use super::super::beside::{Beside, Draft, NoWitness, Now, Said};
use super::super::{lock, Inner, Reading, SealState, Seals, LEVEL_KIND};
use super::{stamp_of, InForce};
use crate::limits::moved::Old;
use crate::limits::{Limits, Take};

/// The end this window asked for, until it happens or does not.
pub(super) struct Drafted {
    from: MadeFrom,
    /// What was written for it. The place on the disk is shared by all
    /// windows, and this is not.
    draft: Draft,
}

/// What the draft of an end was made from.
enum MadeFrom {
    /// Nobody knew: the strictest, whatever is written meanwhile.
    Lost,
    /// The file with this stamp.
    File(Option<String>),
}

/// Whether what is kept in these places restricts all of this copy as well:
/// once the vault is gone, all of it holds together. What cannot be opened
/// right now says nothing of that.
fn restrict_no_less(places: &[&Beside], copy: &Limits) -> bool {
    let mut there = Limits::default();
    for place in places {
        let now = place.now();
        if now == Now::Unread {
            return false;
        }
        let limits = now.limits().unwrap_or_default();
        if there.take(&Take::AsWell(Box::new(limits))).is_err() {
            return false;
        }
    }
    there.restricts_no_less_than(copy)
}

impl Seals {
    /// The vault of the draft is gone, by the user's word: the draft is what
    /// is kept beside it from now on, with what was there already. One after
    /// which the register was written again is not all it said. `false` if it
    /// goes on counting as the draft.
    pub(in crate::seal) fn limits_from_draft(&self, inner: &Inner) -> bool {
        inner.limits.beside.take_draft(&inner.limits.draft, None)
    }

    /// The vault is about to end: what its register and the seals of before
    /// restrict in any session, in any bar list, of the hook and on the machine
    /// as a whole, is written as a draft. Where this run cannot say what that
    /// is, the strictest holds until the user lifts it ([`Held::all_lost`]).
    /// `false` if it could not be written, or if it cannot be told right now
    /// which write was the last.
    ///
    /// [`Held::all_lost`]: super::Held::all_lost
    ///
    /// Of a vault that is gone already something beside it may say that it
    /// ended, and what it left. Another window writes that, and so can whoever
    /// writes the user's files: what this window ever read goes along, however
    /// old. Where that adds something, a later click of the user's in the other
    /// window is undone or the end was forged, and the log has to hear of it
    /// (Medium 1 and L4 of the review of `0e331409..e6c2b5b2`).
    pub(in crate::seal) fn limits_draft(&self) -> bool {
        let Some(inner) = self.inner.as_ref() else {
            return true;
        };
        let held = &inner.limits;
        held.undone.store(false, Ordering::SeqCst);
        let reading = self.reading();
        let old = match &reading {
            Reading::Unsealed | Reading::Held(_) => return true,
            Reading::Open(opened) => Some(crate::access::sealed_limits(opened)),
            Reading::Withheld(_) => self
                .remembered_of(LEVEL_KIND)
                .map(|levels| crate::access::sealed_levels(&levels)),
        };
        // Before the look: what is written meanwhile changes it.
        let stamp = stamp_of(inner.vault.as_ref());
        let told = self.limits_told(inner);
        // The last word is what this window read: the draft of a run that broke
        // off knows no better.
        let knows = told.1 && told.0 != InForce::Unreadable;
        let both = [&held.draft, &held.beside];
        let kept_there = if knows { &both[1..] } else { &both[..] };
        // Something says that the vault ended already, and what it left.
        let mut ended = false;
        let mut broke_off = None;
        if matches!(reading, Reading::Withheld(SealState::Gone)) {
            // A file that only does not open now must not become a loss.
            if held.beside.witness() == Err(NoWitness::Unread) {
                return false;
            }
            if held.goes_by_beside(&told) {
                return true;
            }
            ended = kept_there.iter().any(|kept| held.end_in(kept).is_some());
            broke_off = held.end_in(&held.draft);
        }
        let kept = match told {
            (InForce::Is(kept), _) => Some((*kept).clone()),
            // There never was one, and the seals are all there is.
            (InForce::Nothing, true) => Some(Limits::default()),
            (InForce::Nothing, false) | (InForce::Unreadable, _) => ended.then(|| held.ever_read()),
        };
        let old = old.or_else(|| ended.then(Old::default));
        let known = kept.zip(old).and_then(|(mut kept, old)| {
            let old = Box::new(old.as_limits());
            kept.take(&Take::AsWell(old)).ok().map(|()| kept)
        });
        let adds = |known: &Limits| !restrict_no_less(kept_there, known);
        let adds = ended && known.as_ref().is_some_and(adds);
        if ended && !knows && !adds && known.is_some() {
            return true;
        }
        // The draft of a run that broke off is written over, so what it says
        // goes into this one where nobody here knows better.
        let left = broke_off.as_ref().filter(|_| !knows);
        let left = left.and_then(|said| said.limits.clone());
        let known = known.and_then(|mut known| {
            let left = Take::AsWell(Box::new(left.unwrap_or_default()));
            known.take(&left).ok().map(|()| known)
        });
        let unsaid = adds || known.is_none();
        let from = match known {
            Some(_) => MadeFrom::File(stamp),
            None => MadeFrom::Lost,
        };
        let last = held.last_write();
        let limits = known.unwrap_or_else(|| held.all_lost());
        let said = Said {
            limits: limits.says_something().then_some(limits),
            of: Some(last.sessions),
            unsaid,
            ..Said::default()
        };
        let earlier = lock(&held.drafted)
            .as_ref()
            .map(|drafted| drafted.draft.clone());
        let (draft, written) = held.draft.write_draft(said, last, earlier);
        *lock(&held.drafted) = Some(Drafted { from, draft });
        written
    }

    /// Asked right before the vault is deleted, with its files held: whether
    /// what this window wrote for the end still is what the register says. If
    /// not, another window said a word since, and the vault has to stay. What
    /// lies in the place of the draft by now does not matter: at the end the
    /// memory of this window counts ([`Seals::limits_leave`]).
    ///
    /// But for a vault that has no register yet: there another window that says
    /// a word takes the draft over first ([`Seals::limits_from_draft`]) and
    /// says its word beside the vault, and that the draft is gone is all there
    /// is to see of it. The vault stays then, whoever took the draft.
    ///
    /// There is room for the draft of one end. Of two that are asked for at the
    /// same time in one window, the one that fails takes the draft of the other
    /// with it, which has nothing to compare then: the vault stays as well
    /// (finding L6 of the review of `9e941716`).
    pub fn limits_end_holds(&self) -> bool {
        self.inner.as_ref().is_none_or(|inner| {
            let drafted = lock(&inner.limits.drafted);
            let Some(drafted) = drafted.as_ref() else {
                return !inner.limits.undone.load(Ordering::SeqCst);
            };
            match &drafted.from {
                MadeFrom::File(stamp) => {
                    *stamp == stamp_of(inner.vault.as_ref())
                        && (stamp.is_some() || inner.limits.draft.is_there(&drafted.draft))
                }
                MadeFrom::Lost => true,
            }
        })
    }

    /// The vault is gone, at the user's word: its register goes, and what this
    /// window wrote for the end takes its place, whatever became of the draft
    /// on the disk meanwhile. `false` if that is not on the disk: it holds in
    /// this run, and what says that there was a vault has to stay (finding L2
    /// of the review of `9e941716`).
    #[must_use]
    pub(crate) fn limits_leave(&self) -> bool {
        let Some(inner) = self.inner.as_ref() else {
            return true;
        };
        if matches!(self.reading(), Reading::Unsealed | Reading::Held(_)) {
            return true;
        }
        let held = &inner.limits;
        let mut drafted = lock(&held.drafted).take();
        if drafted.is_none() {
            let _ = self.limits_draft();
            drafted = lock(&held.drafted).take();
        }
        let mine = drafted.as_ref().map(|drafted| &drafted.draft);
        let written = held.beside.take_draft(&held.draft, mine);
        written || held.beside.has_no_place()
    }

    /// The vault did not end after all (a wrong proof, a log that took
    /// nothing): the draft of this end goes again. It never counted. One this
    /// run did not write may be the only place that says what a vault
    /// restricted whose end broke off, or is about to happen in another
    /// window: it stays, or is put back (finding L3 of the review of
    /// `0e331409..e6c2b5b2`, H1 of the one of `ea61f7d0`).
    pub fn end_not_done(&self) {
        let Some(inner) = self.inner.as_ref() else {
            return;
        };
        let held = &inner.limits;
        let drafted = {
            let mut drafted = lock(&held.drafted);
            if drafted.is_some() {
                // Of another request, perhaps, that waits for its proof still.
                held.undone.store(true, Ordering::SeqCst);
            }
            drafted.take()
        };
        if let Some(drafted) = drafted {
            held.draft.undo_draft(drafted.draft);
        }
    }
}
