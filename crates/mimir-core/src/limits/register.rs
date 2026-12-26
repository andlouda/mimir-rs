//! Where what the user restricted is kept: two secrets of the vault, and
//! nowhere else (`docs/SPEC.md`, "Eine Einschränkung endet nur durch deinen
//! Klick"; decision 18 of 25 December 2026).
//!
//! - [`LIMITS_NAME`]: the hook of this machine, and the levels and sets of
//!   sessions. [`BARS_NAME`]: the bar lists, for their size.
//! - **It stands alone.** No entry of the store and no seal is needed to
//!   understand it, and it is not among the seals: neither a new key of the
//!   seals nor a full index touches it.
//! - **A word of the user's is applied to what is kept at that moment**, in
//!   one turn at the vault ([`SealVault::change`]). A window with an older
//!   copy cannot write that copy back; a whole state is written once, where
//!   there is none ([`Register::make`]).
//! - **What does not read is never "no restriction".** Damaged, taken away,
//!   older than this run has seen it, of a later Mimir, or one of the two
//!   without the other: the reading says
//!   so ([`Kept::Unreadable`]), and every reading of the model is the
//!   strictest then. In a vault of format 3 the vault itself refuses one that
//!   is gone or was put back; in format 2 it cannot, and whoever asks says
//!   whether there has to be one (`made_once`, a mark beside it).
//! - **A write that is refused changes nothing**, here and in the vault.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use mimir_proto::control::Level;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{
    BarList, Give, Hook, Limits, Place, Refused, Rule, Session, Take, MAX_BARS, MAX_BAR_LISTS,
    MAX_SESSIONS,
};
use crate::seal::SealVault;
use crate::secrets::MAX_SECRET;

/// The secret with the hook, the levels and the sets.
pub const LIMITS_NAME: &str = "mimir-limits";
/// The secret with the bar lists.
pub const BARS_NAME: &str = "mimir-limits-bars";
/// The form both are written in. Another one does not read.
const VERSION: u32 = 1;

/// What is kept, as it reads now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kept {
    /// Nothing was ever kept.
    Never,
    /// This is.
    Is(Limits),
    /// It cannot be said: the strictest holds.
    Unreadable,
}

impl Kept {
    /// For the readings of the model: `None` is the strictest.
    pub fn limits(&self) -> Option<Limits> {
        match self {
            Kept::Never => Some(Limits::default()),
            Kept::Is(limits) => Some(limits.clone()),
            Kept::Unreadable => None,
        }
    }
}

/// Why a word was not kept. Nothing changed then.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotKept {
    /// The model does not take it.
    Refused(Refused),
    /// The vault is locked or gone, refused the write, or holds something
    /// that does not read. Which one is not told further.
    Vault,
}

/// The two secrets as this run knows them.
pub struct Register {
    vault: Arc<dyn SealVault>,
    /// The highest revision this run has read or written of each: one that
    /// is older was put back.
    seen: Mutex<BTreeMap<&'static str, u64>>,
}

impl Register {
    pub fn new(vault: Arc<dyn SealVault>) -> Self {
        Self {
            vault,
            seen: Mutex::new(BTreeMap::new()),
        }
    }

    /// What is kept now. `made_once`: something says that it was made, so
    /// that none there is one that went (a vault of format 2 cannot tell).
    pub fn read(&self, made_once: bool) -> Kept {
        let limits = self.part::<SessionsOnDisk>(made_once);
        let bars = self.part::<BarsOnDisk>(made_once);
        match (limits, bars) {
            (Some(None), Some(None)) => Kept::Never,
            (Some(Some(limits)), Some(Some(bars))) => Kept::Is(Limits {
                bars: bars.bars,
                ..limits
            }),
            _ => Kept::Unreadable,
        }
    }

    /// Makes both secrets from this state, where there is no register yet.
    /// `Vault` if there is one: what is kept is changed by words alone.
    ///
    /// The bar lists are written first, and the levels make it a register: a
    /// run that broke off between the two leaves lists alone, which read as
    /// the strictest. The next `make` keeps them and adds its own: another
    /// window may be making the register right now, and may have been told a
    /// rule already.
    pub fn make(&self, limits: &Limits) -> Result<(), NotKept> {
        if self.part::<SessionsOnDisk>(false) != Some(None) {
            return Err(NotKept::Vault);
        }
        self.make_part::<BarsOnDisk>(limits)?;
        self.make_part::<SessionsOnDisk>(limits)
    }

    /// Applies a word that restricts to what is kept now. Where nothing was
    /// made yet nothing is kept: a word alone is no register.
    pub fn take(&self, take: &Take) -> Result<(), NotKept> {
        match take {
            Take::Bar { .. } => self.change::<BarsOnDisk>(|kept| kept.take(take)),
            _ => self.change::<SessionsOnDisk>(|kept| kept.take(take)),
        }
    }

    /// Applies a word that lifts something. The caller has to have the
    /// user's click for it that no later taking has overtaken.
    pub fn give(&self, give: &Give) -> Result<(), NotKept> {
        match give {
            Give::Unbar { .. } => self.change::<BarsOnDisk>(|kept| kept.give(give)),
            _ => self.change::<SessionsOnDisk>(|kept| kept.give(give)),
        }
    }

    /// One secret: `Some(None)` if there never was one, `None` if it does
    /// not read.
    fn part<P: Part>(&self, made_once: bool) -> Option<Option<Limits>> {
        match self.vault.get(P::NAME) {
            Ok(None) if made_once || self.seen(P::NAME) > 0 => None,
            Ok(None) => Some(None),
            Ok(Some(bytes)) => {
                let (revision, limits) = P::read(&bytes)?;
                self.see(P::NAME, revision).then_some(Some(limits))
            }
            Err(_) => None,
        }
    }

    fn change<P: Part>(
        &self,
        apply: impl Fn(&mut Limits) -> Result<(), Refused>,
    ) -> Result<(), NotKept> {
        let mut answer = Err(NotKept::Vault);
        let mut wrote = 0;
        let changed = self.vault.change(P::NAME, &mut |before| {
            let (revision, mut limits) = P::read(before?)?;
            if revision < self.seen(P::NAME) {
                return None;
            }
            let was = limits.clone();
            if let Err(refused) = apply(&mut limits) {
                answer = Err(NotKept::Refused(refused));
                return None;
            }
            // Said before, or nothing to take: it holds, and nothing is
            // written.
            if limits == was {
                answer = Ok(());
                return None;
            }
            wrote = revision.checked_add(1)?;
            let after = P::write(wrote, &limits);
            if after.is_none() {
                answer = Err(NotKept::Refused(Refused::NoRoom));
            }
            after
        });
        match changed {
            Ok(true) => {
                self.see(P::NAME, wrote);
                Ok(())
            }
            Ok(false) => answer,
            Err(_) => Err(NotKept::Vault),
        }
    }

    fn make_part<P: Part>(&self, limits: &Limits) -> Result<(), NotKept> {
        let mut answer = Err(NotKept::Vault);
        let mut wrote = 1;
        let mut whole = limits.clone();
        let changed = self.vault.change(P::NAME, &mut |before| {
            if let Some(bytes) = before {
                // Another window was first, and it is one.
                if P::MAKES_IT {
                    return None;
                }
                let (revision, there) = P::read(bytes)?;
                wrote = revision.checked_add(1)?;
                if !add_bars(&mut whole, there) {
                    answer = Err(NotKept::Refused(Refused::NoRoom));
                    return None;
                }
            }
            let after = P::write(wrote, &whole);
            if after.is_none() {
                answer = Err(NotKept::Refused(Refused::NoRoom));
            }
            after
        });
        match changed {
            Ok(true) => {
                self.see(P::NAME, wrote);
                Ok(())
            }
            Ok(false) => answer,
            Err(_) => Err(NotKept::Vault),
        }
    }

    fn seen(&self, name: &'static str) -> u64 {
        let seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.get(name).copied().unwrap_or(0)
    }

    /// Notes a revision; `false` if this run has seen a later one.
    fn see(&self, name: &'static str, revision: u64) -> bool {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let highest = seen.entry(name).or_insert(0);
        let newer = revision >= *highest;
        *highest = revision.max(*highest);
        newer
    }
}

/// Adds bar lists and rules that are kept already; `false` if there are more
/// than there may be.
fn add_bars(limits: &mut Limits, there: Limits) -> bool {
    for (id, kept) in there.bars {
        match limits.bars.get_mut(&id) {
            Some(list) => list.rules.extend(kept.rules),
            None => {
                limits.bars.insert(id, kept);
            }
        }
    }
    limits.bars.len() <= MAX_BAR_LISTS
        && limits
            .bars
            .values()
            .all(|list| list.rules.len() <= MAX_BARS)
}

/// One of the two secrets: the part of [`Limits`] it holds, and its form.
trait Part {
    const NAME: &'static str;
    /// With this one there is a register.
    const MAKES_IT: bool;
    /// The revision and that part; `None` for anything Mimir did not write.
    fn read(bytes: &[u8]) -> Option<(u64, Limits)>;
    /// `None` if it does not fit into a secret.
    fn write(revision: u64, limits: &Limits) -> Option<Zeroizing<Vec<u8>>>;
}

fn bytes_of(on_disk: &impl Serialize) -> Option<Zeroizing<Vec<u8>>> {
    let bytes = Zeroizing::new(serde_json::to_vec(on_disk).ok()?);
    (bytes.len() <= MAX_SECRET).then_some(bytes)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionsOnDisk {
    v: u32,
    revision: u64,
    rebuilt: bool,
    /// Absent: it asks.
    #[serde(skip_serializing_if = "Option::is_none")]
    only_bar: Option<OnlyBar>,
    sessions: Vec<SessionOnDisk>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OnlyBar {
    /// Absent: the list that comes with Mimir.
    #[serde(skip_serializing_if = "Option::is_none")]
    list: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionOnDisk {
    #[serde(skip_serializing_if = "Option::is_none")]
    profile: Option<String>,
    session: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    made: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    highest: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sets: Option<BTreeSet<String>>,
}

impl Part for SessionsOnDisk {
    const NAME: &'static str = LIMITS_NAME;
    const MAKES_IT: bool = true;

    fn read(bytes: &[u8]) -> Option<(u64, Limits)> {
        let on_disk: Self = serde_json::from_slice(bytes).ok()?;
        if on_disk.v != VERSION || on_disk.revision == 0 || on_disk.sessions.len() > MAX_SESSIONS {
            return None;
        }
        let mut sessions = BTreeMap::new();
        for kept in on_disk.sessions {
            let highest = match kept.highest {
                Some(number) => Some(
                    Level::ALL
                        .into_iter()
                        .find(|level| level.number() == number)?,
                ),
                None => None,
            };
            let place = Place {
                profile: kept.profile,
                session: kept.session,
            };
            let session = Session {
                made: kept.made,
                highest,
                sets: kept.sets,
            };
            // Each session once: nobody could say which of two counts.
            if sessions.insert(place, session).is_some() {
                return None;
            }
        }
        let limits = Limits {
            rebuilt: on_disk.rebuilt,
            hook: on_disk
                .only_bar
                .map_or(Hook::Asks, |only| Hook::OnlyBar(only.list)),
            sessions,
            bars: BTreeMap::new(),
        };
        Some((on_disk.revision, limits))
    }

    fn write(revision: u64, limits: &Limits) -> Option<Zeroizing<Vec<u8>>> {
        bytes_of(&Self {
            v: VERSION,
            revision,
            rebuilt: limits.rebuilt,
            only_bar: match &limits.hook {
                Hook::Asks => None,
                Hook::OnlyBar(list) => Some(OnlyBar { list: list.clone() }),
            },
            sessions: limits
                .sessions
                .iter()
                .map(|(place, kept)| SessionOnDisk {
                    profile: place.profile.clone(),
                    session: place.session.clone(),
                    made: kept.made,
                    highest: kept.highest.map(Level::number),
                    sets: kept.sets.clone(),
                })
                .collect(),
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BarsOnDisk {
    v: u32,
    revision: u64,
    lists: Vec<BarOnDisk>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BarOnDisk {
    id: String,
    name: String,
    rules: BTreeSet<Rule>,
}

impl Part for BarsOnDisk {
    const NAME: &'static str = BARS_NAME;
    const MAKES_IT: bool = false;

    fn read(bytes: &[u8]) -> Option<(u64, Limits)> {
        let on_disk: Self = serde_json::from_slice(bytes).ok()?;
        if on_disk.v != VERSION || on_disk.revision == 0 || on_disk.lists.len() > MAX_BAR_LISTS {
            return None;
        }
        let mut bars = BTreeMap::new();
        for list in on_disk.lists {
            if list.rules.len() > MAX_BARS {
                return None;
            }
            let kept = BarList {
                name: list.name,
                rules: list.rules,
            };
            if bars.insert(list.id, kept).is_some() {
                return None;
            }
        }
        let limits = Limits {
            bars,
            ..Limits::default()
        };
        Some((on_disk.revision, limits))
    }

    fn write(revision: u64, limits: &Limits) -> Option<Zeroizing<Vec<u8>>> {
        bytes_of(&Self {
            v: VERSION,
            revision,
            lists: limits
                .bars
                .iter()
                .map(|(id, kept)| BarOnDisk {
                    id: id.clone(),
                    name: kept.name.clone(),
                    rules: kept.rules.clone(),
                })
                .collect(),
        })
    }
}
