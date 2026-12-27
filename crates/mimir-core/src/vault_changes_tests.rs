//! Which answers become a line of the log. The requests themselves are asked
//! in `tests/vault_actions_log.rs`; the takeover of an old vault only here.

use super::*;
use mimir_proto::KeyHeld;

fn log() -> (tempfile::TempDir, SecurityLog) {
    let place = tempfile::tempdir().unwrap();
    let log = SecurityLog::open(place.path());
    (place, log)
}

fn words(log: &SecurityLog) -> Vec<String> {
    let read = log.log().unwrap().recent(50).unwrap();
    read.entries.into_iter().map(|entry| entry.tool).collect()
}

fn error(code: ErrorCode) -> Response {
    Response::Error {
        code,
        message: String::new(),
    }
}

/// Fails for a change whose word the log does not take, or whose line is
/// written although it was refused.
#[test]
fn a_change_that_was_made_is_one_line_and_a_refused_one_is_none() {
    let (_place, log) = log();
    let held = Response::KeyHeld {
        why: KeyHeld::NotAPin,
        tries: None,
    };
    for change in VaultChange::ALL {
        assert!(crate::audit::VAULT_ACTIONS.contains(&change.word()));
        told(&log, change, error(ErrorCode::Unavailable));
        told(&log, change, held.clone());
        assert_eq!(told(&log, change, Response::Done), Response::Done);
    }
    assert_eq!(words(&log), VaultChange::ALL.map(VaultChange::word));
    assert_eq!(log.state().waiting, 0);
}

/// Fails if a key that was not touched or not there counts as a wrong one, or
/// if a wrong master password is written a second time as a wrong key.
#[test]
fn only_a_wrong_pin_or_a_strange_key_is_a_wrong_key() {
    let (_place, log) = log();
    let refused = |why| Response::KeyRefused { why, tries: None };
    for why in [
        KeyRefusal::NoKey,
        KeyRefusal::NotTouched,
        KeyRefusal::NotSupported,
        KeyRefusal::Other,
    ] {
        key_tried(&log, true, refused(why));
    }
    key_tried(&log, true, Response::Done);
    key_tried(&log, true, error(ErrorCode::Busy));
    key_tried(&log, false, error(ErrorCode::WrongSecret));
    assert!(words(&log).is_empty());
    for why in [
        KeyRefusal::WrongPin,
        KeyRefusal::NeedsReplug,
        KeyRefusal::Locked,
    ] {
        key_tried(&log, false, refused(why));
    }
    key_tried(&log, true, error(ErrorCode::WrongSecret));
    assert_eq!(words(&log), ["vault_key_wrong"; 4]);
}
