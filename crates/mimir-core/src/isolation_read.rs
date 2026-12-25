//! What the earlier sessions need to know of the panes that ran isolated,
//! read through one seam (`docs/SPEC.md`, "Isolierte Panes: was
//! festgehalten wird").
//!
//! **This module writes nothing and defines no kind of entry.** The record
//! that a pane runs or ran isolated is kept by the branch
//! `w-isolation-keep`, which lands before this one. Until both are in,
//! the core holds [`NotConnected`], which answers [`Unknown`]: every
//! session then resumes isolated, and the page of sessions says that the
//! records cannot be read.
//!
//! # The one place to connect
//!
//! [`IsolationRecords`], a trait with one function. The core holds one
//! `Arc<dyn IsolationRecords>` in its state, made in one line where the
//! state is built (`core.rs`, the field `isolation`). Connecting is:
//! implement the trait for the handle the other branch keeps in the
//! core's state, and put that handle in the place of [`NotConnected`] in
//! that one line. Nothing else here changes.
//!
//! What is needed of `w-isolation-keep`'s writer, exactly:
//!
//! ```text
//! fn entries(&self) -> Result<Vec<Entry>, Unknown>
//! ```
//!
//! on the handle of its record that the core's `State` holds (not a path:
//! finding R5-M5 of the review of the earlier sessions), where an `Entry`
//! has the id of its store entry and the fields `pane`, `held_in`,
//! `profile`, `since_ms`, `until_ms`, `ended` (`"lifted"` or `"gone"`),
//! `lifted_ms`, `how`. The conditions, because [`resume_isolated`] rests
//! on them:
//!
//! - **Every entry**, of every run and every machine, and what this run
//!   was told counts at once, from the memory of the run, whether or not
//!   the disk took it. A pane isolated a moment ago whose entry was not
//!   written is an entry.
//! - **A failure closes.** A data place the run does not use (none, or one
//!   it refused: `w-store-open`'s `DataPlace::Unusable`), a store that
//!   does not open, a kind that cannot be listed, one file of the kind
//!   that is no entry, a witness of that branch that says "unknown":
//!   [`Unknown`], never an empty list and never the entries that did read.
//! - **If entries are ever taken out** (a bound, a deletion mark), what
//!   lay before the oldest one left is not known any more: [`Unknown`], or
//!   step 5 of the rule has to go.
//!
//! As that branch stands today (read at its commit 1310cfc6) it has none
//! of this yet: its entry is `closed_sessions::IsolatedPane { pane,
//! held_in, profile, since_ms, until_ms, by }`, where **`by` says who
//! lifted** the isolation (only with `until_ms`); it has no `ended`, no
//! `lifted_ms`, no `how`, and no read of all entries (its reads are
//! methods `begins_closed` and `begins_isolated` of `ClosedSessions`).
//! Its `by` must never be mapped to [`mimir_proto::IsolatedBy`], which
//! says how the isolation *began*.
//!
//! The fields fill `mimir_proto::IsolatedPaneRecord` like this:
//!
//! | here | from there |
//! | --- | --- |
//! | `id` | the id of the entry in the store |
//! | `pane`, `held_in`, `profile`, `since_ms`, `until_ms` | the same |
//! | `by` | `how`: isolated by the user -> `IsolatedBy::User`, began isolated -> `IsolatedBy::Began` |
//! | `ended` | `"lifted"` -> `IsolationEnd::Lifted`, `"gone"` -> `IsolationEnd::PaneGone`, none -> `None` |
//!
//! `lifted_ms` has no field of its own here: where `ended` is `lifted` it
//! is `until_ms`. If the two can differ there, the protocol type needs a
//! field `lifted_ms: Option<u64>`.
//!
//! # What is decided here, not there
//!
//! Three things a connector could get wrong are pure functions of this
//! module with tests of their own, so that connecting cannot open them:
//!
//! - **What counts as the end of an isolation** ([`interval_of`], finding
//!   R5-M6): only a lift. A pane that went while it was isolated has ended
//!   nothing if it was held in a session, which runs on.
//! - **Which entries are of one machine** ([`Machine`], [`intervals_on`],
//!   finding R5-M7): a machine is where a login leads, not the id of a
//!   profile.
//! - **The rule itself** ([`resume_isolated`]).

use mimir_proto::{IsolatedPaneRecord, IsolationEnd};

/// How far apart two times have to be to count as one after the other:
/// file times are coarse on some file systems.
pub const MARGIN_MS: u64 = 2_000;
/// The most entries one answer to the window shows.
pub const MAX_SHOWN: usize = 500;
/// The port `ssh` takes where a profile names none.
const SSH_PORT: u16 = 22;

/// The records of the isolated panes cannot be read. Never a reason to
/// take a session for one that did not run isolated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unknown;

/// The record of the isolated panes as this branch reads it. See the top
/// of this file for what an implementation has to keep to.
pub trait IsolationRecords: Send + Sync + 'static {
    /// Every record that a pane runs or ran isolated, in any order, the
    /// ones this run was told of included. Reads the disk: not to be
    /// called on the runtime.
    fn entries(&self) -> Result<Vec<IsolatedPaneRecord>, Unknown>;
}

/// The record while the branch that keeps it is not in: nothing is known.
#[derive(Debug, Clone, Copy, Default)]
pub struct NotConnected;

impl IsolationRecords for NotConnected {
    fn entries(&self) -> Result<Vec<IsolatedPaneRecord>, Unknown> {
        Err(Unknown)
    }
}

/// The time an isolation of a pane ran, by the clock of this machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interval {
    pub since_ms: u64,
    /// `None`: it runs, or nobody knows that it ended.
    pub until_ms: Option<u64>,
}

/// The interval a record stands for (finding R5-M6).
///
/// Only a lift ends an isolation. A pane that went while it was isolated
/// (`ended: gone`) has ended nothing where it was held in a session: the
/// session runs on without its pane (window closed, pane detached,
/// connection lost, Mimir ended), it stays isolated, and the agent in it
/// goes on writing. Such an interval has no end. The one exception is a
/// pane of this machine that was held in no session: its program ended
/// with it. A record without an end, or with an end and no time, has none.
pub fn interval_of(record: &IsolatedPaneRecord) -> Interval {
    let ended = match record.ended {
        Some(IsolationEnd::Lifted) => true,
        Some(IsolationEnd::PaneGone) => record.held_in.is_none() && record.profile.is_none(),
        None => false,
    };
    Interval {
        since_ms: record.since_ms,
        until_ms: record.until_ms.filter(|_| ended),
    }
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
    records: &[IsolatedPaneRecord],
    machine: &Machine,
    machine_of: impl Fn(&str) -> Option<Machine>,
) -> Vec<Interval> {
    records
        .iter()
        .filter(|record| match record.profile.as_deref() {
            None => *machine == Machine::This,
            Some(profile) => machine_of(profile).is_none_or(|of_record| of_record == *machine),
        })
        .map(interval_of)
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
/// cannot be decided. `intervals` are those of the machine of the session
/// ([`intervals_on`]); `on_host` says that the machine is not this one;
/// `file` is `None` where nothing is known of the file's times; `now_ms`
/// is the clock of this machine.
///
/// It errs towards isolated; the user lifts the isolation of the new pane
/// as usual. The steps are those of the specification, in their order.
pub fn resume_isolated(
    intervals: &Result<Vec<Interval>, Unknown>,
    on_host: bool,
    file: Option<FileTimes>,
    now_ms: u64,
) -> bool {
    // 1. The records cannot be read: nothing is known.
    let Ok(intervals) = intervals else {
        return true;
    };
    // 2. No pane of that machine ever ran isolated.
    if intervals.is_empty() {
        return false;
    }
    // 3. A host's files carry the host's clock, the records this
    // machine's: no comparison holds. And nothing is compared with times
    // nobody read.
    let (false, Some(file)) = (on_host, file) else {
        return true;
    };
    // A record that began after now was written by another clock than
    // the one that runs: the clock was set back since, and no time of
    // this machine says "before" or "after" any more (finding R5-L6).
    if intervals
        .iter()
        .any(|interval| interval.since_ms > now_ms.saturating_add(MARGIN_MS))
    {
        return true;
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
    // 5. Begun after the last isolation ended, where the whole file was
    // read and every isolation has an end.
    if let (Some(latest), Some(began)) = (latest_until, file.began_ms) {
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
