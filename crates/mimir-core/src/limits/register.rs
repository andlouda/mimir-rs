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
//! - **A write that is refused changes nothing**, here and in the vault: one
//!   whose last step failed after the secret was in its place holds, and the
//!   vault says so (`crate::secrets`, `put_listed`).
//! - **A word that lifts something loses against a "no" said since**, also in
//!   another window. Each secret counts the words that restricted something;
//!   a run that finds more of them than it knew of has been overtaken, and
//!   what was clicked before that ([`Moment`]) lifts nothing any more
//!   (finding M1 of the review of 26 December 2026: the count of the gate
//!   knows of its own window alone).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use mimir_proto::control::Level;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::machine::{ItemOnDisk, Machine};
pub(crate) use super::words::apart;
pub use super::words::Word;
use super::writes::{write_after, MOST_BELIEVED, MOST_WRITES};
use super::{
    BarList, Give, Hook, Limits, Place, Refused, Rule, Session, Take, MAX_BARS, MAX_BAR_LISTS,
    MAX_LISTS_TOGETHER, MAX_RULES_TOGETHER, MAX_SESSIONS,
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
    /// Something was restricted in another window since the user clicked:
    /// they have not seen what the word would lift.
    Overtaken,
}

/// When the user clicked something that lifts a restriction, as far as
/// other windows go: taken from [`Register::moment`] at the click, handed
/// to [`Register::give`] with the word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Moment {
    vault: u64,
    beside: u64,
}

impl Moment {
    /// With what was heard of the other windows beside the vault
    /// (`crate::seal::beside`): the register of the vault knows only its own.
    pub(crate) fn with_beside(self, beside: u64) -> Self {
        Self { beside, ..self }
    }

    pub(crate) fn beside(self) -> u64 {
        self.beside
    }
}

/// Which write of a secret it is: both numbers only grow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Count {
    revision: u64,
    /// How many of its writes restricted something.
    takes: u64,
}

impl Count {
    /// The count of a write after this one, with this many words that
    /// restrict; `None` if there is none left.
    fn after(self, noes: u64) -> Option<Self> {
        Some(Self {
            revision: write_after(self.revision)?,
            takes: self.takes.checked_add(noes)?,
        })
    }

    fn is_sound(self) -> bool {
        self.revision > 0 && self.revision <= MOST_WRITES && self.takes <= MOST_WRITES
    }
}

/// Which write of the register is the last: of the levels and sets, and of
/// the bar lists. They go on over the end of a vault: a register of a new one
/// begins above them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Revisions {
    pub(crate) sessions: u64,
    pub(crate) bars: u64,
}

impl Revisions {
    /// The higher one of each.
    pub(crate) fn or_later(self, other: Self) -> Self {
        Self {
            sessions: self.sessions.max(other.sessions),
            bars: self.bars.max(other.bars),
        }
    }

    /// Whether one of the two was written after this.
    pub(crate) fn is_after(self, other: Self) -> bool {
        self.sessions > other.sessions || self.bars > other.bars
    }

    /// After one more write of whichever these words are about. Never fails:
    /// it stands between a click and what keeps it.
    pub(crate) fn after(self, words: &[Word]) -> Self {
        let one = |about: bool| u64::from(about);
        Self {
            sessions: self
                .sessions
                .saturating_add(one(words.iter().any(|word| !word.is_about_bars()))),
            bars: self
                .bars
                .saturating_add(one(words.iter().any(Word::is_about_bars))),
        }
    }

    /// These numbers for whichever the words are about, and the `others` for
    /// the rest.
    pub(crate) fn about(self, words: &[Word], others: Self) -> Self {
        let sessions = words.iter().any(|word| !word.is_about_bars());
        let bars = words.iter().any(Word::is_about_bars);
        Self {
            sessions: if sessions {
                self.sessions
            } else {
                others.sessions
            },
            bars: if bars { self.bars } else { others.bars },
        }
    }

    /// What of numbers nothing vouches for may say where a new register begins
    /// to count: nothing of one that is out of all proportion.
    pub(crate) fn believed(self) -> Self {
        let believed = |write: u64| if write <= MOST_BELIEVED { write } else { 0 };
        Self {
            sessions: believed(self.sessions),
            bars: believed(self.bars),
        }
    }

    fn of(self, name: &str) -> u64 {
        if name == BARS_NAME {
            self.bars
        } else {
            self.sessions
        }
    }
}

/// What this run knows of the two secrets.
#[derive(Default)]
struct Seen {
    /// Writes there were, whether or not this run knows of a register now:
    /// nothing older counts, and what is made begins above.
    floor: Revisions,
    /// What is made begins above these as well. They say nothing of what is
    /// there: one of the two secrets may be written already, by a run that
    /// broke off before the other ([`Register::make`]).
    begins: Revisions,
    /// The latest it has read or written of each: one that is older was put
    /// back.
    counts: BTreeMap<&'static str, Count>,
    /// How often it found a "no" that was not its own.
    overtaken: u64,
}

/// The two secrets as this run knows them.
pub struct Register {
    vault: Arc<dyn SealVault>,
    seen: Mutex<Seen>,
}

impl Register {
    pub fn new(vault: Arc<dyn SealVault>) -> Self {
        Self {
            vault,
            seen: Mutex::default(),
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

    /// What each of the two says by itself where they do not read together:
    /// the hook, the levels and the sets; and the bar lists.
    pub(crate) fn what_reads(&self) -> (Option<Limits>, Option<Limits>) {
        (
            self.part::<SessionsOnDisk>(true).flatten(),
            self.part::<BarsOnDisk>(true).flatten(),
        )
    }

    /// The last writes this run knows of.
    pub(crate) fn revisions(&self) -> Revisions {
        let seen = self.known();
        let of = |name| {
            seen.counts
                .get(name)
                .map_or(0, |count: &Count| count.revision)
        };
        Revisions {
            sessions: of(LIMITS_NAME),
            bars: of(BARS_NAME),
        }
    }

    /// There were these writes already: what is made begins above them.
    pub(crate) fn goes_on_after(&self, revisions: Revisions) {
        let mut seen = self.known();
        seen.begins = seen.begins.or_later(revisions);
    }

    /// The number below which nothing begins that is made now.
    fn begins(&self, name: &str) -> u64 {
        let seen = self.known();
        seen.floor.or_later(seen.begins).of(name)
    }

    /// What a click right now has seen of other windows.
    pub fn moment(&self) -> Moment {
        Moment {
            vault: self.known().overtaken,
            beside: 0,
        }
    }

    /// There is no vault: another one that comes in its place need not have
    /// a register. What is older than what this run knew does not count
    /// there either.
    pub fn forget(&self) {
        let known = self.revisions();
        let mut seen = self.known();
        seen.floor = seen.floor.or_later(known);
        seen.counts.clear();
    }

    /// Whether there is no register yet, though its bar lists may be written
    /// already ([`Register::make`]). `made_once` as for [`Register::read`].
    pub fn is_not_made(&self, made_once: bool) -> bool {
        self.part::<SessionsOnDisk>(made_once) == Some(None)
    }

    /// Makes both secrets from this state, where there is no register yet.
    /// `Vault` if there is one, or `made_once` says that there was: what is
    /// kept is changed by words alone, and a loss is no empty register.
    ///
    /// The bar lists are written first, and the levels make it a register: a
    /// run that broke off between the two leaves lists alone, which read as
    /// the strictest. The next `make` keeps them and adds its own: another
    /// window may be making the register right now, and may have been told a
    /// rule already.
    pub fn make(&self, limits: &Limits, made_once: bool) -> Result<(), NotKept> {
        if !self.is_not_made(made_once) {
            return Err(NotKept::Vault);
        }
        self.make_part::<BarsOnDisk>(limits)?;
        self.make_part::<SessionsOnDisk>(limits)
    }

    /// Writes both secrets from this state over whatever is there: for a
    /// register that does not read, after the user proved the vault and said
    /// so (`docs/SPEC.md`, "Siegel neu anlegen"). `false` if the vault did
    /// not take both; then it still does not read, or reads as this.
    pub fn make_anew(&self, limits: &Limits) -> bool {
        self.put_part::<BarsOnDisk>(limits) && self.put_part::<SessionsOnDisk>(limits)
    }

    /// Applies a word that restricts to what is kept now. Where nothing was
    /// made yet nothing is kept: a word alone is no register.
    pub fn take(&self, take: &Take) -> Result<(), NotKept> {
        self.say(&[Word::Take(take.clone())], Moment::default())
    }

    /// Applies a word that lifts something, clicked at that moment. The
    /// caller has to have the user's click for it that no later taking in
    /// this window has overtaken; one of another window is seen here, in the
    /// one turn with the write.
    pub fn give(&self, give: &Give, clicked: Moment) -> Result<(), NotKept> {
        self.say(&[Word::Give(give.clone())], clicked)
    }

    /// Applies these words in their order, with one write for each of the
    /// two secrets they are about. One that is refused leaves the others in
    /// force; the first refusal is the answer.
    pub fn say(&self, words: &[Word], clicked: Moment) -> Result<(), NotKept> {
        let words = apart(words);
        let (bars, sessions): (Vec<&Word>, Vec<&Word>) =
            words.iter().partition(|word| word.is_about_bars());
        let mut answer = Ok(());
        if !bars.is_empty() {
            answer = self.change::<BarsOnDisk>(&bars, clicked);
        }
        if !sessions.is_empty() {
            answer = answer.and(self.change::<SessionsOnDisk>(&sessions, clicked));
        }
        answer
    }

    /// One secret: `Some(None)` if there never was one, `None` if it does
    /// not read.
    fn part<P: Part>(&self, made_once: bool) -> Option<Option<Limits>> {
        match self.vault.get(P::NAME) {
            Ok(None) if made_once || self.count(P::NAME).revision > 0 => None,
            Ok(None) => Some(None),
            Ok(Some(bytes)) => {
                let (count, limits) = P::read(&bytes)?;
                self.see(P::NAME, count).then_some(Some(limits))
            }
            Err(_) => None,
        }
    }

    fn change<P: Part>(&self, words: &[&Word], clicked: Moment) -> Result<(), NotKept> {
        let mut answer = Err(NotKept::Vault);
        let mut wrote = Count::default();
        let changed = self.vault.change(P::NAME, &mut |before| {
            let (count, mut limits) = P::read(before?)?;
            if !self.see(P::NAME, count) {
                return None;
            }
            answer = Ok(());
            let was = limits.clone();
            let mut noes = 0;
            for word in words {
                let kept = limits.clone();
                // Asked here, in the turn of the write: a "no" of another
                // window comes before it or after it.
                let late = self.moment().vault != clicked.vault;
                let said = if matches!(word, Word::Give(_)) && late {
                    Err(NotKept::Overtaken)
                } else {
                    word.apply(&mut limits).map_err(NotKept::Refused)
                };
                noes += u64::from(word.is_a_no() && limits != kept);
                answer = answer.and(said);
            }
            // Said before, or nothing to take: it holds, and nothing is
            // written.
            if limits == was {
                return None;
            }
            let Some(next) = count.after(noes) else {
                // Nothing is written, so nothing may be answered but that.
                answer = Err(NotKept::Vault);
                return None;
            };
            wrote = next;
            let after = P::write(wrote, &limits);
            if after.is_none() {
                answer = Err(NotKept::Refused(Refused::NoRoom));
            }
            after
        });
        match changed {
            Ok(true) => {
                self.wrote(P::NAME, wrote);
                answer
            }
            Ok(false) => answer,
            Err(_) => Err(NotKept::Vault),
        }
    }

    fn make_part<P: Part>(&self, limits: &Limits) -> Result<(), NotKept> {
        let mut answer = Err(NotKept::Vault);
        let mut wrote = Count {
            revision: self.begins(P::NAME).saturating_add(1),
            takes: 0,
        };
        let mut whole = limits.clone();
        let changed = self.vault.change(P::NAME, &mut |before| {
            if let Some(bytes) = before {
                // Another window was first, and it is one.
                if P::MAKES_IT {
                    return None;
                }
                let (count, there) = P::read(bytes)?;
                if !self.see(P::NAME, count) {
                    return None;
                }
                let next = count.after(0)?;
                wrote = Count {
                    revision: next.revision.max(wrote.revision),
                    ..next
                };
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
                self.wrote(P::NAME, wrote);
                Ok(())
            }
            Ok(false) => answer,
            Err(_) => Err(NotKept::Vault),
        }
    }

    /// One secret written over whatever is under its name. It counts on
    /// from what this run knew, so that no older one counts again.
    fn put_part<P: Part>(&self, limits: &Limits) -> bool {
        let known = self.count(P::NAME);
        let floor = self.begins(P::NAME);
        let count = Count {
            revision: known.revision.max(floor).saturating_add(1),
            takes: known.takes.saturating_add(1),
        };
        let put =
            P::write(count, limits).is_some_and(|bytes| self.vault.put(P::NAME, &bytes).is_ok());
        if put {
            self.wrote(P::NAME, count);
        }
        put
    }

    fn known(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn count(&self, name: &str) -> Count {
        self.known().counts.get(name).copied().unwrap_or_default()
    }

    /// Notes what was read; `false` if this run knows a later one. More
    /// words that restrict than it knew of are those of another window.
    fn see(&self, name: &'static str, count: Count) -> bool {
        let mut seen = self.known();
        let known = seen.counts.get(name).copied();
        let older = known.is_some_and(|known| count.revision < known.revision);
        if older || count.revision < seen.floor.of(name) {
            return false;
        }
        if known.is_some_and(|known| count.takes != known.takes) {
            seen.overtaken += 1;
        }
        seen.counts.insert(name, count);
        true
    }

    /// Notes what this run wrote itself, unless it has read a later one.
    fn wrote(&self, name: &'static str, count: Count) {
        let mut seen = self.known();
        let known = seen.counts.entry(name).or_default();
        if count.revision > known.revision {
            *known = count;
        }
    }
}

/// Adds bar lists and rules that are kept already; `false` if there are more
/// than there may be.
fn add_bars(limits: &mut Limits, there: Limits) -> bool {
    for (id, kept) in there.bars {
        match limits.bars.get_mut(&id) {
            Some(list) => list.add(&kept.rules),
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
    /// The count and that part; `None` for anything Mimir did not write.
    fn read(bytes: &[u8]) -> Option<(Count, Limits)>;
    /// `None` if it does not fit into a secret.
    fn write(count: Count, limits: &Limits) -> Option<Zeroizing<Vec<u8>>>;
}

/// The most bytes of a register beside the vault: both parts of it are in one
/// file, and it is no secret of the vault ([`MAX_SECRET`]).
const MAX_BESIDE: usize = 512 << 10;

/// All of it as it is written in one file beside the vault ([`crate::seal`]).
/// Which write it is stands elsewhere there, so the same state is the same
/// bytes.
pub(crate) fn beside_as_written(limits: &Limits) -> Option<Zeroizing<Vec<u8>>> {
    let count = Count {
        revision: 1,
        takes: 0,
    };
    let on_disk = SessionsOnDisk {
        lists: lists_as_written(limits),
        ..SessionsOnDisk::of(count, limits)
    };
    let bytes = Zeroizing::new(serde_json::to_vec(&on_disk).ok()?);
    (bytes.len() <= MAX_BESIDE).then_some(bytes)
}

/// What [`beside_as_written`] wrote; `None` for anything else.
pub(crate) fn beside_read(bytes: &[u8]) -> Option<Limits> {
    let mut on_disk: SessionsOnDisk = serde_json::from_slice(bytes).ok()?;
    let bars = lists_read(std::mem::take(&mut on_disk.lists))?;
    let (_, limits) = on_disk.says()?;
    Some(Limits { bars, ..limits })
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
    takes: u64,
    rebuilt: bool,
    /// Absent: it asks.
    #[serde(skip_serializing_if = "Option::is_none")]
    only_bar: Option<OnlyBar>,
    /// The user said that it asks.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    asks: bool,
    sessions: Vec<SessionOnDisk>,
    /// Beside the vault alone: in it they are the other secret.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    lists: Vec<BarOnDisk>,
    /// Absent: nothing was ever taken on the whole machine.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    machine: Vec<ItemOnDisk>,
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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    known: bool,
}

impl SessionsOnDisk {
    /// What it says, without the bar lists.
    fn says(self) -> Option<(Count, Limits)> {
        let count = Count {
            revision: self.revision,
            takes: self.takes,
        };
        if self.v != VERSION || !count.is_sound() || self.sessions.len() > MAX_SESSIONS {
            return None;
        }
        let mut sessions = BTreeMap::new();
        for kept in self.sessions {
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
                known: kept.known,
            };
            // Each session once: nobody could say which of two counts.
            if sessions.insert(place, session).is_some() {
                return None;
            }
        }
        let limits = Limits {
            rebuilt: self.rebuilt,
            hook: match (self.only_bar, self.asks) {
                (Some(_), true) => return None,
                (Some(only), false) => Some(Hook::OnlyBar(only.list)),
                (None, asks) => asks.then_some(Hook::Asks),
            },
            sessions,
            bars: BTreeMap::new(),
            machine: Machine::read(self.machine)?,
        };
        Some((count, limits))
    }

    fn of(count: Count, limits: &Limits) -> Self {
        Self {
            v: VERSION,
            revision: count.revision,
            takes: count.takes,
            rebuilt: limits.rebuilt,
            only_bar: match &limits.hook {
                Some(Hook::OnlyBar(list)) => Some(OnlyBar { list: list.clone() }),
                Some(Hook::Asks) | None => None,
            },
            asks: limits.hook == Some(Hook::Asks),
            sessions: limits
                .sessions
                .iter()
                .map(|(place, kept)| SessionOnDisk {
                    profile: place.profile.clone(),
                    session: place.session.clone(),
                    made: kept.made,
                    highest: kept.highest.map(Level::number),
                    sets: kept.sets.clone(),
                    known: kept.known,
                })
                .collect(),
            lists: Vec::new(),
            machine: limits.machine.as_written(),
        }
    }
}

impl Part for SessionsOnDisk {
    const NAME: &'static str = LIMITS_NAME;
    const MAKES_IT: bool = true;

    fn read(bytes: &[u8]) -> Option<(Count, Limits)> {
        let on_disk: Self = serde_json::from_slice(bytes).ok()?;
        on_disk.lists.is_empty().then(|| on_disk.says()).flatten()
    }

    fn write(count: Count, limits: &Limits) -> Option<Zeroizing<Vec<u8>>> {
        bytes_of(&Self::of(count, limits))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BarsOnDisk {
    v: u32,
    revision: u64,
    takes: u64,
    lists: Vec<BarOnDisk>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BarOnDisk {
    id: String,
    name: String,
    rules: BTreeSet<Rule>,
    /// Those of Mimir that hold beside them, where the list was never said
    /// whole.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    own: BTreeSet<Rule>,
}

fn lists_as_written(limits: &Limits) -> Vec<BarOnDisk> {
    let lists = limits.bars.iter();
    lists
        .map(|(id, kept)| BarOnDisk {
            id: id.clone(),
            name: kept.name.clone(),
            rules: kept.rules.clone(),
            own: kept.own.clone(),
        })
        .collect()
}

fn lists_read(lists: Vec<BarOnDisk>) -> Option<BTreeMap<String, BarList>> {
    if lists.len() > MAX_LISTS_TOGETHER {
        return None;
    }
    let mut bars = BTreeMap::new();
    for list in lists {
        if list.rules.len() > MAX_RULES_TOGETHER || list.own.len() > MAX_RULES_TOGETHER {
            return None;
        }
        let kept = BarList {
            name: list.name,
            rules: list.rules,
            own: list.own,
        };
        if bars.insert(list.id, kept).is_some() {
            return None;
        }
    }
    Some(bars)
}

impl Part for BarsOnDisk {
    const NAME: &'static str = BARS_NAME;
    const MAKES_IT: bool = false;

    fn read(bytes: &[u8]) -> Option<(Count, Limits)> {
        let on_disk: Self = serde_json::from_slice(bytes).ok()?;
        let count = Count {
            revision: on_disk.revision,
            takes: on_disk.takes,
        };
        if on_disk.v != VERSION || !count.is_sound() {
            return None;
        }
        let limits = Limits {
            bars: lists_read(on_disk.lists)?,
            ..Limits::default()
        };
        Some((count, limits))
    }

    fn write(count: Count, limits: &Limits) -> Option<Zeroizing<Vec<u8>>> {
        bytes_of(&Self {
            v: VERSION,
            revision: count.revision,
            takes: count.takes,
            lists: lists_as_written(limits),
        })
    }
}
