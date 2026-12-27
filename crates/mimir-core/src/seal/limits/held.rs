//! What a run holds of the register: what it read last, and whether that is
//! still the last word where the vault cannot be asked ([`super`], "When a copy
//! in memory counts").

use std::sync::{Arc, Mutex};

use super::super::beside::{Beside, Now, Said};
use super::super::{lock, SealVault};
use super::end::Drafted;
use super::InForce;
use crate::limits::register::{Register, Revisions};
use crate::limits::writes::count_begins;
use crate::limits::Limits;
use crate::store::Store;

/// The register of a run and what it said last.
pub(in crate::seal) struct Held {
    pub(super) register: Register,
    /// Where the vault cannot keep it ([`super::super::beside`]).
    pub(super) beside: Beside,
    /// What a vault that is about to end restricts.
    pub(super) draft: Beside,
    /// The draft of this end is written ([`super::Seals::limits_draft`]).
    pub(super) drafted: Mutex<Option<Drafted>>,
    /// The draft of an end that broke off, which this one was written over: it
    /// is put back if this end does not happen either.
    pub(super) broke_off: Mutex<Option<Said>>,
    pub(super) last: Mutex<Last>,
}

pub(super) struct Last {
    pub(super) said: InForce,
    /// The bar lists of the last one that read, for a register made anew: what
    /// is older there only bars more.
    pub(super) bars: Option<Arc<Limits>>,
    /// Whether this run looked at all: without it "nothing" is not believed.
    pub(super) told: bool,
    /// Nothing was written and the vault was not locked since.
    pub(super) fresh: bool,
    /// The one of the secret when it was read ([`SealVault::stamp`]).
    pub(super) stamp: Option<String>,
    /// Which write of it was read.
    pub(super) write: u64,
    /// Another window wrote since, and this run has seen that: whoever takes
    /// the note of it away does not make this copy the last word again.
    pub(super) overtaken: bool,
    /// While the vault is gone: what lies beside it restricted all of this
    /// copy once, so the clicks since are there and not here.
    pub(super) handed: bool,
}

impl Last {
    fn never() -> Self {
        Self {
            said: InForce::Nothing,
            bars: None,
            told: false,
            fresh: false,
            stamp: None,
            write: 0,
            overtaken: false,
            handed: false,
        }
    }

    /// While the vault is not open: what was read, if it is `current`.
    pub(super) fn holds_on(&self, current: bool) -> (InForce, bool) {
        if self.told && !current {
            (InForce::Unreadable, true)
        } else {
            (self.said.clone(), self.told)
        }
    }
}

impl Held {
    pub(in crate::seal) fn new(vault: Arc<dyn SealVault>) -> Self {
        Self {
            register: Register::new(vault),
            beside: Beside::new(),
            draft: Beside::of_the_end(),
            drafted: Mutex::default(),
            broke_off: Mutex::default(),
            last: Mutex::new(Last::never()),
        }
    }

    /// The vault locked: what was read holds on, and is read again when it
    /// opens.
    pub(in crate::seal) fn stale(&self) {
        lock(&self.last).fresh = false;
    }

    /// The user ended the vault, and the register with it.
    pub(in crate::seal) fn ended(&self) {
        self.register.forget();
        *lock(&self.broke_off) = None;
        *lock(&self.last) = Last::never();
    }

    pub(in crate::seal) fn use_store(&self, store: &Arc<Store>) {
        self.beside.use_store(store);
        self.draft.use_store(store);
    }

    /// The last write anybody knows of.
    pub(super) fn last_write(&self) -> Revisions {
        let noted = self.beside.witness().unwrap_or_default();
        self.register.revisions().or_later(noted)
    }

    /// Where a register that is made now begins to count: above every one
    /// before it, so that no window takes it for an older one. The time says
    /// that, also where somebody took the note away or wrote nonsense into it;
    /// the note only where the clock was put back.
    pub(super) fn begins_after(&self) -> Revisions {
        let noted = self.beside.witness().unwrap_or_default().believed();
        let now = count_begins();
        let now = Revisions {
            sessions: now,
            bars: now,
        };
        self.register.revisions().or_later(noted).or_later(now)
    }

    /// Whether the note says that the register was written after this.
    fn was_written_after(&self, write: u64) -> bool {
        matches!(self.beside.witness(), Ok(last) if last.sessions > write)
    }

    /// The vault is locked, or its seals do not read: what this run read
    /// holds, if the secret is the one it was read from. Another one overtook
    /// it, whatever the note says of that: somebody may have taken it away.
    pub(super) fn when_withheld(&self, stamp: Option<String>) -> (InForce, bool) {
        let mut last = lock(&self.last);
        let current = last.stamp == stamp;
        last.handed = false;
        last.overtaken = !current;
        last.holds_on(current)
    }

    /// The vault is gone, and nobody said so in this window: what this run read
    /// holds, if it is known to be the last word, and nothing beside the vault
    /// takes anything of it back.
    pub(super) fn when_gone(&self) -> (InForce, bool) {
        let (said, told, write, overtaken, handed) = {
            let last = lock(&self.last);
            let said = last.said.clone();
            (said, last.told, last.write, last.overtaken, last.handed)
        };
        if !told {
            return (InForce::Nothing, false);
        }
        if overtaken {
            return (InForce::Unreadable, true);
        }
        match self.beside.witness() {
            Ok(last) if last.sessions <= write => {}
            Ok(_) => {
                // For good, unless a window is in the middle of a write that
                // the vault does not take any more.
                let sure = self
                    .beside
                    .alone(|alone| alone && self.was_written_after(write));
                if sure {
                    lock(&self.last).overtaken = true;
                }
                return (InForce::Unreadable, true);
            }
            Err(_) => return (InForce::Unreadable, true),
        }
        if !handed {
            let left = self.end_in(&self.beside);
            let all_there = left.is_some_and(|left| match &said {
                InForce::Is(copy) => left.limits.unwrap_or_default().restricts_no_less_than(copy),
                InForce::Nothing => true,
                InForce::Unreadable => false,
            });
            if all_there {
                lock(&self.last).handed = true;
            }
        }
        (said, true)
    }

    /// The user says that the vault is gone: whether this window knew the last
    /// word and has seen all of it beside the vault, so that only what the user
    /// said since can be different there. `told`: what this window knows
    /// ([`super::Seals::limits_told`]).
    pub(super) fn goes_by_beside(&self, told: &(InForce, bool)) -> bool {
        let knows = told.1 && told.0 != InForce::Unreadable;
        let handed = lock(&self.last).handed;
        knows && handed && self.end_in(&self.beside).is_some()
    }

    /// What this window read last, however old it is; the strictest where that
    /// did not read, and nothing where it never looked.
    pub(super) fn ever_read(&self) -> Limits {
        let last = lock(&self.last);
        match &last.said {
            InForce::Is(kept) => (**kept).clone(),
            InForce::Nothing => Limits::default(),
            InForce::Unreadable => Limits::after_a_loss(),
        }
    }

    /// What one of these says if it says that it is all a vault that ended
    /// left, with nothing written into the register since. Nothing vouches for
    /// that: it never takes anything back that this window read
    /// ([`Held::ever_read`]).
    pub(super) fn end_in(&self, kept: &Beside) -> Option<Said> {
        match kept.now() {
            Now::Is(said) if said.of.is_some_and(|of| self.beside.was_the_end(of)) => Some(said),
            _ => None,
        }
    }
}
