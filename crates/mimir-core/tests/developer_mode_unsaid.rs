//! What a stored developer mode says where it does not say whether it goes
//! off with every start (`docs/SPEC.md`, "Entwicklermodus"; finding T6 of
//! the audit of texts and defaults of 25 December 2026).

use mimir_core::access::DeveloperMode;
use serde_json::json;

/// An entry written before the field existed, or by another hand, kept the
/// mode on over every start: a missing word read as the unsafe one.
///
/// Fails if `DeveloperMode::off_at_start` goes back to `#[serde(default)]`.
#[test]
fn an_entry_that_does_not_say_goes_off_with_every_start() {
    let unsaid: DeveloperMode =
        serde_json::from_value(json!({"on": true, "ssh": true})).expect("an entry without it");
    assert!(unsaid.off_at_start);
    assert_eq!(unsaid.off_at_start, DeveloperMode::LEAST.off_at_start);
    assert!(unsaid.on && unsaid.ssh, "the other switches are as written");
}

/// What the user chose stays what it is: the fix reads a missing word, not
/// a written one.
#[test]
fn an_entry_that_says_so_stays_over_a_start() {
    let said: DeveloperMode =
        serde_json::from_value(json!({"on": true, "ssh": false, "off_at_start": false}))
            .expect("an entry with it");
    assert!(!said.off_at_start);
    let kept = serde_json::to_value(said).expect("written again");
    assert_eq!(kept["off_at_start"], false, "it is always written");
}
