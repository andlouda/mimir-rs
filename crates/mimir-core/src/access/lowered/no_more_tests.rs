//! The one comparison by which Mimir seals something it read from a file
//! ([`super::is_no_more`]), one test per kind. This is where finding C1 of
//! the review of 24 December 2026 would come back: a comparison that says
//! "no more" of something that is more would let a planted entry get the
//! seal of the user's.

use mimir_proto::control::Level;
use serde_json::{json, Value};

use super::super::{
    LevelValue, SealedKind, SessionPlace, DEVELOPER_KIND, PANE_LEVEL_KIND, RULE_KIND,
};
use super::is_no_more;
use crate::sets::{PANE_SETS_KIND, REVIEW, SET_KIND};

const SET: &str = "aa11aa11aa11aa11aa11aa11aa11aa11";
const OTHER_SET: &str = "bb11bb11bb11bb11bb11bb11bb11bb11";

fn level(session: &str, highest: Level) -> Value {
    let place = SessionPlace::sound(None, session.to_owned()).expect("a session");
    serde_json::to_value(LevelValue::of(&place, highest)).unwrap()
}

fn choice(session: &str, created: u64, sets: &[&str]) -> Value {
    json!({"profile": null, "session": session, "created": created, "sets": sets})
}

/// Fails if a level that is higher, one of another session, or an entry
/// that is not exactly what Mimir writes passes for "no more".
#[test]
fn a_level_is_no_more_only_for_the_same_session_and_no_higher() {
    let sealed = level("pane-1", Level::Write);
    for lower in [Level::Read, Level::Navigate, Level::Write] {
        assert!(is_no_more(
            PANE_LEVEL_KIND,
            &level("pane-1", lower),
            &sealed
        ));
    }
    assert!(!is_no_more(
        PANE_LEVEL_KIND,
        &level("pane-1", Level::Run),
        &sealed
    ));
    assert!(!is_no_more(
        PANE_LEVEL_KIND,
        &level("pane-2", Level::Read),
        &sealed
    ));
    // A level that cannot be told reads as the lowest elsewhere; here it is
    // not sealed as a guess.
    let mut untold = level("pane-1", Level::Read);
    untold["highest"] = json!("lowest");
    assert!(!is_no_more(PANE_LEVEL_KIND, &untold, &sealed));
    let mut with_more = level("pane-1", Level::Read);
    with_more["grants"] = json!(true);
    assert!(!is_no_more(PANE_LEVEL_KIND, &with_more, &sealed));
    // And the seal's own content has to be one as well.
    assert!(!is_no_more(
        PANE_LEVEL_KIND,
        &level("pane-1", Level::Read),
        &untold
    ));
}

/// Fails if a choice with a set the sealed one did not have, one of another
/// session or of another making of the session, or one Mimir could not have
/// written passes for "no more".
#[test]
fn a_choice_of_sets_is_no_more_only_for_the_same_session_and_no_other_set() {
    let sealed = choice("pane-1", 7, &[SET, REVIEW]);
    for fewer in [&[SET, REVIEW][..], &[SET][..], &[REVIEW][..], &[][..]] {
        assert!(is_no_more(
            PANE_SETS_KIND,
            &choice("pane-1", 7, fewer),
            &sealed
        ));
    }
    assert!(!is_no_more(
        PANE_SETS_KIND,
        &choice("pane-1", 7, &[OTHER_SET]),
        &sealed
    ));
    assert!(!is_no_more(
        PANE_SETS_KIND,
        &choice("pane-1", 7, &[SET, REVIEW, OTHER_SET]),
        &sealed
    ));
    assert!(!is_no_more(
        PANE_SETS_KIND,
        &choice("pane-2", 7, &[SET]),
        &sealed
    ));
    assert!(!is_no_more(
        PANE_SETS_KIND,
        &choice("pane-1", 8, &[SET]),
        &sealed
    ));
    let mut with_more = choice("pane-1", 7, &[SET]);
    with_more["grants"] = json!(true);
    assert!(!is_no_more(PANE_SETS_KIND, &with_more, &sealed));
    assert!(!is_no_more(
        PANE_SETS_KIND,
        &choice("pane-1", 7, &["no id"]),
        &sealed
    ));
    assert!(!is_no_more(PANE_SETS_KIND, &json!("nonsense"), &sealed));
}

/// Fails if any other kind can be sealed by comparison: a rule, a set and
/// the developer mode are confirmed by the user or not sealed at all.
#[test]
fn no_other_kind_is_ever_no_more() {
    let same = json!({"on": false, "ssh": false, "off_at_start": true});
    for kind in [
        RULE_KIND,
        SET_KIND,
        DEVELOPER_KIND,
        SealedKind::Profile.store_kind(),
        SealedKind::Session.store_kind(),
    ] {
        assert!(!is_no_more(kind, &same, &same), "{kind}");
    }
}
