//! Whether the lines an SSH host sends for the events of Claude Code carry
//! ids (`docs/SPEC.md`, "Hooks über SSH", "Was den Host verlässt"; finding
//! AI-1 of the re-review of 25 December 2026).
//!
//! Every input Claude Code hands a hook has a `session_id`. The reporting
//! command of a host passes it on with the ids of the call, so a line of
//! an event that has none came from an entry of before the ids, or from a
//! host whose interpreter has no JSON parser, or from an input over the
//! bound. A host from which only such lines come reports without ids: the
//! core then counts waits and cannot tell them apart, and the page "Hooks"
//! says so. Two numbers and one rule; nothing of a line is in here.

use serde::{Deserialize, Serialize};

/// How many lines of events a forwarded socket took in this run, by
/// whether they named a session. Counted before the core decides whether
/// it takes the line, and since the socket was forwarded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostLines {
    /// Lines of events with a `session_id`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub with_session: u64,
    /// Lines of events without one.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub without_session: u64,
}

/// For `skip_serializing_if`, which hands a reference.
fn is_zero(count: &u64) -> bool {
    *count == 0
}

impl HostLines {
    /// No line of an event has arrived: nothing is known, nothing is said.
    pub fn is_empty(&self) -> bool {
        self.with_session == 0 && self.without_session == 0
    }

    /// The host reports without ids: lines of events have arrived in this
    /// run and not one of them named a session. One line with a session is
    /// enough to say nothing: such a host has the new entries, and a line
    /// without ids beside them is an input over the bound or an old entry
    /// that stands beside the new one.
    pub fn without_ids(&self) -> bool {
        self.without_session > 0 && self.with_session == 0
    }
}

#[cfg(test)]
mod tests {
    use super::HostLines;

    fn lines(with_session: u64, without_session: u64) -> HostLines {
        HostLines {
            with_session,
            without_session,
        }
    }

    /// Guards [`HostLines::without_ids`]: with `&& self.with_session == 0`
    /// taken out, a host that has the new entries is called "without ids"
    /// for one large input; with `> 0` turned into `>= 0`, a host that has
    /// sent nothing yet is.
    #[test]
    fn a_host_reports_without_ids_only_when_lines_came_and_none_named_a_session() {
        assert!(!lines(0, 0).without_ids());
        assert!(lines(0, 1).without_ids());
        assert!(lines(0, u64::MAX).without_ids());
        assert!(!lines(1, 0).without_ids());
        assert!(!lines(1, 1).without_ids());
        assert!(!lines(1, u64::MAX).without_ids());
        assert!(lines(0, 0).is_empty());
        assert!(!lines(0, 1).is_empty());
        assert!(!lines(1, 0).is_empty());
    }

    /// Guards the two `skip_serializing_if` and `default` of the fields: a
    /// status of before this field reads as "nothing known", and nothing
    /// is written for a host that sent nothing.
    #[test]
    fn nothing_counted_is_nothing_on_the_wire_and_an_unknown_field_is_refused() {
        assert_eq!(serde_json::to_string(&lines(0, 0)).unwrap(), "{}");
        assert_eq!(
            serde_json::to_string(&lines(2, 0)).unwrap(),
            r#"{"with_session":2}"#
        );
        assert_eq!(
            serde_json::to_string(&lines(0, 3)).unwrap(),
            r#"{"without_session":3}"#
        );
        assert_eq!(
            serde_json::from_str::<HostLines>("{}").unwrap(),
            lines(0, 0)
        );
        let both = r#"{"with_session":1,"without_session":4}"#;
        assert_eq!(
            serde_json::from_str::<HostLines>(both).unwrap(),
            lines(1, 4)
        );
        assert!(serde_json::from_str::<HostLines>(r#"{"session_id":"s"}"#).is_err());
    }
}
