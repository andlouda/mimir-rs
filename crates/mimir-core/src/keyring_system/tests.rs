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

/// Finding KR-L1: what an error reply means follows from its name, whatever
/// shape zbus gives it.
///
/// Would fail if: `kind_of_name` lost one of the names, or took a keyring
/// that died in the middle of a call (`NoReply`) for a slow one.
#[test]
fn an_error_reply_is_judged_by_its_name() {
    let bus = |word: &str| failure::kind_of_name(&format!("org.freedesktop.DBus.Error.{word}"));
    for word in [
        "ServiceUnknown",
        "NameHasNoOwner",
        "NoReply",
        "Spawn.ServiceNotFound",
        "Spawn.ChildExited",
    ] {
        assert_eq!(bus(word), KeyringError::Missing, "{word}");
    }
    assert_eq!(bus("TimedOut"), KeyringError::Slow);
    assert_eq!(bus("AccessDenied"), KeyringError::Refused);
    assert_eq!(bus("UnknownObject"), KeyringError::Refused);
    assert_eq!(
        failure::kind_of_name("org.freedesktop.Secret.Error.IsLocked"),
        KeyringError::Locked
    );
    assert_eq!(
        failure::kind_of_name("org.example.ServiceUnknown"),
        KeyringError::Refused
    );
    assert!(failure::is_gone_name(
        "org.freedesktop.DBus.Error.UnknownObject"
    ));
    assert!(failure::is_gone_name(
        "org.freedesktop.Secret.Error.NoSuchObject"
    ));
    assert!(!failure::is_gone_name(
        "org.freedesktop.DBus.Error.AccessDenied"
    ));
}
