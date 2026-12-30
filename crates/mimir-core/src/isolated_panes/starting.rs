//! What the start of a run does with the record of the panes that ran
//! isolated, before anything of it is taken into the memory of the run
//! (`docs/SPEC.md`, "Isolation: was über ein Terminal hinaus gilt", "Seit
//! wann die Einträge vollständig sind"): looks whether another run lives or
//! ended without a word, gives the entries of the dead an end, begins the
//! record anew where it is not whole, lets the oldest go, and says that this
//! run has it open. All of it in the turn of all runs (`super::all_runs`).

use std::sync::{Arc, Mutex};

use mimir_proto::RecordIncomplete;

use super::all_runs::{ThisRun, Turn};
use super::known::Known;
use super::pane_records::{Ended, Horizon, HORIZON_ID, KIND};
use super::{IsolatedPanes, Place};
use crate::seal::Seals;
use crate::store::Store;

impl IsolatedPanes {
    /// [`IsolatedPanes::of`] with another bound on how many entries are kept:
    /// the bound itself is too many files for a test.
    pub(super) fn keeping(place: Place, most: usize) -> Self {
        let known = Arc::new(Mutex::new(Known::new()));
        let panes = Self {
            place,
            run: Arc::new(ThisRun::new(Arc::clone(&known))),
            known,
            writing: Arc::default(),
            seals: Seals::none(),
        };
        panes.vouched();
        if let Place::Open(store) = &panes.place {
            panes.starts(store, most);
        }
        panes.refresh();
        panes.known().whole_at_the_start();
        panes
    }

    fn starts(&self, store: &Store, most: usize) {
        // Asked before the turn is taken, which makes the folder.
        let is_first = !store.has_kind(KIND);
        let Some(turn) = Turn::take(store) else {
            // Nor does the next start know of this run until its first write:
            // until then the record does not say that it is whole.
            self.known().unsure = true;
            if !is_first {
                // Nor can this run look at what the runs before it left: one
                // of them may have been lost.
                self.known().lost_before = Some(u64::MAX);
            }
            self.withdraw(store);
            return;
        };
        let others = turn.others();
        if !others.alive {
            self.end_what_stood(store);
        }
        let left_by_a_run = if others.without_a_word {
            Some(RecordIncomplete::EndedWithoutAWord)
        } else {
            (!others.dead.is_empty()).then_some(RecordIncomplete::NotAllWritten)
        };
        let otherwise = (!is_first).then_some(RecordIncomplete::Changed);
        if self.begin_the_record(store, &turn, left_by_a_run, otherwise) {
            turn.forgets(&others.dead);
        } else {
            // They are found again by the next start. In this run nothing says
            // of any session of before that no pane ran isolated in it.
            let mut known = self.known();
            known.unsure |= left_by_a_run.is_some();
            if left_by_a_run.is_some() {
                known.lost_before = Some(u64::MAX);
                known.lost_now = known.begun_anew.is_some();
            }
        }
        self.prune(store, &turn, most);
        // Before this run notes anything. Where the next start would not know
        // of it, the record does not say that it is whole.
        if !self.run.is_open(Some(&turn)) {
            self.withdraw(store);
        }
    }

    /// An entry of an earlier run without an end: that run ended without a
    /// word (a crash, a kill). Its pane is gone, so the entry gets the end
    /// "the pane went", at the time of this start. The isolation of its
    /// session stood, and counts as standing on. Without this an entry of
    /// a pane without a session would say "still isolated" for good. Not
    /// while another run lives: the entry can be of a pane there.
    fn end_what_stood(&self, store: &Store) {
        let Some(entries) = self.on_disk() else {
            return;
        };
        if entries
            .kept
            .iter()
            .all(|kept| kept.entry.until_ms.is_some())
        {
            return;
        }
        // Not earlier than any time an entry names: also where the clock
        // of this machine was set back since.
        let now_ms = {
            let mut known = self.known();
            known.heed(&entries);
            known.tick(crate::record_clock::now_ms())
        };
        for kept in entries.kept {
            if kept.entry.until_ms.is_some() {
                continue;
            }
            let mut entry = kept.entry;
            entry.until_ms = Some(now_ms.max(entry.since_ms));
            entry.ended = Some(Ended::Gone);
            let _ = store.put(KIND, &kept.id, &entry);
        }
    }

    /// Writes down since when the entries are whole ([`Horizon`]), where
    /// nothing says it: at the first start that keeps entries, after all of
    /// them were removed, where one went that Mimir did not let go itself,
    /// and after a run that ended without a word. What was before this start
    /// is not known then, and counts as isolated; what begins after it is
    /// judged. An empty folder is never taken for "no pane ever ran
    /// isolated". `left_by_a_run` is what an earlier run left unsaid, which
    /// makes it begin anew by itself; `otherwise` what is said where the
    /// record is not whole and no run says why, `None` at the first start of
    /// all. `false` where the record is not whole now either.
    ///
    /// Whether a run was ever lost goes with it from beginning to beginning
    /// ([`Horizon::lost_before_ms`]). Where the entry that would say so is
    /// missing in a folder that was there (somebody removed it, or a run took
    /// it away and never gave it back), nobody can say: then one was.
    fn begin_the_record(
        &self,
        store: &Store,
        turn: &Turn,
        left_by_a_run: Option<RecordIncomplete>,
        otherwise: Option<RecordIncomplete>,
    ) -> bool {
        let Some(entries) = self.on_disk() else {
            return false;
        };
        // The clock may have been set back, or nobody can say when the record
        // began last: a time of now could be earlier than the one that is
        // there. Said as a file that does not read, until the clock is right
        // or the file is gone.
        if entries.ahead {
            return false;
        }
        if entries.is_whole() && left_by_a_run.is_none() {
            return true;
        }
        // No folder at all is that of the first start; anything else is a
        // record that is not as it has to be, also an empty folder: the one
        // entry of it could not be written (`writing`, finding N2).
        self.known().begun_anew = left_by_a_run.or(otherwise);
        let is_lost = left_by_a_run.is_some()
            || (entries.known_since_ms.is_none() && otherwise.is_some());
        if is_lost || entries.lost_before_ms.is_some() {
            // Until it is written down again, for every session of before.
            let mut known = self.known();
            known.lost_before = Some(u64::MAX);
            known.lost_now = is_lost;
        }
        let now_ms = crate::record_clock::now_ms();
        // Later than every beginning before it, whatever the clock says: by
        // that time another run tells that the count was made anew.
        // Where that does not read, nothing begins (`ahead`).
        let Ok(began) = turn.began() else {
            return false;
        };
        let before = entries.known_since_ms.max(began);
        let since = before.map_or(now_ms, |before| now_ms.max(before.saturating_add(1)));
        // Later than every time an entry names, so that only an entry of the
        // time since can say how it stands with a session of before.
        let lost_now = is_lost.then(|| since.max(entries.latest_ms().saturating_add(1)));
        let lost_before_ms = entries.lost_before_ms.max(lost_now);
        let mut horizon = Horizon {
            known_since_ms: since,
            accounted_ms: now_ms
                .max(entries.accounted_ms)
                .max(entries.removed_ms.unwrap_or(0)),
            entries: 0,
            lost_before_ms,
        };
        // If it cannot be written, the entries stay "not known". Counted
        // once it is there: the file it replaces may have been a damaged one.
        // An old one whose count does not fit must not stay either: the
        // entries of this run could make it fit.
        if !turn.begins(since) || store.put(KIND, HORIZON_ID, &horizon).is_err() {
            let _ = store.withdraw(KIND, HORIZON_ID);
            return false;
        }
        horizon.entries = self.on_disk().map_or(0, |entries| entries.files());
        if horizon.entries > 0 && store.put(KIND, HORIZON_ID, &horizon).is_err() {
            let _ = store.withdraw(KIND, HORIZON_ID);
            return false;
        }
        self.known().lost_before = lost_before_ms;
        true
    }

    /// Lets entries go that have ended and mark no session, where there
    /// are more than `most` (`pane_records::MAX_ENTRIES`), the ones that were
    /// over longest ago first, and the notes of entries that went long ago.
    /// Before any goes, the one entry that says up to when entries were
    /// let go is written ([`Horizon`]); if it cannot be, none goes.
    fn prune(&self, store: &Store, turn: &Turn, most: usize) {
        let Some(entries) = self.on_disk() else {
            return;
        };
        if entries.ahead {
            return;
        }
        let going = entries.to_prune(most);
        let Some(latest) = going.iter().map(|(_, over_at)| *over_at).max() else {
            return;
        };
        // Nor where nothing says since when: none is let go over a record
        // that is not known.
        let Some(since) = entries.known_since_ms else {
            return;
        };
        let mut horizon = Horizon {
            known_since_ms: latest.max(since),
            accounted_ms: entries.accounted_ms,
            entries: entries.entries,
            lost_before_ms: entries.lost_before_ms,
        };
        if !turn.begins(horizon.known_since_ms)
            || store.put(KIND, HORIZON_ID, &horizon).is_err()
        {
            return;
        }
        for (id, _) in &going {
            let _ = store.delete(KIND, id);
        }
        // The notes these left are Mimir's own doing. If this is not
        // written, the next start begins the record anew: nothing is taken
        // for whole that is not.
        if let Some(left) = self.on_disk() {
            horizon.accounted_ms = horizon.accounted_ms.max(left.removed_ms.unwrap_or(0));
            horizon.entries = left.files();
            let _ = store.put(KIND, HORIZON_ID, &horizon);
        }
        let _ = store.purge_marks(KIND, crate::store::MARK_AGE_MS);
    }
}
