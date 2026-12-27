//! Tests of what the log says of a change of the ways (`vault_ways_log.rs`).

use super::*;

// Fails if a change of the ways made while they read "changed" or
// "lost" has no word, if adding a key while they read "changed" is not
// the confirmation, or if a word is not one the log takes.
#[test]
fn a_change_while_the_ways_are_not_vouched_for_has_its_word() {
    assert_eq!(
        word_of(Some(WaysStand::Changed), Act::KeyAdded),
        Some(WAYS_CONFIRMED)
    );
    assert_eq!(
        word_of(Some(WaysStand::Changed), Act::NewKey),
        Some(CHANGED_WHILE_DIFFERING)
    );
    for act in [Act::KeyAdded, Act::NewKey] {
        assert_eq!(
            word_of(Some(WaysStand::Lost), act),
            Some(CHANGED_WHILE_LOST)
        );
        assert_eq!(word_of(Some(WaysStand::Same), act), None);
        assert_eq!(word_of(Some(WaysStand::Interrupted), act), None);
        assert_eq!(word_of(None, act), None);
    }
    for word in WORDS {
        assert!(crate::audit::VAULT_ACTIONS.contains(&word), "{word}");
    }
}

// Fails if an answer of the hardware key that held the request back or
// refused it is taken for a change that was made: the log would say that
// the user confirmed the ways although nothing happened.
#[test]
fn a_key_that_was_held_or_refused_changed_nothing() {
    let refused = [
        Response::KeyHeld {
            why: mimir_proto::KeyHeld::Reserve,
            tries: None,
        },
        Response::KeyRefused {
            why: mimir_proto::KeyRefusal::WrongPin,
            tries: Some(5),
        },
    ];
    for answer in refused {
        assert!(is_refusal(&answer), "{answer:?}");
    }
    assert!(!is_refusal(&Response::Done));
}
