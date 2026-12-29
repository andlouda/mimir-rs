//! Tests of the note that a key was proved (`key_grant.rs`).

use super::*;

/// Fails if a grant is taken twice, in another opening of the vault, while
/// it is locked, or after its time; or if one that did not fit stays.
#[test]
fn a_grant_is_for_one_request_in_its_opening_and_its_time() {
    let now = Instant::now();
    let just_in_time = now + LASTS - Duration::from_millis(1);
    for (opening, at, fits) in [
        (Some(4), now, true),
        (Some(4), just_in_time, true),
        (Some(4), now + LASTS, false),
        (Some(5), now, false),
        (Some(3), now, false),
        (None, now, false),
    ] {
        let grant = KeyGrant::default();
        assert!(grant.take(Some(4), now).is_none(), "none was given");
        grant.give(4, now);
        assert_eq!(grant.take(opening, at).is_some(), fits, "{opening:?}");
        assert!(grant.take(Some(4), now).is_none(), "taken or gone");
    }
}

/// Fails if more than [`ATTEMPTS`] attempts may fail with one proof, or if a
/// failed one gives the time back.
#[test]
fn three_attempts_may_fail_and_the_time_goes_on() {
    let now = Instant::now();
    let grant = KeyGrant::default();
    grant.give(1, now);
    for attempt in 1..=ATTEMPTS {
        let taken = grant.take(Some(1), now).expect("still there");
        grant.failed(taken);
        let there = attempt < ATTEMPTS;
        let expected = if there {
            "KeyGrant(there)"
        } else {
            "KeyGrant(not there)"
        };
        assert_eq!(format!("{grant:?}"), expected, "after {attempt}");
    }
    assert!(grant.take(Some(1), now).is_none());

    grant.give(1, now);
    let taken = grant.take(Some(1), now).unwrap();
    grant.failed(taken);
    assert!(grant.take(Some(1), now + LASTS).is_none());
}

/// Fails if a request that was under way when the user cancelled gives the
/// grant back.
#[test]
fn a_cancelled_grant_does_not_come_back() {
    let now = Instant::now();
    let grant = KeyGrant::default();
    grant.give(1, now);
    grant.forget();
    assert!(grant.take(Some(1), now).is_none());

    grant.give(1, now);
    let taken = grant.take(Some(1), now).unwrap();
    grant.forget();
    grant.failed(taken);
    assert!(grant.take(Some(1), now).is_none());
}
