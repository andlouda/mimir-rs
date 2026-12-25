//! What a program built with test mode writes into the audit log about its
//! test interface (`docs/SPEC.md`, "Testmodus"). Compiled only with the
//! feature `test-mode`, like the module it tests; `ci/check.sh` runs it
//! with it.
#![cfg(feature = "test-mode")]

use std::sync::Arc;

use mimir_core::audit::{AuditEntry, AuditLog, AuditOutcome, AuditSink};
use mimir_core::test_mode::{self, CLIENT, CORE_REQUEST, OPENED, ROLE, WINDOW_REQUEST, WORDS};
use mimir_proto::ErrorCode;

fn lines(directory: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(directory.join("audit.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Fails if `test_interface_word` in `crates/mimir-core/src/audit.rs` no
/// longer takes the words of the test interface beside the role `test`:
/// the lines would then not be written, and a run in test mode would leave
/// no trace of what came in through its socket.
#[tokio::test]
async fn every_word_of_the_test_interface_is_a_line_with_fixed_words_only() {
    let place = tempfile::tempdir().unwrap();
    let log: Arc<dyn AuditSink> = Arc::new(AuditLog::open(place.path()).unwrap());

    let allowed = AuditOutcome::Allowed;
    assert!(test_mode::note(log.clone(), OPENED, None, allowed).await);
    assert!(test_mode::note(log.clone(), CORE_REQUEST, Some(7), allowed).await);
    assert!(test_mode::note(log.clone(), WINDOW_REQUEST, None, allowed).await);

    let written = lines(place.path());
    assert_eq!(written.len(), WORDS.len());
    for (line, (word, pane)) in written.iter().zip([
        (OPENED, None),
        (CORE_REQUEST, Some(7)),
        (WINDOW_REQUEST, None::<u64>),
    ]) {
        let value: serde_json::Value = serde_json::from_str(line).unwrap();
        assert_eq!(value["role"], ROLE, "{line}");
        assert_eq!(value["client"], CLIENT, "{line}");
        assert_eq!(value["tool"], word, "{line}");
        assert_eq!(value["outcome"], "allowed", "{line}");
        assert_eq!(
            value.get("pane").and_then(|pane| pane.as_u64()),
            pane,
            "{line}"
        );
        // Nothing but these and the time: no field a request could fill.
        let mut keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.retain(|key| *key != "pane");
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["client", "outcome", "role", "time", "tool"],
            "{line}"
        );
    }
}

/// The words belong to the test interface alone: no client, whatever its
/// role, and nothing else in Mimir can use them for a line of its own.
///
/// Fails if `test_interface_word` stops asking for the role.
#[test]
fn no_other_role_writes_the_words_of_the_test_interface() {
    let place = tempfile::tempdir().unwrap();
    let log = AuditLog::open(place.path()).unwrap();

    for role in ["mcp", "built_in", "voice", "user", "hook", "login"] {
        for word in WORDS {
            let entry = AuditEntry {
                role,
                ..test_mode::entry(word, None, AuditOutcome::Allowed)
            };
            assert!(log.record(&entry).is_err(), "{role} {word}");
        }
    }
    assert!(lines(place.path()).is_empty());
}

/// Finding NT-L7 of the review of 25 December 2026: every line said
/// `allowed`, also for a request then refused for an isolated pane or
/// failing in the core. The log says what really came of a request.
///
/// Fails if `test_mode::failed` or `test_mode::ISOLATED` stop being
/// refusals, or the log stops taking them beside the words of the test
/// interface.
#[tokio::test]
async fn a_request_that_failed_or_was_refused_stands_as_refused_with_its_reason() {
    let place = tempfile::tempdir().unwrap();
    let log: Arc<dyn AuditSink> = Arc::new(AuditLog::open(place.path()).unwrap());

    let cases = [
        (test_mode::ISOLATED, "isolated"),
        (test_mode::failed(ErrorCode::UnknownPane), "unknown_pane"),
        (test_mode::failed(ErrorCode::Busy), "busy"),
        (test_mode::failed(ErrorCode::Locked), "locked"),
        // Every other error of the core or the window.
        (test_mode::failed(ErrorCode::Spawn), "invalid"),
        (test_mode::failed(ErrorCode::Unavailable), "invalid"),
    ];
    for (outcome, _) in cases {
        assert!(matches!(outcome, AuditOutcome::Refused(_)), "{outcome:?}");
        assert!(test_mode::note(log.clone(), CORE_REQUEST, None, outcome).await);
    }
    let written = lines(place.path());
    assert_eq!(written.len(), cases.len());
    for (line, (_, code)) in written.iter().zip(cases) {
        let value: serde_json::Value = serde_json::from_str(line).unwrap();
        assert_eq!(value["outcome"], "refused", "{line}");
        assert_eq!(value["code"], code, "{line}");
        assert_eq!(value["role"], ROLE, "{line}");
    }
}
