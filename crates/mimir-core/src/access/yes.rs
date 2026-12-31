//! The one way a yes of the user's is written, and the one way a "no" is
//! counted (`docs/SPEC.md`, "Was du nach dem Ja wegnimmst, gilt").
//!
//! **A yes** is written only by who has a [`Yes`], and only
//! [`Gate::yes_in_turn`] makes one: every other window waits, and what they and
//! this one took away was read again in that turn. It never writes an entry in
//! place ([`Gate::put_yes`], [`Gate::place_yes`], [`Gate::end_yes`]): it writes
//! a draft that holds nowhere, looks at the mark once, makes the seal, and puts
//! the draft in the place of the entry in one step (`crate::store::Prepared`).
//! Only after that comes whatever lifts something or remembers it.
//!
//! **A "no"** never needs the turn. [`State::took_away`] counts it and hands an
//! [`Untold`], which only [`Gate::tell`] takes: so no "no" stays unknown to the
//! other windows, and none leaves a draft of a yes behind. It is counted, in
//! force in memory and told before anything waits for a lock (`Gate::mark`), and
//! only then reads the entry it takes away. So it may come in the middle of a
//! yes, from here or from a window that has no turn, and it wins in every order:
//! the yes sees its mark, or the draft is gone when it is to be put in its
//! place, or the "no" reads what the yes had written by then. Taking a yes back
//! is to remove its draft; what stood there before was never touched.
//!
//! A run that ends in the middle leaves the entry of before. If the seal was
//! made already, `Gate::settle_drafts` finishes the step.
//!
//! Where the mark of a "no" cannot be written, no yes is ([`LaterNo::works`]).
//! Whatever keeps this one or every one from being written is told
//! (`super::why_void`, `super::held_up`).
//!
//! [`LaterNo::works`]: crate::seal::beside::later_no::LaterNo::works
//!
//! The order of the locks: `switching`, `kept`, the turn of all windows, then
//! what the vault and the logs have (`crate::turns`). Never with `state` locked.

use mimir_proto::control::Level;
use serde::Serialize;
use serde_json::Value;

use super::at_click::Seen;
use super::why_void::{Void, VoidReason};
use super::{live_value, Gate, State, UserChange, BAR_KIND, DANGER_KIND, PANE_LEVEL_KIND};
use crate::limits::register::Moment;
use crate::seal::beside::{Alone, Waits};
use crate::seal::limits::InForce;
use crate::seal::Reading;
use crate::store::{Prepared, Store};

/// What a seal only ever restricts by: taking it back would give. Where a yes to
/// one of these comes to nothing the seal of before is made again, and until
/// then the entry and the seal hold together, the stricter of the two.
const HOLDS_BACK_BY_ITS_SEAL: [&str; 3] = [BAR_KIND, DANGER_KIND, PANE_LEVEL_KIND];

/// Whether there is an entry that is not deleted. One that does not read is
/// taken for one.
fn is_entry(store: &Store, kind: &str, id: &str) -> bool {
    match store.get::<Value>(kind, id) {
        Ok(entry) => entry.is_some_and(|entry| entry.deleted.is_none()),
        Err(_) => true,
    }
}

/// A yes of the user's that may be written now: every other window waits, and
/// nobody took anything away since the click.
#[derive(Debug, Clone, Copy)]
pub(super) struct Yes<'a> {
    alone: Alone<'a>,
    /// What the user had taken away when they clicked, here and elsewhere.
    seen: Seen,
}

impl Yes<'_> {
    /// Whether the user took nothing away in this window since. Asked with the
    /// state locked, in the one look with whatever of it the yes changes: a
    /// "no" waits for no yes, so it may come at any moment.
    pub(super) fn is_last_in(self, state: &State) -> bool {
        state.takes == self.seen.takes
    }

    /// The moment of the click, for a word that lifts something in a register:
    /// whoever says one has a yes.
    pub(super) fn clicked(self) -> Moment {
        self.seen.elsewhere
    }
}

/// A "no" that is counted here and that no other window knows of yet.
#[derive(Debug)]
#[must_use = "the other windows have to hear of it: Gate::tell"]
pub(super) struct Untold(());

impl Untold {
    /// It is about nothing but this window: no other one hears of it.
    pub(super) fn stays_here(self) {}
}

impl State {
    /// The user took something away, whatever it is and also where nothing
    /// was there to take: every yes that still waits for its turn is void, here
    /// and, once it is told ([`Gate::tell`]), in every other window.
    pub(super) fn took_away(&mut self) -> Untold {
        self.takes = self.takes.wrapping_add(1);
        Untold(())
    }
}

impl Gate {
    /// The user took something away: counted, and told. Waits for nobody. Never
    /// with the state locked.
    pub(super) fn say_no(&self) {
        let untold = self.state().took_away();
        self.tell(untold);
    }

    /// Tells the other windows, and takes the drafts of every yes away
    /// ([`LaterNo::say`]). One small file, without the turn; never with the
    /// state locked, and before the entry is read that the "no" is about.
    ///
    /// [`LaterNo::say`]: crate::seal::beside::later_no::LaterNo::say
    pub(super) fn tell(&self, _: Untold) {
        let store = self.store();
        self.later_no.say(store.as_ref());
    }

    /// The turn of all windows at what the store keeps
    /// (`crate::seal::beside`), for a "no" as a whole. Waits for a moment at
    /// most, for the window stands still meanwhile, and then the step goes on
    /// without: a "no" is written all the same. Called with the turn at the disk
    /// ([`Gate::kept_turn`]).
    ///
    /// It is no yes that is waited for: none can be put in its place any more
    /// ([`Gate::tell`]). But a "no" that reads an entry and writes it with less
    /// in it could write over the "no" another window writes there right now.
    pub(super) fn all_windows<T>(&self, step: impl FnOnce(Option<Alone<'_>>) -> T) -> T {
        self.waiting_for_all(Waits::Briefly, step)
    }

    /// The same for the click of a change. One that deletes entries no "no" ever
    /// writes again (a rule, the switch of a pane) waits for nobody. A set is
    /// none of these: another window may be taking a rule out of it. One whose
    /// word no register takes waits for the same moment, and if the turn does not
    /// come the word is kept beside the vault as well (`Gate::restrict`), which
    /// another "no" cannot write over.
    pub(super) fn all_windows_for<T>(
        &self,
        change: &UserChange,
        step: impl FnOnce(Option<Alone<'_>>) -> T,
    ) -> T {
        let by_its_entry = match change {
            // Auto mode is in the memory of this window alone.
            UserChange::RuleRemoved(_)
            | UserChange::SimpleCommands { .. }
            | UserChange::AutoMode { .. }
            | UserChange::AutoModeAllOff
            | UserChange::Talking { .. } => return step(None),
            UserChange::PaneLevel { highest, .. } => *highest < Level::Run,
            UserChange::PaneSet { .. } | UserChange::BarRuleAdded { .. } => true,
            // Its choice of sets is made empty.
            UserChange::Isolated { .. } => true,
            _ => false,
        };
        let waits = if by_its_entry && self.seals().limits() == InForce::Nothing {
            Waits::OnceBriefly
        } else {
            Waits::Briefly
        };
        self.waiting_for_all(waits, step)
    }

    /// The same for what waits for a few seconds, but no longer than nobody in
    /// this window says no: a "no" waits for the turn at the disk, and the window
    /// with it. `takes` is how often one was said before ([`Seen::takes`]).
    pub(super) fn all_windows_unless_a_no<T>(
        &self,
        takes: u64,
        step: impl FnOnce(Option<Alone<'_>>) -> T,
    ) -> T {
        self.waiting_for_all(Waits::While(&|| self.state().takes == takes), step)
    }

    fn waiting_for_all<T>(&self, waits: Waits<'_>, step: impl FnOnce(Option<Alone<'_>>) -> T) -> T {
        let store = self.store();
        self.later_no.turn(store.as_ref(), waits, step)
    }

    /// Looks at what other windows took away and no register holds. Not with
    /// the state locked: it reads three small files.
    pub(super) fn hear_of_others(&self) {
        let clients = self.client_nos.overtaken();
        let nos = self.later_no.heard(self.store().as_ref());
        let mut state = self.state();
        // Another thread may have looked later and be here first.
        state.clients_heard = state.clients_heard.max(clients);
        state.nos_heard = state.nos_heard.max(nos);
    }

    /// Whether the user took anything away since `seen`, in this window or in
    /// another one, wherever that one keeps it: in the vault, or beside it. The
    /// one question before anything that gives is written; asked in the turn of
    /// all windows (finding M1 of the review of `w-p1c`: a "no" beside the vault
    /// was not counted, and a yes from before it lifted it).
    fn was_overtaken(&self, seen: Seen) -> bool {
        // What another window took away is known only once it was read.
        self.seals().limits_look();
        self.hear_of_others();
        let now = self.state().seen();
        if let Some(void) = Void::between(seen, now) {
            self.yes_is_void(void);
        }
        now != seen
    }

    /// The user took something away in this window since the yes: found in a
    /// look at the state that is over by now.
    pub(super) fn yes_is_overtaken_here(&self, yes: Yes<'_>) {
        let (seen, now) = (yes.seen.takes, self.state().takes);
        self.yes_is_void(Void::from(VoidReason::TakenHere).counted(seen, now));
    }

    /// Does a step that gives, in the turn of all windows and only if the user
    /// took nothing away since `seen`. `None`, and nothing done, otherwise, and
    /// where another program holds that turn ([`Gate::take_void`] says which).
    /// Called with the turn at the disk ([`Gate::kept_turn`]).
    pub(super) fn yes_in_turn<T>(&self, seen: Seen, step: impl FnOnce(Yes<'_>) -> T) -> Option<T> {
        self.all_windows_unless_a_no(seen.takes, |alone| {
            let Some(alone) = alone else {
                self.yes_got_no_turn(seen);
                return None;
            };
            // Where no "no" could be told, nobody knows whether there was one.
            if let Err(why) = self.later_no.works(self.store().as_ref(), alone) {
                self.yes_lacks_its_marks(why);
                return None;
            }
            if self.was_overtaken(seen) {
                return None;
            }
            Some(step(Yes { alone, seen }))
        })
    }

    /// Does the one write of a change that gives a right, unless the user
    /// took something away since `seen` takings had been begun: then
    /// nothing is written, and the answer is `None`.
    ///
    /// The turn at the disk makes the question and the write one step
    /// against a click ([`Gate::begin`] holds the same turn): either the
    /// click comes first and is seen here, or it comes after and takes away
    /// what was written. The turn of all windows does the same against a click
    /// in another one. `write` writes the entry and makes its seal, so
    /// that a click never falls between the two and has the seal made over
    /// what it has just taken away (finding E6 of the third review of 24
    /// December 2026); never the log, which may keep a writer waiting.
    ///
    /// What was restricted in another window since then counts as well: the
    /// register is read again for it. And what the write lifts in the
    /// entries of before is lifted in the register with it, by nothing else
    /// than this click (`super::limits`).
    pub(super) fn gives<T>(&self, seen: Seen, write: impl FnOnce(Yes<'_>) -> T) -> Option<T> {
        let turn = self.kept_turn();
        let done = self.yes_in_turn(seen, |yes| {
            let before = self.old_limits();
            let written = write(yes);
            self.lift_with(before, seen.elsewhere);
            written
        });
        drop(turn);
        self.log_of_yeses();
        done
    }

    /// The same for a yes of several steps that puts back what it changed where
    /// one of them fails (`false`): then nothing is lifted in the register
    /// either, also where a seal of before went on the way.
    pub(super) fn gives_whole(&self, seen: Seen, write: impl FnOnce(Yes<'_>) -> bool) -> bool {
        let turn = self.kept_turn();
        let done = self.yes_in_turn(seen, |yes| {
            let before = self.old_limits();
            let done = write(yes);
            if done {
                self.lift_with(before, seen.elsewhere);
            }
            done
        });
        drop(turn);
        self.log_of_yeses();
        done == Some(true)
    }

    /// What an entry says, if it counts right now.
    pub(super) fn counting(&self, store: &Store, kind: &str, id: &str) -> Option<Value> {
        let there = self.seals().reading().entry(store, kind, id);
        there.ok().flatten()?.counted().cloned()
    }

    /// Whether an entry still says and counts as it did (`read`,
    /// [`Gate::counting`]) when a yes made something new from it. Asked in the
    /// turn of all windows, before the write: a "no" whose mark was there at the
    /// click may have changed the entry only after it was read, and the yes
    /// would bring back what it took (finding A1 of the review of `w-gv4`).
    pub(super) fn still_says(&self, store: &Store, kind: &str, id: &str, read: &Value) -> bool {
        self.counting(store, kind, id).as_ref() == Some(read)
    }

    /// Writes an entry that gives, with its seal: the draft, a look at the mark,
    /// the seal, and the draft in the place of the entry. `true` if it counts
    /// now. Otherwise what stood there stands as it was and counts as it did,
    /// and nothing is left of the yes.
    pub(super) fn put_yes<T: Serialize>(
        &self,
        yes: Yes<'_>,
        store: &Store,
        kind: &str,
        id: &str,
        written: &T,
    ) -> bool {
        let Ok(content) = serde_json::to_value(written) else {
            self.yes_is_void(VoidReason::EntryNotWritten);
            return false;
        };
        let before = self.counting(store, kind, id);
        let Some(ready) = self.stored(store.prepare(kind, id, Some(&content))) else {
            return false;
        };
        if !self.stands(yes) {
            store.forget_prepared(&ready);
            return false;
        }
        let is_sealed = self.make_seal(kind, id, &content);
        if !is_sealed {
            self.seal_is_missing();
        }
        if is_sealed && self.put_draft(yes, store, &ready) {
            return true;
        }
        store.forget_prepared(&ready);
        let reading = self.seals().reading();
        // Without a new seal, or a note that stands for one, nothing changed.
        let is_as_before = !is_sealed
            && (matches!(reading, Reading::Withheld(_))
                || before
                    .as_ref()
                    .is_none_or(|before| reading.vouches_for(kind, id, before)));
        if !is_as_before {
            self.seal_as_before(store, kind, id, before.as_ref());
        }
        false
    }

    /// The same for an entry whose seal is made in another way, or that needs
    /// none: what a seal keeps goes back into the store, or a note says a level
    /// beside the register.
    pub(super) fn place_yes(
        &self,
        yes: Yes<'_>,
        store: &Store,
        kind: &str,
        id: &str,
        content: &Value,
    ) -> bool {
        let ready = self.stored(store.prepare(kind, id, Some(content)));
        ready.is_some_and(|ready| self.place_draft(yes, store, &ready))
    }

    /// Deletes an entry whose end gives, in the same way: its deletion mark is
    /// the draft. Its seal is the caller's. `true` if it is gone, also if it was.
    pub(super) fn end_yes(&self, yes: Yes<'_>, store: &Store, kind: &str, id: &str) -> bool {
        if !is_entry(store, kind, id) {
            return true;
        }
        let ready = self.stored(store.prepare(kind, id, None));
        ready.is_some_and(|ready| self.place_draft(yes, store, &ready))
    }

    /// The same with its seal. `true` if the entry was there and is gone now.
    pub(super) fn end_yes_with_seal(
        &self,
        yes: Yes<'_>,
        store: &Store,
        kind: &str,
        id: &str,
    ) -> bool {
        let was_there = is_entry(store, kind, id);
        self.is_gone_with_seal(yes, store, kind, id) && was_there
    }

    /// The same, `true` if both are gone, whatever was there. The seal goes
    /// before the entry: one that stayed behind would make a copy put back count
    /// again. But only after the look at the mark, with the draft in place; and
    /// where a "no" takes that draft away, the entry gets the seal of before
    /// again, or waits again if it did (finding B3 of the review of `w-gv4`: it
    /// was left without its seal, unsaid).
    pub(super) fn is_gone_with_seal(
        &self,
        yes: Yes<'_>,
        store: &Store,
        kind: &str,
        id: &str,
    ) -> bool {
        let seals = self.seals();
        let unseal = || {
            let is_gone = seals.unseal(kind, id);
            if !is_gone {
                self.seal_is_missing();
            }
            is_gone
        };
        if !is_entry(store, kind, id) {
            return self.stands(yes) && unseal();
        }
        let reading = seals.reading();
        // What the seal keeps holds, whatever the entry says by now.
        let kept = match &reading {
            Reading::Open(opened) => opened.kept_of(kind, id),
            _ => None,
        };
        let before = kept.or_else(|| self.counting(store, kind, id));
        let waited = matches!(&reading, Reading::Held(held) if held.has(kind, id));
        let Some(ready) = self.stored(store.prepare(kind, id, None)) else {
            return false;
        };
        if !self.stands(yes) || !unseal() {
            store.forget_prepared(&ready);
            return false;
        }
        if self.put_draft(yes, store, &ready) {
            return true;
        }
        store.forget_prepared(&ready);
        if waited {
            // In this run in any case.
            let entry = vec![(kind.to_owned(), id.to_owned())];
            let _ = self.store().is_some_and(|store| seals.hold(&store, entry));
        } else {
            // One the vault does not take waits on the page "AI", and the entry
            // holds until then.
            self.seal_as_before(store, kind, id, before.as_ref());
        }
        false
    }

    fn place_draft(&self, yes: Yes<'_>, store: &Store, ready: &Prepared) -> bool {
        if !self.stands(yes) {
            store.forget_prepared(ready);
            return false;
        }
        self.put_draft(yes, store, ready)
    }

    /// The last step of a yes. `false` if a "no" took the draft away, or if the
    /// disk does not take it.
    fn put_draft(&self, yes: Yes<'_>, store: &Store, ready: &Prepared) -> bool {
        match self.stored(store.put_in_place(ready)) {
            Some(true) => {
                self.misses.is_written();
                true
            }
            Some(false) => {
                self.yes_lost_its_draft(yes.seen);
                false
            }
            None => false,
        }
    }

    /// A yes came to nothing after its seal was made: the entry has the one of
    /// `before` again, what it said and counted by then. If it says something
    /// else by now, or there was none, the seal goes.
    ///
    /// What a seal holds back is held back again whatever the entry says.
    fn seal_as_before(&self, store: &Store, kind: &str, id: &str, before: Option<&Value>) {
        let seals = self.seals();
        let holds_back = HOLDS_BACK_BY_ITS_SEAL.contains(&kind);
        let is_there = |before: &Value| live_value(store, kind, id).as_ref() == Some(before);
        if let Some(before) = before.filter(|before| holds_back || is_there(before)) {
            // Looked at once more: a "no" may be taking it away right now.
            if self.make_seal(kind, id, before) && (holds_back || is_there(before)) {
                return;
            }
        }
        // Beside a seal of the yes the entry holds as well, and less is given.
        if !holds_back && !seals.take_back(kind, id) {
            self.misses.is_not_taken_back();
        }
    }

    /// Seals an entry that is there already, as the user saw and confirmed it:
    /// `written`, never what the store holds a moment later
    /// (`Seals::seal_written`). `true` if it counts now. The seal is the whole
    /// yes, so a "no" about this very entry needs nothing of it: it deletes or
    /// changes the entry, and the seal does not fit any more. Any other "no"
    /// is looked for before the seal is made and after it.
    ///
    /// If one came meanwhile the seal goes again, or without a vault the note
    /// that stands for it: the entry waits on the page "AI" as before.
    pub(super) fn seal_yes<T: Serialize>(
        &self,
        yes: Yes<'_>,
        kind: &str,
        id: &str,
        written: &T,
    ) -> bool {
        if !self.stands(yes) {
            return false;
        }
        if !self.make_seal(kind, id, written) {
            self.seal_is_missing();
            return false;
        }
        if self.stands(yes) || HOLDS_BACK_BY_ITS_SEAL.contains(&kind) {
            self.misses.is_written();
            return true;
        }
        let seals = self.seals();
        let is_gone = seals.take_back(kind, id);
        let waits = matches!(seals.reading(), Reading::Held(_))
            && self
                .store()
                .is_some_and(|store| seals.hold(&store, vec![(kind.to_owned(), id.to_owned())]));
        if !is_gone && !waits {
            self.misses.is_not_taken_back();
        }
        false
    }

    /// Whether nobody said no since this yes began, in any window, nor has one
    /// that could not be told. Asked once the draft is there, or right before
    /// something that gives without one.
    pub(super) fn stands(&self, yes: Yes<'_>) -> bool {
        self.hear_of_others();
        if self.later_no.is_held_back(self.store().as_ref(), yes.alone) {
            self.yes_is_void(VoidReason::MarksLock);
            return false;
        }
        let (takes, nos) = {
            let state = self.state();
            (state.takes, state.nos_heard)
        };
        // Only these two: what a register and the clients say is asked with the
        // write itself.
        let now = Seen {
            takes,
            nos,
            ..yes.seen
        };
        let void = Void::between(yes.seen, now);
        let stands = void.is_none();
        if let Some(void) = void {
            self.yes_is_void(void);
        }
        stands
    }

    /// Seals an entry that gives nothing: one that takes, one that says what
    /// its seal said already, or one that means nothing yet. What gives has a
    /// [`Yes`] ([`Gate::seal_yes`]).
    pub(super) fn seal_no<T: Serialize>(&self, kind: &str, id: &str, written: &T) -> bool {
        self.make_seal(kind, id, written)
    }

    /// For those above alone.
    fn make_seal<T: Serialize>(&self, kind: &str, id: &str, written: &T) -> bool {
        let seals = self.seals();
        match seals.reading() {
            Reading::Unsealed => true,
            Reading::Withheld(_) => false,
            // Without a vault: written whole by the user now, it waits no
            // longer, with what it says.
            Reading::Held(_) | Reading::Open(_) => serde_json::to_value(written)
                .is_ok_and(|content| seals.seal_written(kind, id, &content)),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use mimir_proto::control::{PaneInfo, Tool};
    use serde_json::json;

    use super::super::{Carried, Confirmation, Executor, Refusal, Reply, VoidReason, RULE_KIND};
    use super::*;
    use crate::audit::{AuditEntry, AuditError, AuditSink};

    struct Log;

    impl AuditSink for Log {
        fn record(&self, _entry: &AuditEntry) -> Result<(), AuditError> {
            Ok(())
        }
    }

    /// The window is asked nothing here.
    struct Window;

    impl Executor for Window {
        fn panes(&self) -> Reply<'_, Result<Vec<PaneInfo>, Refusal>> {
            Box::pin(async { Ok(Vec::new()) })
        }

        fn carry_out(&self, _tool: Tool) -> Reply<'_, Result<Carried, Refusal>> {
            Box::pin(async { Ok(Carried::Done) })
        }

        fn confirm(&self, _question: Confirmation) -> Reply<'_, bool> {
            Box::pin(async { false })
        }
    }

    /// Something takes the draft of a yes away right before it is put in its
    /// place, without a mark. Fails if the entry is written, or if that has no
    /// reason of its own; the third time in a row it is no coincidence.
    #[test]
    fn a_draft_that_is_gone_is_no_entry_and_says_so() {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(directory.path()).unwrap());
        let gate = Gate::with_clock(Arc::new(Window), Arc::new(Log), || 1_000_000);
        gate.use_store(store.clone(), directory.path().to_owned());
        let id = "aa11aa11aa11aa11aa11aa11aa11aa11";
        let reasons = [
            VoidReason::DraftGone,
            VoidReason::DraftGone,
            VoidReason::MarksChange,
        ];
        for reason in reasons {
            gate.a_yes_begins();
            let turn = gate.kept_turn();
            let put = gate.yes_in_turn(gate.clicked().seen, |yes| {
                let ready = store.prepare(RULE_KIND, id, Some(&json!({"tool": "a"})));
                assert!(store.withdraw_prepared());
                gate.put_draft(yes, &store, &ready.unwrap())
            });
            drop(turn);
            assert_eq!(put, Some(false));
            assert!(live_value(&store, RULE_KIND, id).is_none());
            assert_eq!(gate.take_void().map(|void| void.reason), Some(reason));
        }
    }
}
