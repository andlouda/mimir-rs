//! What of the keyring's client can be held without a bus. The client
//! itself is tested against a stand-in on a private bus
//! (`tests/keyring_system.rs`, `tests/keyring_lists.rs`).

use super::*;

/// Finding KR-H1: a thread that died without a word is a refusal and heard
/// at once; only a thread that is still at work when the patience is over
/// is slow.
///
/// Would fail if: `word_of` made `Slow` of every failure to hear.
#[test]
fn a_thread_that_died_is_a_refusal_and_not_a_slow_keyring() {
    let (word, heard) = mpsc::sync_channel(1);
    let began = Instant::now();
    let dead: std::thread::JoinHandle<()> = std::thread::spawn(move || {
        let _word = word;
        // Unwinds as a panic does, without the text of one in the output.
        std::panic::resume_unwind(Box::new("a panic of the test"));
    });
    let patience = Duration::from_secs(60);
    assert!(matches!(
        word_of(&heard, patience),
        Err(KeyringError::Refused)
    ));
    assert!(began.elapsed() < patience);
    assert!(dead.join().is_err());

    let (_word, heard) = mpsc::sync_channel(1);
    assert!(matches!(
        word_of(&heard, Duration::from_millis(20)),
        Err(KeyringError::Slow)
    ));
}
