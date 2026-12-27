//! What the earlier sessions need to know of the panes that ran isolated,
//! read through one seam (`docs/SPEC.md`, "Isolierte Panes: was
//! festgehalten wird").
//!
//! **This module writes nothing and defines no kind of entry.** The record
//! that a pane runs or ran isolated is `crate::isolated_panes`; its one read
//! side ([`crate::isolated_panes::read_side`]) gives every entry or none.
//! [`RunRecords`] hands that on, and nothing else reads the entries for a
//! decision about an earlier session.
//!
//! # What is decided here
//!
//! - **Whether the record may speak for "not isolated"** ([`Told::vouched`]).
//!   The record is plain files. That a pane ran isolated is believed from
//!   any of them; that none did is an owner's choice read from the disk, and
//!   goes the way of all of these (`crate::seal`): while there is a vault,
//!   only what carries a seal gives something, and the record carries none
//!   yet. So with a vault, whether it is open, locked or gone, every session
//!   resumes isolated; without one the record counts as it is stored, as
//!   every other choice of the owner's does then.
//! - **When an isolation has an end** is not decided here a second time:
//!   [`ToldRecord::counts_until_ms`] is the one rule
//!   (`crate::isolated_panes::pane_records::counted_ends`).
//! - **Which entries are of one machine** ([`Machine`], [`intervals_on`],
//!   finding R5-M7): a machine is where a login leads, not the id of a
//!   profile.
//! - **The rule itself** ([`resume_isolated`]): what is not known resumes
//!   isolated. Not known is also every time before the record began
//!   ([`Told::known_since_ms`]).

use mimir_proto::{IsolatedBy, IsolatedHow, IsolatedPaneRecord, IsolationEnd, PaneId};

use crate::isolated_panes::pane_records::Ended;
use crate::isolated_panes::read_side::{self, Record};
use crate::isolated_panes::IsolatedPanes;
use crate::seal::{SealState, Seals};

/// How far apart two times have to be to count as one after the other:
/// file times are coarse on some file systems.
pub const MARGIN_MS: u64 = 2_000;
/// The most entries one answer to the window shows.
pub const MAX_SHOWN: usize = 500;
/// The port `ssh` takes where a profile names none.
const SSH_PORT: u16 = 22;

/// The records of the isolated panes cannot be read, or cannot be believed
/// where they say that nothing ran isolated. Never a reason to take a
/// session for one that did not run isolated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unknown;

/// A record as the page shows it, with the end that counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToldRecord {
    pub record: IsolatedPaneRecord,
    /// Until when its isolation counts; `None` while it does. Not always
    /// `record.until_ms`: a pane that went has ended nothing where its
    /// session runs on.
    pub counts_until_ms: Option<u64>,
}

/// Every record, as it is told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
    /// The newest first.
    pub records: Vec<ToldRecord>,
    /// Of the time up to this one the records are not all that was.
    pub known_since_ms: u64,
    /// Whether the records may say of a session that it did not run
    /// isolated. See the top of this file.
    pub vouched: bool,
}

/// The record of the isolated panes as this module reads it. An
/// implementation tells every record, of every run and every machine, the
/// ones this run was told of included, or [`Unknown`]: never a part.
pub trait IsolationRecords: Send + Sync + 'static {
    /// Reads the disk: not to be called on the runtime.
    fn entries(&self) -> Result<Told, Unknown>;
}

/// The record of this run: the handle the core's state holds, not a path
/// to open anew (finding R5-M5), and the seals.
pub(crate) struct RunRecords {
    panes: IsolatedPanes,
    seals: Seals,
}

impl RunRecords {
    pub(crate) fn new(panes: IsolatedPanes, seals: Seals) -> Self {
        Self { panes, seals }
    }
}

impl IsolationRecords for RunRecords {
    fn entries(&self) -> Result<Told, Unknown> {
        let told = read_side::entries_of(&self.panes).map_err(|_| Unknown)?;
        Ok(Told {
            known_since_ms: told.known_since_ms.ok_or(Unknown)?,
            records: told.records.into_iter().map(told_record).collect(),
            // Asked after the entries were read: a vault that was set up in
            // between counts.
            vouched: vouched(self.seals.state()),
        })
    }
}

/// Whether an entry without a seal may say that something did not run
/// isolated: only where there is no vault and none was seen. Every state is
/// named, so that a new one is decided here.
fn vouched(state: SealState) -> bool {
    match state {
        SealState::NoVault => true,
        SealState::AfterVault
        | SealState::Locked
        | SealState::Gone
        | SealState::Unreadable
        | SealState::Open { .. } => false,
    }
}

/// An entry as the page shows it.
fn told_record(told: Record) -> ToldRecord {
    let Record {
        kept,
        counts_until_ms,
    } = told;
    let entry = kept.entry;
    ToldRecord {
        record: IsolatedPaneRecord {
            id: kept.id,
            pane: PaneId(entry.pane),
            held_in: entry.held_in,
            profile: entry.profile,
            since_ms: entry.since_ms,
            until_ms: entry.until_ms,
            by: match entry.how {
                IsolatedHow::User => IsolatedBy::User,
                IsolatedHow::Profile
                | IsolatedHow::Carried
                | IsolatedHow::Provisional
                | IsolatedHow::PlaceUnusable => IsolatedBy::Began,
            },
            ended: entry.ended.map(|ended| match ended {
                Ended::Lifted => IsolationEnd::Lifted,
                Ended::Gone => IsolationEnd::PaneGone,
            }),
        },
        counts_until_ms,
    }
}

/// The time an isolation of a pane ran, by the clock of this machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interval {
    pub since_ms: u64,
    /// `None`: it runs, or nobody knows that it ended.
    pub until_ms: Option<u64>,
}

/// What is known of the isolations on one machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    pub intervals: Vec<Interval>,
    /// [`Told::known_since_ms`].
    pub since_ms: u64,
}

/// A machine: where a login leads (finding R5-M7). Two profiles that lead
/// to the same account are one machine, and so is this machine whether a
/// pane runs on it directly or through a profile that points back to it.
///
/// What cannot be told here stays apart: one host reached under two names
/// (a name and its address, two names of one address) is two machines.
/// Two different hosts behind different jump hosts that carry the same
/// name, user and port are one: that only finds more isolations, never
/// fewer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Machine {
    /// This machine.
    This,
    /// The account a profile logs in to.
    Host {
        /// In small letters, without a dot at its end.
        host: String,
        /// Empty where the profile names none.
        user: String,
        port: u16,
    },
}

/// What this machine calls itself and who runs Mimir on it, for telling a
/// profile that points back here.
#[derive(Debug, Clone, Copy)]
pub struct Here<'a> {
    /// The host name of this machine.
    pub name: &'a str,
    /// The name of the user who runs Mimir, where it is known.
    pub user: Option<&'a str>,
}

impl Machine {
    /// The machine a login leads to. It is this machine if the host is
    /// `localhost`, a loopback address or this machine's own name, and the
    /// user is the one who runs Mimir or none is named: as far as that can
    /// be told without asking a name service. A profile whose `ssh`
    /// configuration sends such a login elsewhere is taken for this
    /// machine all the same; that shares more isolations, never fewer.
    pub fn of_login(host: &str, user: &str, port: u16, here: Here<'_>) -> Self {
        let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
        let own = here.name.trim().trim_end_matches('.').to_ascii_lowercase();
        let loops_back = matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1" | "[::1]")
            || (!own.is_empty() && host == own);
        let same_user = user.is_empty() || here.user.is_some_and(|me| me == user);
        if loops_back && same_user {
            return Machine::This;
        }
        Machine::Host {
            host,
            user: user.to_owned(),
            port: if port == 0 { SSH_PORT } else { port },
        }
    }
}

/// The intervals in which panes of one machine ran isolated, out of all
/// records. `machine_of` says where the profile of a record leads; a
/// record without a profile is of this machine. A record whose profile
/// leads nowhere that can be told (it was deleted, it cannot be read)
/// counts for every machine: what is not known is not left out.
pub fn intervals_on(
    records: &[ToldRecord],
    machine: &Machine,
    machine_of: impl Fn(&str) -> Option<Machine>,
) -> Vec<Interval> {
    records
        .iter()
        .filter(|told| match told.record.profile.as_deref() {
            None => *machine == Machine::This,
            Some(profile) => machine_of(profile).is_none_or(|of_record| of_record == *machine),
        })
        .map(|told| Interval {
            since_ms: told.record.since_ms,
            until_ms: told.counts_until_ms,
        })
        .collect()
}

/// What Mimir knows of the times of a session file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileTimes {
    /// When the file was changed last, by the clock of its machine.
    pub modified_ms: u64,
    /// The earliest time a line of the file names, and only where the
    /// whole file was read and no line of it could hide an earlier one:
    /// then the session did not begin before it. `None` otherwise.
    pub began_ms: Option<u64>,
}

/// Whether resuming a session opens its pane isolated (`docs/SPEC.md`,
/// "Fortsetzen, isoliert"): a recorded isolation of a pane on its machine
/// touches the lifetime of its file as far as Mimir can tell, or that
/// cannot be decided. `known` is what is known of the machine of the
/// session ([`intervals_on`]); `on_host` says that the machine is not this one;
/// `file` is `None` where nothing is known of the file's times; `now_ms`
/// is the clock of this machine.
///
/// It errs towards isolated; the user lifts the isolation of the new pane
/// as usual. The steps are those of the specification, in their order.
pub fn resume_isolated(
    known: &Result<Known, Unknown>,
    on_host: bool,
    file: Option<FileTimes>,
    now_ms: u64,
) -> bool {
    // 1. The records cannot be read: nothing is known.
    let Ok(Known {
        intervals,
        since_ms: known_since,
    }) = known
    else {
        return true;
    };
    // 2. A host's files carry the host's clock, the records this
    // machine's: no comparison holds. And nothing is compared with times
    // nobody read.
    let (false, Some(file)) = (on_host, file) else {
        return true;
    };
    // 3. The session began before the records are whole, or nobody read
    // when it began: what ran isolated then is not known.
    let Some(began) = file.began_ms else {
        return true;
    };
    if began <= known_since.saturating_add(MARGIN_MS) {
        return true;
    }
    // A record that began after now was written by another clock than
    // the one that runs: the clock was set back since, and no time of
    // this machine says "before" or "after" any more (finding R5-L6).
    if intervals
        .iter()
        .any(|interval| interval.since_ms > now_ms.saturating_add(MARGIN_MS))
    {
        return true;
    }
    // No pane of that machine ran isolated since the records are whole.
    if intervals.is_empty() {
        return false;
    }
    let earliest_since = intervals.iter().map(|interval| interval.since_ms).min();
    // `None` as soon as one still runs, or its end is not known.
    let latest_until = intervals
        .iter()
        .try_fold(0, |latest: u64, interval| Some(latest.max(interval.until_ms?)));
    // 4. Last changed before the first isolation began.
    if earliest_since.is_some_and(|since| file.modified_ms.saturating_add(MARGIN_MS) < since) {
        return false;
    }
    // 5. Begun after the last isolation ended, where every isolation has an
    // end.
    if let Some(latest) = latest_until {
        if began > latest.saturating_add(MARGIN_MS) {
            return false;
        }
    }
    // 6. It cannot be decided.
    true
}

#[cfg(test)]
#[path = "isolation_read_tests.rs"]
mod tests;
