//! What a run has heard of other windows beside the vault, so that a yes from
//! before loses against their "no" (`docs/SPEC.md`, "Die Grundhaltung dieses
//! Rechners im Register"; finding M1 of the review of `w-p1c`): the register of
//! the vault counts that for itself, and a "no" that has no vault to go into is
//! written here.
//!
//! And the one note that is about level 1 alone. Everywhere else level 1 is the
//! strictest there is, so where nothing can be read it would come back although
//! the user switched it off (finding M3 of the same review).

use super::super::{lock, HeldNote, HELD_KIND};
use super::{Alone, Beside, Now, OnDisk, Said};
use crate::limits::{machine_taken, Limits, MachineItem};

/// The id of the note about level 1, and what it is about.
const LEVEL_1: &str = "11a1750be51de07e11a1750be51de083";
pub(super) const LEVEL_1_ABOUT: &str = "limits_level_1";
const OFF: &str = "off";
const ON: &str = "on";

/// What stood there when this run looked last.
#[derive(Default)]
pub(super) struct Heard {
    /// It looked at all.
    began: bool,
    write: u64,
    limits: Option<Limits>,
    /// It was a loss, whose counts nobody knows.
    lost: bool,
    /// What was said without the turn beside it ([`super::apart`]).
    apart: Said,
    /// How often somebody else restricted more than was known here.
    overtaken: u64,
}

/// What a pair says together with what lies apart from it.
fn both(limits: Option<&Limits>, apart: &Said) -> Limits {
    let mut both = Said {
        limits: limits.cloned(),
        ..Said::default()
    };
    if let Some(apart) = &apart.limits {
        both.as_well(apart);
    }
    both.limits.unwrap_or_default()
}

impl Heard {
    /// Whether these files restrict something that was not known, or took
    /// something again that was given back in between.
    fn is_more(&self, now: Option<&Limits>, apart: &Said) -> bool {
        let (before, now) = (both(self.limits.as_ref(), &self.apart), both(now, apart));
        let counted = |item| machine_taken(&now, item) > machine_taken(&before, item);
        !before.restricts_no_less_than(&now)
            || (!self.lost && MachineItem::ALL.into_iter().any(counted))
    }
}

impl Beside {
    /// Compares what the files say with what this run knew. What it wrote
    /// itself it knows already ([`Beside::wrote_itself`]). A pair that does not
    /// fit may be half a write, and is heard once it is whole or
    /// [`Beside::hear_loss`] says that it is none.
    ///
    /// A word another window said without the turn is one also where it says
    /// what holds already: the user said it once more.
    pub(super) fn hear(&self, disk: &OnDisk) {
        let mut heard = lock(&self.heard);
        let pair = match &disk.now {
            Now::Is(said) if !heard.began || disk.write > heard.write => Some(&said.limits),
            _ => None,
        };
        if pair.is_none() && heard.apart == disk.apart {
            return;
        }
        let of_another = |id: &String| !heard.apart.apart.contains(id) && !self.is_mine(id);
        let more = disk.apart.apart.iter().any(of_another)
            || pair.is_some_and(|limits| heard.is_more(limits.as_ref(), &disk.apart));
        let more = u64::from(heard.began && more);
        heard.overtaken += more;
        heard.apart = disk.apart.clone();
        if let Some(limits) = pair {
            heard.began = true;
            heard.write = disk.write;
            heard.limits.clone_from(limits);
            heard.lost = false;
        }
    }

    /// There is a loss, seen with the turn: the strictest holds, which nobody
    /// clicked in this window.
    pub(super) fn hear_loss(&self) {
        let mut heard = lock(&self.heard);
        if heard.lost {
            return;
        }
        *heard = Heard {
            limits: Some(Limits::after_a_loss()),
            lost: true,
            overtaken: heard.overtaken + u64::from(heard.began),
            began: true,
            write: heard.write,
            apart: heard.apart.clone(),
        };
    }

    /// This run writes it itself: no "no" of anybody else's.
    pub(super) fn wrote_itself(&self, write: u64, limits: Option<Limits>) {
        let mut heard = lock(&self.heard);
        heard.began = true;
        heard.write = write;
        heard.limits = limits;
        heard.lost = false;
        // It says what was read apart from it as well; the names stay known.
        heard.apart.limits = None;
    }

    /// How often other windows restricted something here, as far as this one
    /// has looked.
    pub(in crate::seal) fn overtaken(&self) -> u64 {
        lock(&self.heard).overtaken
    }

    /// Looks for the first time, where nothing did yet: what stood there before
    /// a click is not a "no" said after it.
    pub(in crate::seal) fn look_first(&self) {
        let began = lock(&self.heard).began;
        if !began {
            let _ = self.now();
        }
    }

    /// Whether the user switched level 1 off, by the note alone: asked where the
    /// register says nothing that is sure. It has no key and can only bar, so
    /// one that does not read bars as well.
    pub(in crate::seal) fn level_1_is_noted_off(&self) -> bool {
        self.level_1_note() == Some(true)
    }

    /// `None` where there is no note.
    fn level_1_note(&self) -> Option<bool> {
        let note = match self.store()?.get::<HeldNote>(HELD_KIND, LEVEL_1) {
            Ok(entry) => entry?.value?,
            Err(_) => return Some(true),
        };
        Some(note.kind != LEVEL_1_ABOUT || note.entry != ON)
    }

    /// Notes that level 1 is switched off: a "no", with the turn or without.
    pub(in crate::seal) fn note_level_1_off(&self) {
        self.note_level_1(true);
    }

    /// Notes that it is on again, for whoever looked in this very turn whether
    /// anything takes it still. No note where it never was off.
    pub(in crate::seal) fn note_level_1_on(&self, _turn: Alone<'_>) {
        self.note_level_1(false);
    }

    fn note_level_1(&self, off: bool) {
        if self.level_1_note().unwrap_or(false) == off {
            return;
        }
        if let Some(store) = self.store() {
            let note = HeldNote {
                kind: LEVEL_1_ABOUT.to_owned(),
                entry: if off { OFF } else { ON }.to_owned(),
            };
            // Tried again every minute ([`crate::seal::Seals::take_limits_lost`]).
            let _ = store.put(HELD_KIND, LEVEL_1, &note);
        }
    }
}
