//! What a program built with test mode writes into the audit log about its
//! test interface (`docs/SPEC.md`, "Testmodus"; findings T4, S1 and T7 of
//! the audit of 25 December 2026).
//!
//! The test interface is outside the levels and the questions of AI
//! access: it does what the window does. It is therefore not in a release
//! program at all (this module and `crate::control` are compiled only with
//! the feature `test-mode`), and a run that has it says so in the log: one
//! line when the socket opens, and for every request what really came of
//! it. A request that is carried out has the line `allowed`, written
//! before anything is done; one that then fails has a second line
//! `refused` with the reason, so that `allowed` alone means "done, and
//! answered without an error". A request that is refused before anything
//! is done (an isolated pane) has the line `refused` only. A line holds
//! fixed words and the number of a pane, never anything of a request
//! itself.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use mimir_proto::control::RefusalCode;
use mimir_proto::ErrorCode;

use crate::audit::{AuditEntry, AuditOutcome, AuditSink};

/// The role of every such line: the one a test has as a client, too.
pub const ROLE: &str = "test";
/// Who such a line is from. No client chose this name.
pub const CLIENT: &str = "test-socket";
/// The test socket was opened: this run can be driven through it.
pub const OPENED: &str = "test_interface_opened";
/// A request for the core came in through the test socket.
pub const CORE_REQUEST: &str = "test_request_core";
/// A request for the window came in through the test socket.
pub const WINDOW_REQUEST: &str = "test_request_window";
/// The words of the lines above: the only ones the log takes beside the
/// role [`ROLE`] that are no tool of a client (`crate::audit`).
pub const WORDS: [&str; 3] = [OPENED, CORE_REQUEST, WINDOW_REQUEST];

/// How a request that was let in and then failed stands in the log: by
/// the reason the core or the window gave, as far as the log has a word
/// for it. `invalid` stands for every other error: the log's words are a
/// closed list, and the sentence of an error is no thing it holds.
pub fn failed(code: ErrorCode) -> AuditOutcome {
    AuditOutcome::Refused(match code {
        ErrorCode::UnknownPane => RefusalCode::UnknownPane,
        ErrorCode::Busy => RefusalCode::Busy,
        ErrorCode::Locked => RefusalCode::Locked,
        _ => RefusalCode::Invalid,
    })
}

/// How a request for an isolated pane stands in the log: refused, before
/// anything was done. The number of the pane is not in that line.
pub const ISOLATED: AuditOutcome = AuditOutcome::Refused(RefusalCode::Isolated);

/// The line for one of [`WORDS`]. `pane` is the pane a request names,
/// `outcome` what came of it.
pub fn entry(word: &'static str, pane: Option<u64>, outcome: AuditOutcome) -> AuditEntry {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        });
    AuditEntry {
        time,
        role: ROLE,
        client: CLIENT.to_owned(),
        tool: word,
        level: None,
        pane,
        profile: None,
        key: None,
        size: None,
        local_port: None,
        remote_port: None,
        ssh_key: None,
        address: None,
        allowed_by: None,
        named: false,
        outcome,
    }
}

/// Writes the line for one of [`WORDS`], away from the runtime's own
/// threads. `false` where it could not be written: whoever asked then does
/// not do what the line would have told of.
pub async fn note(
    log: Arc<dyn AuditSink>,
    word: &'static str,
    pane: Option<u64>,
    outcome: AuditOutcome,
) -> bool {
    let line = entry(word, pane, outcome);
    tokio::task::spawn_blocking(move || log.record(&line).is_ok())
        .await
        .unwrap_or(false)
}
