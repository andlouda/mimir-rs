//! The register of what the user restricted ([`crate::limits::register`])
//! beside the seals of the run: whoever has the seals can ask what it says.
//!
//! It is not among the seals and does not hang on their key. It lives here
//! because it needs what they have: the vault, the one word on whether there
//! is one ([`Reading`]), and the wipe at a lock.
//!
//! # What is kept in memory
//!
//! What the register said when it was last read. While the vault is open that
//! is what it says, until this run writes or looks again ([`Seals::
//! limits_look`]); while it is locked it holds on, as a level does whose seal
//! this run has read. None of it is a secret.
//!
//! # The mark
//!
//! That a register was made stands among the seals ([`MARK_KIND`]). A vault
//! of format 2 cannot tell one that was taken away from one never made; the
//! mark does. It is made only once what was written read back as it was
//! meant ([`Seals::make_limits`]). Without it, and without a register, what
//! the entries and seals of before say holds alone, as it did before there
//! was a register: nothing of them goes when it is made.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::json;

use super::beside::{split, Beside, Now};
use super::{lock, read_kept, Inner, Kept as KeptSeals, Opened, Reading, SealVault, Seals};
use crate::limits::moved;
use crate::limits::register::{Kept, Moment, NotKept, Register, Word, LIMITS_NAME};
use crate::limits::{Limits, Place, Take};
use crate::store::Store;

/// The kind and the id of the seal that says that the register was made. No
/// entry of the store belongs to it.
const MARK_KIND: &str = "limits";
const MARK_ID: &str = "moved";

/// What the log calls it that what was restricted beside the vault is not
/// what Mimir wrote; one of [`crate::audit::VAULT_ACTIONS`].
pub const LIMITS_LOST: &str = "vault_limits_lost";

/// What the register says right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InForce {
    /// There is none, or this run never read it ([`Seals::limits_told`]): the
    /// entries and seals of before say it alone.
    Nothing,
    /// This, and what they say: the stricter of the two holds.
    Is(Arc<Limits>),
    /// It was made and does not read, or it was written since this run read it
    /// and the vault is locked: the strictest holds.
    Unreadable,
}

/// The register of a run and what it said last.
pub(super) struct Held {
    register: Register,
    /// Where the vault cannot keep it ([`super::beside`]).
    pub(super) beside: Beside,
    /// What a vault that is about to end restricts; it counts where there is
    /// none.
    draft: Beside,
    /// The draft of this end is written ([`Seals::limits_draft`]).
    drafted: AtomicBool,
    last: Mutex<Last>,
}

struct Last {
    said: InForce,
    /// The last one that read, for a register made anew.
    known: Option<Arc<Limits>>,
    /// Whether this run looked at all: without it "nothing" is not believed.
    told: bool,
    /// Nothing was written and the vault was not locked since.
    fresh: bool,
    /// The one of the secret when it was read ([`SealVault::stamp`]).
    stamp: Option<String>,
}

impl Last {
    fn never() -> Self {
        Self {
            said: InForce::Nothing,
            known: None,
            told: false,
            fresh: false,
            stamp: None,
        }
    }

    /// While the vault is locked: what was read holds on as long as nobody
    /// wrote it since. Another window may have restricted something, and this
    /// one cannot read what.
    fn while_locked(&self, stamp: &Option<String>) -> InForce {
        if self.told && self.stamp != *stamp {
            InForce::Unreadable
        } else {
            self.said.clone()
        }
    }
}

impl Held {
    pub(super) fn new(vault: Arc<dyn SealVault>) -> Self {
        Self {
            register: Register::new(vault),
            beside: Beside::new(),
            draft: Beside::of_the_end(),
            drafted: AtomicBool::new(false),
            last: Mutex::new(Last::never()),
        }
    }

    /// The vault locked: what was read holds on, and is read again when it
    /// opens.
    pub(super) fn stale(&self) {
        lock(&self.last).fresh = false;
    }

    /// The user ended the vault, and the register with it.
    pub(super) fn ended(&self) {
        self.register.forget();
        *lock(&self.last) = Last::never();
    }

    pub(super) fn use_store(&self, store: &Arc<Store>) {
        self.beside.use_store(store);
        self.draft.use_store(store);
    }
}

impl Inner {
    /// Whether there is something of the register that does not read, where
    /// nothing says whether it was made: the index does not read either.
    pub(super) fn limits_do_not_read(&self) -> bool {
        let register = &self.limits.register;
        register.read(false) == Kept::Unreadable && !register.is_not_made(false)
    }
}

impl Opened {
    pub(super) fn limits_were_made(&self) -> bool {
        self.has_seal(MARK_KIND, MARK_ID)
    }
}

impl Seals {
    /// What the register says. Quick while nothing changed.
    pub(crate) fn limits(&self) -> InForce {
        let Some(inner) = self.inner.as_ref() else {
            return InForce::Nothing;
        };
        match self.reading() {
            Reading::Unsealed | Reading::Held(_) => InForce::Nothing,
            Reading::Withheld(_) => {
                let stamp = inner.vault.stamp(LIMITS_NAME);
                lock(&inner.limits.last).while_locked(&stamp)
            }
            Reading::Open(opened) => {
                let stamp = inner.vault.stamp(LIMITS_NAME);
                {
                    let last = lock(&inner.limits.last);
                    if last.fresh && last.stamp == stamp {
                        return last.said.clone();
                    }
                }
                read(inner, &opened)
            }
        }
    }

    /// Whether this run knows that there is no register where it says
    /// [`InForce::Nothing`]: it looked while the vault was open, or there is no
    /// vault. "Nothing was read" and "there is nothing" are not the same
    /// (finding H1 of the review of 27 December 2026).
    pub(crate) fn limits_told(&self) -> bool {
        let Some(inner) = self.inner.as_ref() else {
            return true;
        };
        match self.reading() {
            Reading::Unsealed | Reading::Held(_) => true,
            Reading::Open(_) => {
                let _ = self.limits();
                true
            }
            Reading::Withheld(_) => lock(&inner.limits.last).told,
        }
    }

    /// Reads the register again, for a yes that is about to lift something:
    /// another window may have restricted something since the user clicked
    /// ([`Seals::limits_moment`]).
    pub(crate) fn limits_look(&self) {
        if let (Some(inner), Reading::Open(opened)) = (self.inner.as_ref(), self.reading()) {
            let _ = read(inner, &opened);
        }
    }

    /// What a click right now has seen of other windows.
    pub(crate) fn limits_moment(&self) -> Moment {
        self.inner
            .as_ref()
            .map(|inner| inner.limits.register.moment())
            .unwrap_or_default()
    }

    /// Says these words to the register, if there is one that reads. `false`
    /// if the vault did not take them, or another window restricted something
    /// since a word that lifts was clicked; without a register there is
    /// nothing to refuse, and what was there before has them.
    pub(crate) fn limits_say(&self, words: &[Word], clicked: Moment) -> bool {
        self.limits_say_where(words, clicked, true)
    }

    /// Says to the register what an entry or a seal says already: where the
    /// vault does not take it now, that one holds, and the next opening asks
    /// again. Nothing is written beside the vault for it.
    pub(crate) fn limits_take_in(&self, words: &[Word]) {
        let _ = self.limits_say_where(words, Moment::default(), false);
    }

    fn limits_say_where(&self, words: &[Word], clicked: Moment, beside: bool) -> bool {
        let Some(inner) = self.inner.as_ref() else {
            return true;
        };
        if words.is_empty() {
            return true;
        }
        match self.reading() {
            Reading::Open(_) => {}
            Reading::Withheld(_) => {
                if beside {
                    self.limits_say_beside(inner, words);
                }
                return true;
            }
            Reading::Unsealed | Reading::Held(_) => {
                self.limits_from_draft(inner);
                return inner.limits.beside.now() == Now::Nothing
                    || self.limits_beside_says(inner, words);
            }
        }
        match self.limits() {
            InForce::Nothing => {
                return inner.limits.beside.now() == Now::Nothing
                    || self.limits_beside_says(inner, words);
            }
            InForce::Unreadable => {
                if beside {
                    self.limits_say_beside(inner, words);
                }
                return false;
            }
            InForce::Is(_) => {}
        }
        let said = inner.limits.register.say(words, clicked);
        self.limits_look();
        if matches!(said, Err(NotKept::Vault | NotKept::Refused(_))) && beside {
            self.limits_say_beside(inner, words);
        }
        // What still waits beside the vault is lifted with it.
        let lifts = words.iter().any(|word| matches!(word, Word::Give(_)));
        let refused = matches!(said, Err(NotKept::Overtaken | NotKept::Vault));
        if !refused && lifts && inner.limits.beside.now() != Now::Nothing {
            return self.limits_beside_says(inner, words);
        }
        // Where there is no room for a session the register bounds nothing
        // in it, and its entries hold alone.
        !matches!(said, Err(NotKept::Overtaken | NotKept::Vault))
    }

    /// The store the register beside the vault lies in ([`super::beside`]).
    pub(crate) fn limits_place(&self, store: &Arc<Store>) {
        if let Some(inner) = self.inner.as_ref() {
            inner.limits.use_store(store);
        }
    }

    /// What holds beside the register of the vault, or without a vault since
    /// one ended: it can only make a session stricter.
    pub(crate) fn limits_beside(&self) -> Vec<Arc<Limits>> {
        let Some(inner) = self.inner.as_ref() else {
            return Vec::new();
        };
        let draft = self
            .has_no_vault()
            .then(|| inner.limits.draft.now().limits())
            .flatten();
        let beside = inner.limits.beside.now().limits();
        beside.into_iter().chain(draft).map(Arc::new).collect()
    }

    pub(super) fn has_no_vault(&self) -> bool {
        matches!(
            self.reading(),
            Reading::Unsealed | Reading::Held(_) | Reading::Withheld(super::SealState::Gone)
        )
    }

    /// There is no vault any more: the draft of its end is what is kept
    /// beside it from now on, with what was there already.
    pub(super) fn limits_from_draft(&self, inner: &Inner) {
        let Some(mut limits) = inner.limits.draft.now().limits() else {
            return;
        };
        if let Some(beside) = inner.limits.beside.now().limits() {
            if limits.take(&Take::AsWell(Box::new(beside))).is_err() {
                limits = Limits::after_a_loss();
            }
        }
        // One that could not be written goes on counting as the draft.
        if inner.limits.beside.replace(&limits) {
            let _ = inner.limits.draft.clear();
        }
    }

    /// Whether what was restricted was lost and is not given anew: every
    /// session the user did not raise since is at the lowest level.
    pub(crate) fn limits_lost(&self) -> bool {
        let in_vault = matches!(self.limits(), InForce::Is(kept) if kept.is_rebuilt());
        in_vault || self.limits_beside().iter().any(|kept| kept.is_rebuilt())
    }

    /// Whether a register beside the vault was found, since this was last
    /// asked, that is not what Mimir wrote: for the log.
    pub fn take_limits_lost(&self) -> bool {
        self.inner.as_ref().is_some_and(|inner| {
            let draft = self.has_no_vault() && inner.limits.draft.take_found();
            inner.limits.beside.take_found() || draft
        })
    }

    /// The log did not take it: it is found again at the next look.
    pub fn give_back_limits_lost(&self) {
        if let Some(inner) = self.inner.as_ref() {
            inner.limits.beside.give_back_found();
        }
    }

    /// A highest level the vault does not take now is kept beside it.
    fn limits_say_beside(&self, inner: &Inner, words: &[Word]) {
        let levels: Vec<Word> = words
            .iter()
            .filter(|word| matches!(word, Word::Take(Take::AtMost(..))))
            .cloned()
            .collect();
        if !levels.is_empty() {
            let _ = inner.limits.beside.say(&levels);
        }
    }

    /// `false` if something of it could not be written.
    fn limits_beside_says(&self, inner: &Inner, words: &[Word]) -> bool {
        let words: Vec<Word> = words
            .iter()
            .filter(|word| word.is_about_sessions())
            .cloned()
            .collect();
        words.is_empty() || inner.limits.beside.say(&words) != Err(NotKept::Vault)
    }

    /// Takes what is kept beside the vault into its register. Nothing while the
    /// vault is not open, has no register yet or does not take it: then it
    /// holds on beside.
    ///
    /// `made_now`: the register was made at this opening, for a vault that had
    /// none. It takes everything, also that everything is lost. One that was
    /// there before takes only sessions that are `shown` or that it knows, as
    /// with the notes: a planted file must not fill it, nor set it to "lost"
    /// for good (finding M2 of the review of 27 December 2026).
    pub(crate) fn limits_absorb(&self, made_now: bool, shown: &BTreeSet<Place>) {
        let Some(inner) = self.inner.as_ref() else {
            return;
        };
        let (Reading::Open(_), InForce::Is(kept)) = (self.reading(), self.limits()) else {
            return;
        };
        let held = &inner.limits;
        let take = |limits: Limits| {
            let words = [Word::Take(Take::AsWell(Box::new(limits)))];
            let said = held.register.say(&words, Moment::default());
            self.limits_look();
            said.is_ok()
        };
        // A draft beside a vault is one of an end that did not happen.
        if made_now {
            if let Some(draft) = held.draft.now().limits() {
                if take(draft) {
                    let _ = held.draft.clear();
                }
            }
        }
        match held.beside.now() {
            Now::Nothing => {}
            now if made_now => {
                if now.limits().is_some_and(take) {
                    let _ = held.beside.clear();
                }
            }
            Now::Is(limits) if !limits.is_rebuilt() => {
                let mut known = shown.clone();
                known.extend(kept.places().cloned());
                let (mine, others) = split(&limits, &known);
                if !mine.restricts_sessions() || take(mine) {
                    if others.restricts_sessions() {
                        // Not written again where nothing was taken.
                        if others != limits {
                            let _ = held.beside.replace(&others);
                        }
                    } else {
                        let _ = held.beside.clear();
                    }
                }
            }
            Now::Is(_) | Now::Lost => {}
        }
    }

    /// The vault is about to end: what its register and the seals of before
    /// restrict in any session is written as a draft. Where this run cannot
    /// say what that is, every session is at the lowest level without a set
    /// until the user lifts it. `false` if it could not be written.
    pub(super) fn limits_draft(&self) -> bool {
        let Some(inner) = self.inner.as_ref() else {
            return true;
        };
        let reading = self.reading();
        let old = match &reading {
            Reading::Unsealed | Reading::Held(_) => return true,
            Reading::Open(opened) => Some(crate::access::sealed_limits(opened)),
            Reading::Withheld(_) => self
                .remembered_of(super::LEVEL_KIND)
                .map(|levels| crate::access::sealed_levels(&levels)),
        };
        let kept = match self.limits() {
            InForce::Is(kept) => Some((*kept).clone()),
            // There never was one, and the seals are all there is.
            InForce::Nothing if self.limits_told() => Some(Limits::default()),
            InForce::Nothing | InForce::Unreadable => None,
        };
        let mut limits = Limits::after_a_loss();
        if let Some((mut kept, old)) = kept.zip(old) {
            let old = Box::new(old.as_limits());
            if kept.take(&Take::AsWell(old)).is_ok() {
                limits = kept;
            }
        }
        inner.limits.drafted.store(true, Ordering::SeqCst);
        if limits.restricts_sessions() {
            inner.limits.draft.replace(&limits)
        } else {
            inner.limits.draft.clear()
        }
    }

    /// The vault is gone, at the user's word: its register goes, and the draft
    /// takes its place.
    pub(super) fn limits_leave(&self) {
        let Some(inner) = self.inner.as_ref() else {
            return;
        };
        if matches!(self.reading(), Reading::Unsealed | Reading::Held(_)) {
            return;
        }
        if inner.limits.drafted.swap(false, Ordering::SeqCst) {
            // A click between the draft and the end went into the register.
            let known = lock(&inner.limits.last).known.clone();
            if let Some(known) = known.filter(|known| known.restricts_sessions()) {
                let known = known.only(|_| true);
                let words = [Word::Take(Take::AsWell(Box::new(known)))];
                let _ = inner.limits.draft.say(&words);
            }
        } else {
            let _ = self.limits_draft();
            inner.limits.drafted.store(false, Ordering::SeqCst);
        }
        self.limits_from_draft(inner);
    }

    /// The vault did not end after all (a wrong proof, a log that took
    /// nothing): the draft goes again. It never counted.
    pub fn end_not_done(&self) {
        if let Some(inner) = self.inner.as_ref() {
            inner.limits.drafted.store(false, Ordering::SeqCst);
            let _ = inner.limits.draft.clear();
        }
    }

    /// Whether the register of this open vault was made.
    pub(crate) fn limits_marked(&self) -> bool {
        matches!(self.reading(), Reading::Open(opened) if opened.limits_were_made())
    }

    /// Makes the register from what the entries and seals of before say,
    /// where there never was one: written, read back from the vault, and
    /// marked only if it says all of that. Nothing of before is touched, so
    /// a break at any point leaves it in force alone, and the next opening
    /// does it again. `true` if the register stands and is marked.
    ///
    /// Bar lists that do not fit into a secret stay with their entries, the
    /// longest first.
    pub(crate) fn make_limits(&self, first: &moved::Old) -> bool {
        let (Some(inner), Reading::Open(opened)) = (self.inner.as_ref(), self.reading()) else {
            return false;
        };
        if opened.limits_were_made() {
            return false;
        }
        let register = &inner.limits.register;
        if register.is_not_made(false) {
            let mut first = first.clone();
            loop {
                match register.make(&first.as_limits(), false) {
                    Ok(()) => break,
                    Err(NotKept::Refused(_)) if first.drop_longest_bar() => {}
                    Err(_) => {
                        inner.limits.stale();
                        return false;
                    }
                }
            }
            let stands = match register.read(false) {
                Kept::Is(kept) => first.is_kept_in(&kept),
                Kept::Never | Kept::Unreadable => false,
            };
            inner.limits.stale();
            if !stands {
                return false;
            }
        }
        // One that is there without its mark: the run that made it broke off,
        // or the seals were made anew since.
        matches!(register.read(false), Kept::Is(_))
            && self.seal(MARK_KIND, MARK_ID, &json!({"v": 1}), false)
    }

    /// Whether the register was made and does not read, looked at without
    /// keeping anything of it.
    pub(super) fn limits_unreadable(inner: &Inner) -> bool {
        match read_kept(inner.vault.as_ref()) {
            KeptSeals::Read(opened) => {
                let made = opened.limits_were_made();
                let register = &inner.limits.register;
                register.read(made) == Kept::Unreadable && !register.is_not_made(made)
            }
            _ => false,
        }
    }

    /// Writes the register anew over one that does not read, from what the
    /// seals of before keep and what this run read of it last, whichever is
    /// stricter. Called with the proof of [`Seals::start_anew`].
    ///
    /// Of its two secrets one may read still: it stays as it is. Where the
    /// levels and sets do not, and this run never read them, nobody knows
    /// what the register alone held: the seals of before lack what went from
    /// them since. Then every session begins with the lowest level and
    /// without a set wherever the seals do not say it, until the user lifts
    /// it ([`Limits::after_a_loss`]; finding M1 of the review of 26 December
    /// 2026: a set that was off came back on by this very click).
    pub(super) fn limits_anew(&self, inner: &Inner) -> bool {
        let Reading::Open(opened) = self.reading() else {
            return false;
        };
        let known = lock(&inner.limits.last).known.clone();
        let sealed = crate::access::sealed_limits(&opened);
        let (sessions, bars) = inner.limits.register.what_reads();
        let remembered = sealed.tightened_by(known.as_deref());
        let sealed_sets_and_bars = sealed.without_levels().tightened_by(known.as_deref());
        let mut limits = match sessions {
            Some(sessions) => sessions.with_bars_of(remembered),
            None if known.is_some_and(|known| !known.is_rebuilt()) => remembered,
            // Of the levels the seals say nothing any more since the register
            // alone is written: one that is there may be older than a click
            // that lowered it.
            None => sealed_sets_and_bars.rebuilt(),
        };
        if let Some(bars) = bars {
            limits = limits.with_bars_of(bars);
        }
        let made = inner.limits.register.make_anew(&limits);
        inner.limits.stale();
        made && self.limits() != InForce::Unreadable
    }
}

/// Reads the register of an open vault and keeps what it says. What does not
/// read is looked at again each time, so that a vault that only failed to
/// answer once does not hold everything back until it locks; if it locks
/// first, that it did not read is what is known.
fn read(inner: &Inner, opened: &Opened) -> InForce {
    // Before the look: what is written meanwhile is read again.
    let stamp = inner.vault.stamp(LIMITS_NAME);
    let made = opened.limits_were_made();
    let register = &inner.limits.register;
    let said = match register.read(made) {
        Kept::Never => InForce::Nothing,
        Kept::Is(limits) => InForce::Is(Arc::new(limits)),
        // The run that made it broke off before there was one.
        Kept::Unreadable if register.is_not_made(made) => InForce::Nothing,
        Kept::Unreadable => InForce::Unreadable,
    };
    // Locked meanwhile: nothing was read, and what was known holds on.
    if said == InForce::Unreadable && !inner.vault.is_open() {
        return lock(&inner.limits.last).while_locked(&stamp);
    }
    {
        let mut last = lock(&inner.limits.last);
        if let InForce::Is(limits) = &said {
            last.known = Some(limits.clone());
        }
        last.fresh = said != InForce::Unreadable;
        last.said = said.clone();
        last.told = true;
        last.stamp = stamp;
    }
    // Asked after it is kept, and never with the lock on it: a lock of the
    // vault tells this copy, and takes that lock (`keep_while_open`).
    if !inner.vault.is_open() {
        inner.limits.stale();
    }
    said
}
