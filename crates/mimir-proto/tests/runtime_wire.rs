//! The words for what a pane runs in, as they stand in settings, messages
//! and the log.

use mimir_proto::{PaneRuntime, WhyNoBox};

/// Fails if a word changes, or if what is written is not what `word` says.
#[test]
fn a_runtime_and_a_reason_travel_as_their_words() {
    let words = PaneRuntime::ALL.map(|one| (serde_json::to_value(one).unwrap(), one.word()));
    for (written, word) in &words {
        assert_eq!(written, word);
    }
    assert_eq!(words.map(|(_, word)| word), ["plain", "box"]);
    let reasons = WhyNoBox::ALL.map(|one| (serde_json::to_value(one).unwrap(), one.word()));
    for (written, word) in &reasons {
        assert_eq!(written, word);
    }
}

/// Fails if the default is the open one, or if a word nobody knows (a
/// runtime of a later Mimir) is taken for one of these.
#[test]
fn the_default_is_the_box_and_an_unknown_word_is_no_runtime() {
    assert_eq!(PaneRuntime::default(), PaneRuntime::Box);
    assert!(serde_json::from_str::<PaneRuntime>("\"container\"").is_err());
    assert!(serde_json::from_str::<PaneRuntime>("\"\"").is_err());
}
