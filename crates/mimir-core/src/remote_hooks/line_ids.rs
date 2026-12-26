//! Whether the lines of events a forwarded socket takes name a session
//! (finding AI-1 of the re-review of 25 December 2026; `docs/SPEC.md`,
//! "Was den Host verlässt").
//!
//! Every input of Claude Code has a `session_id`, and the reporting
//! command of a host passes it on. A line of an event without one came
//! from an entry of before the ids, from a host whose interpreter has no
//! JSON parser, or from an input over the bound. The server of a forwarded
//! socket counts both kinds, before it decides whether the core takes the
//! line; the page "Hooks" says of a host from which only lines without a
//! session come that it reports without ids
//! ([`mimir_proto::HostLines::without_ids`]).
//!
//! Two numbers per forwarded socket, since it was forwarded. Nothing of a
//! line is kept, and nothing is logged here.

use std::sync::atomic::{AtomicU64, Ordering};

use mimir_proto::HostLines;

/// The count of one forwarded socket.
#[derive(Debug, Default)]
pub(crate) struct LineIds {
    with_session: AtomicU64,
    without_session: AtomicU64,
}

impl LineIds {
    /// One more line of an event was read, with a session or without.
    pub(crate) fn saw(&self, names_session: bool) {
        let count = if names_session {
            &self.with_session
        } else {
            &self.without_session
        };
        // A count that is full stays full: it never turns to 0, which
        // would read as "no such line came".
        let _ = count.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |now| {
            now.checked_add(1)
        });
    }

    /// What was counted so far.
    pub(crate) fn told(&self) -> HostLines {
        HostLines {
            with_session: self.with_session.load(Ordering::Relaxed),
            without_session: self.without_session.load(Ordering::Relaxed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks;

    /// What the server does with a line, as `take` in `remote_hooks.rs`
    /// does it: read, then counted, whatever the core makes of it after.
    fn take(ids: &LineIds, line: &[u8]) {
        if let Some((_, event)) = hooks::parse_line(line) {
            ids.saw(event.session_id.is_some());
        }
    }

    const MARK: &str = "0123456789abcdef0123456789abcdef";

    fn line(rest: &str) -> Vec<u8> {
        format!("{{\"v\":1,\"mark\":\"{MARK}\",\"event\":{{\"hook_event_name\":\"Stop\"{rest}}}}}")
            .into_bytes()
    }

    /// Guards [`LineIds::saw`] and the place it is called from in
    /// `remote_hooks::take` (before the filter `is_remote_event`): with the
    /// two counters swapped, or with the call moved behind the filter (so
    /// that on a core that refuses lines with ids nothing with a session
    /// is ever counted), the host below reads as "without ids" although
    /// its lines name a session.
    #[test]
    fn lines_of_events_are_counted_by_whether_they_name_a_session() {
        let ids = LineIds::default();
        assert_eq!(ids.told(), HostLines::default());
        assert!(!ids.told().without_ids());

        // An entry of before the ids, or a host without a JSON parser.
        take(&ids, &line(""));
        take(&ids, &line(""));
        assert_eq!(ids.told().without_session, 2);
        assert_eq!(ids.told().with_session, 0);
        assert!(ids.told().without_ids());

        // What is no line of an event is not counted: it says nothing
        // about the entries of the host.
        take(&ids, b"not a line");
        take(&ids, &line(",\"prompt\":\"something said\""));
        take(&ids, &line(",\"session_id\":\"with a blank\""));
        assert_eq!(ids.told().without_session, 2);
        assert_eq!(ids.told().with_session, 0);

        // The first line with a session: the host has the new entries.
        take(
            &ids,
            &line(",\"session_id\":\"s-1\",\"tool_use_id\":\"t1\""),
        );
        assert_eq!(ids.told().with_session, 1);
        assert!(!ids.told().without_ids());
        // A line without ids beside it (an input over the bound) changes
        // nothing about that.
        take(&ids, &line(""));
        assert_eq!(ids.told().without_session, 3);
        assert!(!ids.told().without_ids());
    }

    /// Guards `checked_add` in [`LineIds::saw`]: with `fetch_add`, a count
    /// that is full wraps to 0.
    #[test]
    fn a_full_count_stays_full() {
        let ids = LineIds::default();
        ids.without_session.store(u64::MAX, Ordering::Relaxed);
        ids.saw(false);
        assert_eq!(ids.told().without_session, u64::MAX);
        assert!(ids.told().without_ids());
    }
}
