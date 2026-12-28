//! What a run holds of the register: what it read last, and whether that is
//! still the last word where the vault cannot be asked ([`super`], "When a copy
//! in memory counts").

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use super::super::beside::{Beside, NoWitness, Now, Said};
use super::super::{lock, SealVault};
use super::end::Drafted;
use super::how_kept::Own;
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
    /// The draft of this end is written ([`super::Seals::limits_draft`]), and
    /// this is what this window wrote.
    pub(super) drafted: Mutex<Option<Drafted>>,
    /// The draft was taken back since an end was last asked for
    /// ([`super::Seals::end_not_done`]).
    pub(super) undone: AtomicBool,
    pub(super) last: Mutex<Last>,
    /// The words of this run beside the vault.
    pub(super) own: Own,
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
    /// Which write of each part of it was read.
    pub(super) write: Revisions,
    /// Another window wrote since, and this run has seen that. It stays so
    /// until the register is read with the key: whoever takes the note of it
    /// away, or puts the older file back, does not make this copy the last word
    /// again.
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
            write: Revisions::default(),
            overtaken: false,
            handed: false,
        }
    }

    /// While the vault is not open: what was read, if it is `current` and
    /// nothing overtook it before.
    pub(super) fn holds_on(&self, current: bool) -> (InForce, bool) {
        if self.told && (!current || self.overtaken) {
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
            undone: AtomicBool::new(false),
            last: Mutex::new(Last::never()),
            own: Own::default(),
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
        *lock(&self.drafted) = None;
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

    /// The vault is locked, or its seals do not read: what this run read
    /// holds, if the secret is the one it was read from and the note knows of no
    /// later write. Either of the two is enough to doubt it, for somebody may
    /// have put the older file back, or taken the note away; and once it was
    /// overtaken it stays so until the register is read with the key (finding
    /// M1 of the review of `ea61f7d0`). A file that cannot be looked at for a
    /// moment is doubted for that moment alone, and so is a note that goes back:
    /// it is written before the vault is asked to take the write
    /// ([`Held::is_overtaken`]).
    pub(super) fn when_withheld(&self, stamp: Option<String>) -> (InForce, bool) {
        let noted = self.beside.witness();
        let (current, doubted) = {
            let mut last = lock(&self.last);
            let current = last.stamp == stamp;
            last.handed = false;
            last.overtaken |= last.told && stamp.is_some() && !current;
            // Where there was no register, the note is about the vault before.
            let later = last.said != InForce::Nothing
                && matches!(noted, Ok(noted) if noted.is_after(last.write));
            let doubted = last.told && !last.overtaken && later;
            (current, doubted.then_some(last.write))
        };
        // Without a lock in hand: this may wait for the turn.
        if doubted.is_some_and(|write| self.is_overtaken(write) != Some(false)) {
            return (InForce::Unreadable, true);
        }
        lock(&self.last).holds_on(current)
    }

    /// The note named a later write than the one this run read (`write`). Asked
    /// again in the turn, where no window is in the middle of a write: if it
    /// names the very one this run read, the vault did not take the later one.
    /// Whatever else it says, or if it is gone, this copy is overtaken for good.
    /// `None` without the turn, or if the note cannot be opened right now:
    /// nobody can say, and nothing is for good (finding L5 of the review of
    /// `9e941716`: a click that failed in one window left a locked one on the
    /// strictest, and a vault deleted there was a loss nobody had).
    fn is_overtaken(&self, write: Revisions) -> Option<bool> {
        let noted = self
            .beside
            .alone(|alone| alone.then(|| self.beside.witness()))?;
        if noted == Err(NoWitness::Unread) {
            return None;
        }
        let later = noted != Ok(write);
        let mut last = lock(&self.last);
        // Unless the register was read meanwhile.
        if later && last.write == write {
            last.overtaken = true;
        }
        Some(later)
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
            Ok(last) if !last.is_after(write) => {}
            Ok(_) => {
                // For good, unless a window is in the middle of a write that
                // the vault does not take any more.
                let _ = self.is_overtaken(write);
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

    /// What this window read last, however old it is: levels and sets, bar
    /// lists, the hook, and what is taken on the machine with its counts. The
    /// strictest where that did not read, and nothing where it never looked.
    pub(super) fn ever_read(&self) -> Limits {
        let said = lock(&self.last).said.clone();
        match said {
            InForce::Is(kept) => (*kept).clone(),
            InForce::Nothing => Limits::default(),
            InForce::Unreadable => self.all_lost(),
        }
    }

    /// Nobody can say what the register said: the strictest, counting on above
    /// every taking a window may have noted, with the bar lists this run read
    /// before. For a list there is no strictest, so those are not left out.
    pub(super) fn all_lost(&self) -> Limits {
        let bars = lock(&self.last).bars.clone();
        let lost = Limits::after_a_loss().counting_from(count_begins());
        match bars {
            Some(read) => lost.with_bars_of((*read).clone()),
            None => lost,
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
