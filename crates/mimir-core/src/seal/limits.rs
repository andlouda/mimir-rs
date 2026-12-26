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

use std::sync::{Arc, Mutex};

use serde_json::json;

use super::{lock, read_kept, Inner, Kept as KeptSeals, Opened, Reading, SealVault, Seals};
use crate::limits::moved;
use crate::limits::register::{Kept, Moment, NotKept, Register, Word};
use crate::limits::Limits;

/// The kind and the id of the seal that says that the register was made. No
/// entry of the store belongs to it.
const MARK_KIND: &str = "limits";
const MARK_ID: &str = "moved";

/// What the register says right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InForce {
    /// There is none, or this run never read it: the entries and seals of
    /// before say it alone.
    Nothing,
    /// This, and what they say: the stricter of the two holds.
    Is(Arc<Limits>),
    /// It was made and does not read: the strictest holds.
    Unreadable,
}

/// The register of a run and what it said last.
pub(super) struct Held {
    register: Register,
    last: Mutex<Last>,
}

struct Last {
    said: InForce,
    /// Nothing was written and the vault was not locked since.
    fresh: bool,
}

impl Held {
    pub(super) fn new(vault: Arc<dyn SealVault>) -> Self {
        Self {
            register: Register::new(vault),
            last: Mutex::new(Last {
                said: InForce::Nothing,
                fresh: false,
            }),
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
        *lock(&self.last) = Last {
            said: InForce::Nothing,
            fresh: false,
        };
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
    fn limits_were_made(&self) -> bool {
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
            Reading::Withheld(_) => lock(&inner.limits.last).said.clone(),
            Reading::Open(opened) => {
                {
                    let last = lock(&inner.limits.last);
                    if last.fresh {
                        return last.said.clone();
                    }
                }
                read(inner, &opened)
            }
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
        let Some(inner) = self.inner.as_ref() else {
            return true;
        };
        if words.is_empty() || !matches!(self.reading(), Reading::Open(_)) {
            return true;
        }
        match self.limits() {
            InForce::Nothing => return true,
            InForce::Unreadable => return false,
            InForce::Is(_) => {}
        }
        let said = inner.limits.register.say(words, clicked);
        self.limits_look();
        // Where there is no room for a session the register bounds nothing
        // in it, and its entries hold alone.
        !matches!(said, Err(NotKept::Overtaken | NotKept::Vault))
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
        let known = match lock(&inner.limits.last).said.clone() {
            InForce::Is(known) => Some(known),
            InForce::Nothing | InForce::Unreadable => None,
        };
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
/// read is not kept: it is looked at again each time, so that a vault that
/// only failed to answer once does not hold everything back until it locks.
fn read(inner: &Inner, opened: &Opened) -> InForce {
    let made = opened.limits_were_made();
    let register = &inner.limits.register;
    let said = match register.read(made) {
        Kept::Never => InForce::Nothing,
        Kept::Is(limits) => InForce::Is(Arc::new(limits)),
        // The run that made it broke off before there was one.
        Kept::Unreadable if register.is_not_made(made) => InForce::Nothing,
        Kept::Unreadable => InForce::Unreadable,
    };
    if said == InForce::Unreadable {
        // Locked meanwhile: nothing was read, and what was known holds on.
        if !inner.vault.is_open() {
            return lock(&inner.limits.last).said.clone();
        }
        inner.limits.stale();
        return said;
    }
    *lock(&inner.limits.last) = Last {
        said: said.clone(),
        fresh: true,
    };
    // Asked after it is kept, and never with the lock on it: a lock of the
    // vault tells this copy, and takes that lock (`keep_while_open`).
    if !inner.vault.is_open() {
        inner.limits.stale();
    }
    said
}
