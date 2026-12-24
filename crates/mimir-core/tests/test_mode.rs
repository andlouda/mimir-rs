//! What a program built with test mode writes into the audit log about its
//! test interface (`docs/SPEC.md`, "Testmodus"). Compiled only with the
//! feature `test-mode`, like the module it tests; `ci/check.sh` runs it
//! with it.
#![cfg(feature = "test-mode")]

use std::sync::Arc;

use mimir_core::audit::{AuditEntry, AuditLog, AuditSink};
use mimir_core::test_mode::{self, CLIENT, CORE_REQUEST, OPENED, ROLE, WINDOW_REQUEST, WORDS};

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

    assert!(test_mode::note(log.clone(), OPENED, None).await);
    assert!(test_mode::note(log.clone(), CORE_REQUEST, Some(7)).await);
    assert!(test_mode::note(log.clone(), WINDOW_REQUEST, None).await);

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
        assert_eq!(value.get("pane").and_then(|pane| pane.as_u64()), pane, "{line}");
        // Nothing but these and the time: no field a request could fill.
        let mut keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.retain(|key| *key != "pane");
        assert_eq!(keys, ["client", "outcome", "role", "time", "tool"], "{line}");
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
                ..test_mode::entry(word, None)
            };
            assert!(log.record(&entry).is_err(), "{role} {word}");
        }
    }
    assert!(lines(place.path()).is_empty());
}
