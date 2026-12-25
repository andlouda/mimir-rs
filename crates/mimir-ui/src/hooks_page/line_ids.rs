//! The row of a host that reports without ids, on the page "Hooks"
//! (docs/SPEC.md, "Was den Host verlässt"; finding AI-1 of the re-review
//! of 25 December 2026).
//!
//! The reporting command of a host passes the session and the ids of a
//! call on. A host with entries of before that, or with an interpreter
//! that has no JSON parser, reports without them: Mimir then counts the
//! calls that wait and cannot tell them apart. The core counts the lines
//! of both kinds ([`mimir_proto::HostLines`]) and decides; the page only
//! has the words, and none while ids arrive or nothing has arrived.

use mimir_proto::HostHooks;
use rust_i18n::t;

use super::MISSING_MARK;

/// The name of the row.
pub fn ids_title() -> String {
    t!("hooks.host_ids").into_owned()
}

/// What the page says of a host that reports without ids, with its mark;
/// `None` for a host whose lines name a session, and for one from which no
/// line of an event has come in this run.
pub fn without_ids_text(hooks: &HostHooks) -> Option<(&'static str, String)> {
    hooks.lines.without_ids().then(|| {
        (
            MISSING_MARK,
            t!("hooks.host_ids_without").into_owned(),
        )
    })
}
