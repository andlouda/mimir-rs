//! The register of what the user restricted ([`crate::limits::register`])
//! beside the seals of the run: whoever has the seals can ask what it says.
//!
//! It is not among the seals and does not hang on their key. It lives here
//! because it needs what they have: the vault, the one word on whether there
//! is one ([`Reading`]), and the wipe at a lock.
//!
//! # One reading
//!
//! [`Seals::registers`] says all of it at one moment: the register of the
//! vault, whether this run ever looked, and what is kept beside the vault
//! ([`super::beside`]). Whoever decides goes by that, and a session has what
//! all of them allow ([`Registers::most`]).
//!
//! # When a copy in memory counts
//!
//! What this run read last holds on only while it is known to be the last
//! word:
//!
//! - **Vault open:** both files are the ones it was read from ([`stamp_of`]),
//!   or it is read again.
//! - **Locked:** the same, and the note of the last write knows of no later
//!   one. A file another window wrote since cannot be read, and the strictest
//!   holds until the register is read again, also where the older file comes
//!   back ([`Held::when_withheld`]).
//! - **Gone:** there is no file to compare. A note bears witness which write
//!   was the last ([`Seals::write_register`]). It has no key, so it can only
//!   end a copy, and what lies beside, a vault that ended in another window or
//!   a forged end, can only add to one ([`Held::when_gone`]). By the user's
//!   word that the vault is gone, that is all there is for a window that never
//!   read anything; any other one adds what it read, however old
//!   ([`Seals::limits_draft`]).
//! - **"Siegel neu anlegen":** never. Nothing in the vault bears witness, and
//!   what is sealed there is for good.
//!
//! # The mark
//!
//! That a register was made stands among the seals ([`MARK_KIND`]). A vault
//! of format 2 cannot tell one that was taken away from one never made; the
//! mark does. It is made only once what was written read back as it was
//! meant ([`Seals::make_limits`]). Without it, and without a register, what
//! the entries and seals of before say holds alone, as it did before there
//! was a register: nothing of them goes when it is made.

mod end;
mod held;
mod how_kept;
mod readings;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::sync::Arc;

use serde_json::json;

use super::beside::{Now, Said};
use super::{
    lock, read_kept, Inner, Kept as KeptSeals, Opened, Reading, SealState, SealVault, Seals,
};
use crate::limits::moved;
use crate::limits::register::{
    apart, Kept, Moment, NotKept, Revisions, Word, BARS_NAME, LIMITS_NAME,
};
use crate::limits::writes::count_begins;
use crate::limits::{Known, Limits, Place, Take};
use crate::store::Store;
use mimir_proto::control::Level;

pub(super) use held::Held;
use how_kept::Answer;
pub use how_kept::HowKept;
pub(crate) use how_kept::Unsaid;

/// The kind and the id of the seal that says that the register was made. No
/// entry of the store belongs to it.
const MARK_KIND: &str = "limits";
const MARK_ID: &str = "moved";

/// What the log calls it that what was restricted is not known any more, or
/// was changed beside the vault; one of [`crate::audit::VAULT_ACTIONS`].
pub const LIMITS_LOST: &str = "vault_limits_lost";

/// What the register of the vault says right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InForce {
    /// There is none, or this run never read it ([`Registers::told`]): the
    /// entries and seals of before say it alone.
    Nothing,
    /// This, and what they say: the stricter of the two holds.
    Is(Arc<Limits>),
    /// It was made and does not read, or it was written since this run read it
    /// and the vault is not open: the strictest holds.
    Unreadable,
}

/// Everything that says what the user restricted, at one moment. What it says of
/// each thing is in [`readings`].
pub(crate) struct Registers {
    pub(crate) vault: InForce,
    /// Whether this run knows that there is no register in the vault where
    /// it says [`InForce::Nothing`]: it looked while the vault was open, or
    /// there is no vault. "Nothing was read" and "there is nothing" are not
    /// the same (finding H1 of the review of 27 December 2026).
    pub(crate) told: bool,
    beside: Vec<Arc<Limits>>,
    /// The note beside the vault says that the user switched level 1 off. It
    /// counts only where the registers say nothing that is sure.
    level_1_noted_off: bool,
}

impl Registers {
    /// The register of the vault does not read: no session has more than the
    /// lowest level, and no set is on anywhere.
    pub(crate) fn unreadable(&self) -> bool {
        self.vault == InForce::Unreadable
    }

    /// Those that say something; a session has what all of them allow.
    pub(crate) fn all(&self) -> impl Iterator<Item = &Arc<Limits>> {
        let vault = match &self.vault {
            InForce::Is(limits) => Some(limits),
            InForce::Nothing | InForce::Unreadable => None,
        };
        vault.into_iter().chain(&self.beside)
    }

    /// The lowest level any of them says of this session.
    pub(crate) fn said(&self, place: &Place) -> Option<Level> {
        self.all()
            .filter_map(|kept| kept.level_at_most(place))
            .min()
    }

    /// The highest level the session can have by them.
    pub(crate) fn most(&self, place: &Place) -> Level {
        if self.unreadable() {
            return Level::Read;
        }
        self.said(place).unwrap_or(Level::Run)
    }

    /// Whether something of them was lost and is not given anew.
    pub(crate) fn lost(&self) -> bool {
        self.all().any(|kept| kept.is_rebuilt())
    }
}

/// What tells that somebody wrote the register: it is two secrets, and a rule
/// of a bar list is in the second one alone. `None` where there is none.
pub(super) fn stamp_of(vault: &dyn SealVault) -> Option<String> {
    let bars = vault.stamp(BARS_NAME).unwrap_or_default();
    vault
        .stamp(LIMITS_NAME)
        .map(|sessions| format!("{sessions} {bars}"))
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
    /// What all registers say at this moment. What moves from one to another
    /// meanwhile is in at least one of them: into the vault from beside it at
    /// an opening, and the other way at its end.
    pub(crate) fn registers(&self) -> Registers {
        self.registers_while(|| {})
    }

    /// The same; `meanwhile` is what somebody else does between the first look
    /// and the second.
    fn registers_while(&self, meanwhile: impl FnOnce()) -> Registers {
        let Some(inner) = self.inner.as_ref() else {
            return Registers {
                vault: InForce::Nothing,
                told: true,
                beside: Vec::new(),
                level_1_noted_off: false,
            };
        };
        let mut beside = self.limits_beside(inner);
        meanwhile();
        let (vault, told) = self.limits_told(inner);
        for later in self.limits_beside(inner) {
            if !beside.contains(&later) {
                beside.push(later);
            }
        }
        let mut registers = Registers {
            vault,
            told,
            beside: beside.into_iter().map(Arc::new).collect(),
            level_1_noted_off: false,
        };
        if !registers.is_sure() {
            registers.level_1_noted_off = inner.limits.beside.level_1_is_noted_off();
        }
        registers
    }

    /// What the register of the vault says. Quick while nothing changed.
    pub(crate) fn limits(&self) -> InForce {
        self.inner
            .as_ref()
            .map_or(InForce::Nothing, |inner| self.limits_told(inner).0)
    }

    /// The same, and whether this run knows it ([`Registers::told`]).
    fn limits_told(&self, inner: &Inner) -> (InForce, bool) {
        match self.reading() {
            Reading::Unsealed | Reading::Held(_) => (InForce::Nothing, true),
            Reading::Withheld(SealState::Gone) => {
                inner.limits.register.forget();
                inner.limits.when_gone()
            }
            Reading::Withheld(_) => {
                let stamp = stamp_of(inner.vault.as_ref());
                inner.limits.when_withheld(stamp)
            }
            Reading::Open(opened) => {
                let stamp = stamp_of(inner.vault.as_ref());
                {
                    let last = lock(&inner.limits.last);
                    if last.fresh && last.stamp == stamp {
                        return (last.said.clone(), true);
                    }
                }
                read(inner, &opened)
            }
        }
    }

    /// Reads the register again, for a yes that is about to lift something:
    /// another window may have restricted something since the user clicked
    /// ([`Seals::limits_moment`]). And what lies beside the vault: there is
    /// where a window without an open vault says its "no" (finding M1 of the
    /// review of `w-p1c`).
    pub(crate) fn limits_look(&self) {
        if let Some(inner) = self.inner.as_ref() {
            let _ = inner.limits.beside.now();
        }
        if let (Some(inner), Reading::Open(opened)) = (self.inner.as_ref(), self.reading()) {
            let _ = read(inner, &opened);
        }
    }

    /// What a click right now has seen of other windows, in the vault and
    /// beside it. From memory.
    pub(crate) fn limits_moment(&self) -> Moment {
        self.inner
            .as_ref()
            .map(|inner| {
                let beside = inner.limits.beside.overtaken();
                inner.limits.register.moment().with_beside(beside)
            })
            .unwrap_or_default()
    }

    /// Before the first click of a run: what stands beside the vault by then is
    /// no later "no".
    pub(crate) fn limits_look_first(&self) {
        if let Some(inner) = self.inner.as_ref() {
            inner.limits.beside.look_first();
        }
    }

    /// Says these words to the register, if there is one that reads. `false`
    /// if the vault did not take them, or another window restricted something
    /// since a word that lifts was clicked; without a register there is
    /// nothing to refuse, and what was there before has them.
    pub(crate) fn limits_say(&self, words: &[Word], clicked: Moment) -> bool {
        self.limits_lift(words, clicked).is_ok()
    }

    /// The same, with why nothing was lifted.
    pub(crate) fn limits_lift(&self, words: &[Word], clicked: Moment) -> Result<(), Unsaid> {
        let unsaid = self.limits_say_where(words, clicked, true).unsaid;
        unsaid.map_or(Ok(()), Err)
    }

    /// Says to the register what an entry or a seal says already: where the
    /// vault does not take it now, that one holds, and the next opening asks
    /// again. Nothing is written beside the vault for it. `stays`: the entry
    /// or the seal is not going to be tidied away, so another window has it as
    /// well, and nothing has to bear witness to the write: the opening that
    /// makes the register leaves every file as it is.
    pub(crate) fn limits_take_in(&self, words: &[Word], stays: bool) {
        if words.is_empty() {
            return;
        }
        let Some(inner) = self.inner.as_ref() else {
            return;
        };
        if stays
            && matches!(
                (self.reading(), self.limits()),
                (Reading::Open(_), InForce::Is(_))
            )
        {
            let _ = inner.limits.register.say(words, Moment::default());
            self.limits_look();
        } else {
            let _ = self.limits_say_where(words, Moment::default(), false);
        }
    }

    /// Where a word goes: into the register of an open vault that has one,
    /// and otherwise beside the vault, if anything is kept there or `beside`
    /// says that this word has to be. For [`Seals::limits_say_where`] alone.
    fn limits_say_there(&self, words: &[Word], clicked: Moment, beside: bool) -> Answer {
        let answer = |unsaid, kept| Answer { unsaid, kept };
        let Some(inner) = self.inner.as_ref() else {
            // No vault and no place beside it.
            return answer(None, HowKept::ThisRunOnly);
        };
        if words.is_empty() {
            return answer(None, HowKept::Sealed);
        }
        let held = &inner.limits;
        // Where it is not to be, the entry or the seal it came from has it.
        let say_beside = || {
            if beside {
                held.say_beside(words)
            } else {
                HowKept::Noted
            }
        };
        let reading = self.reading();
        let vault = match reading {
            Reading::Open(_) => self.limits(),
            // What lifts has no effect here: nothing can be given.
            Reading::Withheld(_) => return answer(None, say_beside()),
            Reading::Unsealed | Reading::Held(_) => InForce::Nothing,
        };
        let said = match vault {
            InForce::Nothing => {
                self.limits_from_draft(inner);
                held.beside_says(words, clicked, true)
            }
            InForce::Unreadable => answer(Some(Unsaid::Unreadable), say_beside()),
            InForce::Is(_) => {
                let said = self.write_register(inner, words, clicked);
                let kept = match said {
                    Err(NotKept::Vault | NotKept::Refused(_)) => say_beside(),
                    Ok(()) | Err(NotKept::Overtaken) => HowKept::Sealed,
                };
                match said {
                    Err(NotKept::Overtaken) => return answer(Some(Unsaid::Overtaken), kept),
                    Err(NotKept::Vault) => return answer(Some(Unsaid::Vault), kept),
                    Ok(()) | Err(NotKept::Refused(_)) => {}
                }
                // Where there is no room for a session the register bounds
                // nothing in it, and its entries hold alone. What still waits
                // beside the vault is lifted with it.
                let lifts = words.iter().any(|word| matches!(word, Word::Give(_)));
                let beside = lifts.then(|| held.beside_says(words, clicked, false).unsaid);
                answer(beside.flatten(), kept)
            }
        };
        if said.unsaid.is_none() {
            held.own.lifted(words);
        }
        said
    }

    /// The one way a word gets into the register of the vault. That there is
    /// a later write is noted before it is made
    /// ([`super::beside::Beside::bear_witness`]): a run that breaks off in
    /// between leaves copies that do not count, never an old one that does.
    ///
    /// Nothing here may break off by itself: it stands between the user's
    /// click and what keeps it. Without the turn of all windows only what
    /// restricts among the words is said (`Overtaken` if there was more).
    fn write_register(
        &self,
        inner: &Inner,
        words: &[Word],
        clicked: Moment,
    ) -> Result<(), NotKept> {
        // Each about one of the two secrets, so that both writes are noted.
        let words = &apart(words)[..];
        let held = &inner.limits;
        let beside = &held.beside;
        let changes = match self.limits() {
            InForce::Is(kept) => {
                let mut after = (*kept).clone();
                words.iter().any(|word| word.apply(&mut after).is_err()) || after != *kept
            }
            _ => true,
        };
        let gives = words.iter().any(|word| matches!(word, Word::Give(_)));
        let said = beside.alone(|alone| {
            if alone.is_none() && gives {
                let noes = words.iter().filter(|word| matches!(word, Word::Take(_)));
                let noes: Vec<Word> = noes.cloned().collect();
                if noes.is_empty() {
                    return Err(NotKept::Overtaken);
                }
                if beside.witness().is_ok() {
                    let next = held.register.revisions().after(&noes);
                    beside.bear_witness(next, alone);
                }
                return match held.register.say(&noes, clicked) {
                    Ok(()) | Err(NotKept::Overtaken) => Err(NotKept::Overtaken),
                    // Kept beside the vault then.
                    Err(NotKept::Vault | NotKept::Refused(_)) => Err(NotKept::Vault),
                };
            }
            if !changes {
                return held.register.say(words, clicked);
            }
            let witness = beside.witness();
            let noted = witness.unwrap_or_default();
            let next = held.register.revisions().after(words).or_later(noted);
            // One that does not read ends every copy as it is.
            if witness.is_ok() {
                beside.bear_witness(next, alone);
            }
            let said = held.register.say(words, clicked);
            // What was written, as the vault said it just now. Where the vault
            // did not answer, never below what was noted before: another window
            // may have written it (finding L3 of the review of
            // `9ffe440b..b6881973`).
            let now = held.register.revisions();
            let last = match said {
                Err(NotKept::Vault) if witness.is_err() => return said,
                Err(NotKept::Vault) => now.or_later(noted),
                // Forgotten meanwhile: the vault went.
                _ if now == Revisions::default() => next,
                _ => now.about(words, now.or_later(noted)),
            };
            beside.bear_witness(last, alone);
            said
        });
        self.limits_look();
        said
    }

    /// The store the register beside the vault lies in ([`super::beside`]).
    pub(crate) fn limits_place(&self, store: &Arc<Store>) {
        if let Some(inner) = self.inner.as_ref() {
            inner.limits.use_store(store);
        }
    }

    /// What holds beside the register of the vault: it can only make a session
    /// stricter. The draft first: it moves into the other one.
    fn limits_beside(&self, inner: &Inner) -> Vec<Limits> {
        let draft = self.limits_in_draft(inner);
        let beside = inner.limits.beside.now().limits();
        let waits = inner.limits.own.waiting();
        draft.into_iter().chain(beside).chain(waits).collect()
    }

    /// What the draft restricts, where the vault it was written for is not
    /// there any more: there is none, or a new one that has no register yet.
    /// Nobody took it over yet ([`Seals::limits_from_draft`]), so one after
    /// which the register was written again says nothing that is known.
    fn limits_in_draft(&self, inner: &Inner) -> Option<Limits> {
        let gone = match self.reading() {
            Reading::Unsealed | Reading::Held(_) => false,
            // Whoever knows better has its own copy beside it.
            Reading::Withheld(SealState::Gone) => true,
            Reading::Open(opened) if !opened.limits_were_made() => false,
            Reading::Withheld(_) | Reading::Open(_) => return None,
        };
        let held = &inner.limits;
        let now = held.draft.now();
        let overtaken = match &now {
            Now::Is(said) if *said == Said::default() => false,
            Now::Is(said) => !said.of.is_some_and(|of| held.beside.was_the_end(of)),
            Now::Lost | Now::Unread => false,
        };
        if overtaken && !gone {
            Some(Limits::after_a_loss())
        } else {
            now.limits()
        }
    }

    /// Whether what was restricted was lost and is not given anew: every
    /// session the user did not raise since is at the lowest level.
    pub(crate) fn limits_lost(&self) -> bool {
        self.registers().lost()
    }

    /// Whether there is a loss, since this was last asked in any window, that
    /// the log has not heard of ([`super::beside::Beside::take_found`]). Asked once a minute:
    /// what lies beside is put in order with it.
    pub fn take_limits_lost(&self) -> bool {
        let Some(inner) = self.inner.as_ref() else {
            return false;
        };
        match self.reading() {
            Reading::Open(_) => self.limits_bear_witness(inner),
            // A draft that does not read any more holds everything back, and
            // is a loss the log has to hear of.
            Reading::Unsealed | Reading::Held(_) => {
                let _ = self.limits_from_draft(inner);
            }
            // A window nobody asks sees here what the others wrote, and what a
            // vault left that ended there ([`Held::when_gone`]).
            Reading::Withheld(_) => drop(self.limits()),
        }
        self.limits_try_again(inner);
        self.limits_note_level_1(inner);
        inner.limits.beside.take_found()
    }

    /// A window that reads the register notes which write is the last, where
    /// the note says something else: one is written without it where no file
    /// may be touched ([`Seals::make_limits`], [`Seals::limits_take_in`]), and
    /// somebody may have changed or taken away the note.
    fn limits_bear_witness(&self, inner: &Inner) {
        let held = &inner.limits;
        if !matches!(self.limits(), InForce::Is(_))
            || held.beside.witness() == Ok(held.register.revisions())
        {
            return;
        }
        held.beside.alone(|alone| {
            // Read in the turn: nobody is in the middle of a word.
            if alone.is_some() && matches!(held.register.read(true), Kept::Is(_)) {
                held.beside.bear_witness(held.register.revisions(), alone);
            }
        });
    }

    /// The log did not take it: it is found again at the next look.
    pub fn give_back_limits_lost(&self) {
        if let Some(inner) = self.inner.as_ref() {
            inner.limits.beside.give_back_found();
        }
    }

    /// Before an open vault that has no register gets one: what is kept beside
    /// it has to be on the disk. Until then that and the entries hold, and a
    /// restart finds them. `false` if the register must not be made yet.
    pub(crate) fn limits_may_be_made(&self) -> bool {
        let Some(inner) = self.inner.as_ref() else {
            return false;
        };
        self.limits_marked() || (self.limits_from_draft(inner) && inner.limits.beside.repair())
    }

    /// Takes what is kept beside the vault into its register. Nothing while the
    /// vault is not open, has no register yet or does not take it: then it
    /// holds on beside.
    ///
    /// `made_now`: the register was made at this opening, for a vault that had
    /// none. It takes everything, also that everything is lost. One that was
    /// there before takes only sessions that are `shown` or that it knows, as
    /// with the notes, and bar lists it knows: a planted file must not fill it,
    /// nor set it to "lost" for good (finding M2 of the review of 27 December
    /// 2026). Of what is about the whole machine it takes what this run took.
    ///
    /// The bar lists by themselves: they go into a secret of their own, and one
    /// that has no room there must not keep the sessions out of the other.
    pub(crate) fn limits_absorb(&self, made_now: bool, shown: &BTreeSet<Place>) {
        let Some(inner) = self.inner.as_ref() else {
            return;
        };
        let (Reading::Open(_), InForce::Is(kept)) = (self.reading(), self.limits()) else {
            return;
        };
        let beside = &inner.limits.beside;
        let Now::Is(seen) = beside.now() else {
            return;
        };
        let Some(limits) = seen.limits.clone() else {
            return;
        };
        let (mine, mut others) = if made_now {
            (limits, Limits::default())
        } else if limits.is_rebuilt() {
            return;
        } else {
            let known = Known {
                places: shown.iter().chain(kept.places()).cloned().collect(),
                lists: kept.lists().cloned().collect(),
                ..inner.limits.own.clicked()
            };
            limits.parted(&known)
        };
        let takes = |limits: Limits| {
            let words = [Word::Take(Take::AsWell(Box::new(limits)))];
            self.write_register(inner, &words, Moment::default())
                .is_ok()
        };
        let (mine, bars) = mine.bars_apart();
        let mut taken = false;
        if mine.says_something() {
            if !takes(mine) {
                return;
            }
            inner.limits.own.clicked_is_in_the_vault();
            taken = true;
        }
        if bars.says_something() {
            if takes(bars.clone()) {
                taken = true;
            } else if others.take(&Take::AsWell(Box::new(bars))).is_err() {
                // All of it stays where it is, and holds.
                return;
            }
        }
        let others = others.says_something().then_some(others);
        if taken || others.is_none() {
            // Not written again where nothing was taken.
            beside.only_rest(&seen, others);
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
    /// does it again. `true` if this made it.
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
        let makes = register.is_not_made(false);
        if makes {
            // A window that knew the vault before this one takes no older
            // number for the latest.
            register.goes_on_after(inner.limits.begins_after());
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
            && makes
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

    /// Writes the register anew over one that does not read. Called with the
    /// proof of [`Seals::start_anew`].
    ///
    /// Of its two secrets one may read still: it stays as it is. Where the
    /// levels and sets do not, every session begins with the lowest level and
    /// without a set until the user lifts it ([`Limits::after_a_loss`]). What
    /// this run read last may be older than a "no" of another window, and so
    /// may a seal of before; what is written here is sealed, so nothing of
    /// theirs is believed (finding M1 of the review of `0ff8ebee..cbf46a5f`).
    /// Bar lists only bar: there everything anybody knows is taken together.
    ///
    /// Read and written in one turn of all windows, and not at all without it:
    /// a word another window says in between would be written over.
    pub(super) fn limits_anew(&self, inner: &Inner) -> bool {
        let Reading::Open(opened) = self.reading() else {
            return false;
        };
        let held = &inner.limits;
        let known = lock(&held.last).bars.clone();
        let made = held.beside.alone(|alone| {
            if alone.is_none() {
                return false;
            }
            let (sessions, bars) = held.register.what_reads();
            let bars = bars.unwrap_or_else(|| {
                crate::access::sealed_limits(&opened).bars_with(known.as_deref())
            });
            let limits = sessions
                .unwrap_or_else(|| Limits::after_a_loss().counting_from(count_begins()))
                .with_bars_of(bars);
            let begins = held.begins_after();
            held.register.goes_on_after(begins);
            let next = Revisions {
                sessions: begins.sessions.saturating_add(1),
                bars: begins.bars.saturating_add(1),
            };
            held.beside.bear_witness(next, alone);
            let made = held.register.make_anew(&limits);
            if made {
                held.beside.bear_witness(held.register.revisions(), alone);
            }
            made
        });
        held.stale();
        made && self.limits() != InForce::Unreadable
    }
}

/// Reads the register of an open vault and keeps what it says. What does not
/// read is looked at again each time, so that a vault that only failed to
/// answer once does not hold everything back until it locks; if it locks
/// first, that it did not read is what is known.
fn read(inner: &Inner, opened: &Opened) -> (InForce, bool) {
    // Before the look: what is written meanwhile is read again.
    let stamp = stamp_of(inner.vault.as_ref());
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
        let last = lock(&inner.limits.last);
        return last.holds_on(last.stamp == stamp);
    }
    {
        let mut last = lock(&inner.limits.last);
        if let InForce::Is(limits) = &said {
            last.bars = Some(limits.clone());
        }
        last.fresh = said != InForce::Unreadable;
        last.said = said.clone();
        last.told = true;
        last.stamp = stamp;
        last.write = register.revisions();
        last.overtaken = false;
        last.handed = false;
    }
    // Asked after it is kept, and never with the lock on it: a lock of the
    // vault tells this copy, and takes that lock (`keep_while_open`).
    if !inner.vault.is_open() {
        inner.limits.stale();
    }
    (said, true)
}
