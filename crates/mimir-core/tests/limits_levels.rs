//! The highest level of a pane, from the register of the vault alone
//! (`docs/SPEC.md`, "Eine Einschränkung endet nur durch deinen Klick"; step 5
//! of the plan). What a file says beside it can only make a level lower.

mod takings;

use mimir_core::access::{Gate, PaneSession, SealedKind, PANE_LEVEL_KIND};
use mimir_core::limits::register::{Kept, Register};
use mimir_core::limits::{level, Limits, Place, Shown, Take, MAX_SESSIONS};
use mimir_proto::control::Level;
use serde_json::json;

use takings::{Setup, Vault, MADE, PLANTED};

const OTHER: &str = "pane-2";

fn show(gate: &Gate, pane: u64, session: &str) {
    gate.set_pane_session(
        pane,
        PaneSession {
            profile: None,
            session: session.to_owned(),
            created: MADE,
        },
    );
}

fn shown(session: &str) -> Shown {
    Shown {
        place: Place {
            profile: None,
            session: session.to_owned(),
        },
        made: Some(MADE),
        ours: false,
        by_profile: std::collections::BTreeSet::new(),
    }
}

fn register(setup: &Setup) -> Limits {
    match Register::new(setup.place.clone()).read(true) {
        Kept::Is(limits) => limits,
        other => panic!("a register that reads: {other:?}"),
    }
}

fn in_register(setup: &Setup, session: &str) -> Level {
    level(Some(&register(setup)), &[], &shown(session))
}

/// An open vault whose register is made, with pane 1 in its session.
fn settled() -> (Setup, Gate) {
    let setup = Setup::new(Vault::Open);
    let gate = setup.start();
    gate.settle_seals();
    (setup, gate)
}

fn restart(setup: &mut Setup) -> Gate {
    let gate = setup.restart_whole();
    show(&gate, 1, takings::SESSION);
    gate.settle_seals();
    gate
}

/// Fails if a click still writes an entry beside the register: whoever finds
/// one there could take it for the place where the level is kept.
#[test]
fn a_click_writes_the_register_and_no_entry() {
    let (mut setup, gate) = settled();
    for highest in [Level::Read, Level::Write, Level::Navigate] {
        assert!(gate.set_pane_level_unticketed(1, highest));
        assert_eq!(in_register(&setup, takings::SESSION), highest);
        assert!(setup.live(PANE_LEVEL_KIND).is_empty(), "{highest:?}");
        assert_eq!(gate.pane_level(1), highest);
    }
    let gate = restart(&mut setup);
    assert_eq!(gate.pane_level(1), Level::Navigate);
    assert!(gate.set_pane_level_unticketed(1, Level::Run));
    assert_eq!(restart(&mut setup).pane_level(1), Level::Run);
}

/// Finding H4 b, and every way a file was altered in the four reviews.
/// Fails if a level is read from an entry or its seal where the register
/// says one.
#[test]
fn whatever_is_planted_the_register_holds() {
    let (mut setup, gate) = settled();
    assert!(gate.set_pane_level_unticketed(1, Level::Navigate));
    let session = takings::SESSION;
    let planted = [
        json!({"profile": null, "session": session, "highest": 4}),
        json!({"profile": null, "session": session, "highest": 3}),
        json!({"profile": null, "session": OTHER, "highest": 4}),
    ];
    for value in planted {
        setup.plant(PANE_LEVEL_KIND, PLANTED, &value);
        assert_eq!(gate.pane_level(1), Level::Navigate, "{value}");
        let gate = restart(&mut setup);
        assert_eq!(gate.pane_level(1), Level::Navigate, "{value}, restarted");
        let _ = setup.store.delete(PANE_LEVEL_KIND, PLANTED);
        assert_eq!(gate.pane_level(1), Level::Navigate, "{value}, deleted");
        assert_eq!(in_register(&setup, session), Level::Navigate);
    }
}

/// Fails if `Gate::level_at_most` leaves no note while the vault is locked,
/// or if the opening does not take it in: the level would hang on a file.
#[test]
fn a_level_lowered_while_locked_reaches_the_register() {
    for restarted in [false, true] {
        let (mut setup, mut gate) = settled();
        setup.place.lock();
        assert!(gate.set_pane_level_unticketed(1, Level::Read));
        assert_eq!(setup.live(PANE_LEVEL_KIND).len(), 1, "a note keeps it");
        if restarted {
            gate = setup.restart_whole();
            show(&gate, 1, takings::SESSION);
        }
        assert_eq!(gate.pane_level(1), Level::Read);
        assert!(
            !gate.set_pane_level_unticketed(1, Level::Run),
            "raising waits for the vault"
        );
        setup.place.unlock();
        gate.settle_seals();
        assert_eq!(in_register(&setup, takings::SESSION), Level::Read);
        assert!(setup.live(PANE_LEVEL_KIND).is_empty(), "taken in");
        assert_eq!(restart(&mut setup).pane_level(1), Level::Read);
    }
}

/// Fails if raising goes by the count of its own window alone, or if the
/// notes of the session go before the register has said yes.
#[test]
fn a_level_is_raised_only_with_a_click_nothing_overtook() {
    let (mut setup, gate) = settled();
    assert!(gate.set_pane_level_unticketed(1, Level::Read));
    let note = json!({"profile": null, "session": takings::SESSION, "highest": 1});
    setup.plant(PANE_LEVEL_KIND, PLANTED, &note);
    let begun = gate.begin_unticketed(mimir_core::access::UserChange::PaneLevel {
        pane: 1,
        highest: Level::Run,
    });
    // Another window says no meanwhile.
    Register::new(setup.place.clone())
        .take(&Take::AtMost(shown(OTHER), Level::Read))
        .unwrap();
    assert!(!gate.finish(begun));
    assert_eq!(gate.pane_level(1), Level::Read);
    assert_eq!(setup.live(PANE_LEVEL_KIND), [PLANTED], "nothing went");
    assert_eq!(in_register(&setup, takings::SESSION), Level::Read);
    // The refused yes is no yes in the next run either.
    let gate = restart(&mut setup);
    assert_eq!(gate.pane_level(1), Level::Read);
    assert_eq!(in_register(&setup, takings::SESSION), Level::Read);
    setup.plant(PANE_LEVEL_KIND, PLANTED, &note);
    // Clicked with that seen, it does, and the note goes with it.
    assert!(gate.set_pane_level_unticketed(1, Level::Run));
    assert!(setup.live(PANE_LEVEL_KIND).is_empty());
    assert_eq!(restart(&mut setup).pane_level(1), Level::Run);
}

/// An entry does not say whose level it holds, so every session is at level 1.
/// The user raises one and takes something away before that is written. Fails if
/// the void yes has the entry go all the same (`settle_unreadable_levels`
/// outside `Gate::gives`): it was what held the other sessions down.
#[test]
fn a_void_yes_leaves_an_entry_that_does_not_say_whose_it_is() {
    let (setup, gate) = settled();
    setup.plant(PANE_LEVEL_KIND, PLANTED, &json!({"highest": 1}));
    assert_eq!(gate.pane_level(1), Level::Read);
    let begun = gate.begin_unticketed(mimir_core::access::UserChange::PaneLevel {
        pane: 1,
        highest: Level::Run,
    });
    gate.taken_away();
    assert!(!gate.finish(begun));
    assert_eq!(setup.live(PANE_LEVEL_KIND), [PLANTED]);
    assert_eq!(gate.pane_level(1), Level::Read);

    assert!(gate.set_pane_level_unticketed(1, Level::Run));
    assert!(setup.live(PANE_LEVEL_KIND).is_empty());
    assert_eq!(gate.pane_level(1), Level::Run);
}

/// The directory of the entries takes no change while the user raises a
/// session that a note holds back. Fails if the register stays lifted: the
/// file alone would hold it then, and whoever takes the file lifts it.
#[test]
fn a_raise_whose_note_cannot_go_leaves_the_register_as_it_was() {
    use std::os::unix::fs::PermissionsExt;

    let (setup, gate) = settled();
    assert!(gate.set_pane_level_unticketed(1, Level::Navigate));
    let note = json!({"profile": null, "session": takings::SESSION, "highest": 2});
    setup.plant(PANE_LEVEL_KIND, PLANTED, &note);
    let place = setup.directory.path().join(PANE_LEVEL_KIND);
    let mode = |mode| std::fs::set_permissions(&place, std::fs::Permissions::from_mode(mode));
    mode(0o500).unwrap();
    let raised = gate.set_pane_level_unticketed(1, Level::Run);
    mode(0o700).unwrap();
    assert!(!raised);
    assert_eq!(gate.pane_level(1), Level::Navigate);
    assert_eq!(in_register(&setup, takings::SESSION), Level::Navigate);
}

/// Fails if a level the register has no room for is told as kept and kept
/// nowhere, or if nothing on the page "AI" says that it waits.
#[test]
fn a_full_register_makes_a_note_and_says_so() {
    let (mut setup, gate) = settled();
    let other = Register::new(setup.place.clone());
    for number in 0..MAX_SESSIONS {
        let take = Take::AtMost(shown(&format!("full-{number}")), Level::Read);
        other.take(&take).unwrap();
    }
    assert!(gate.set_pane_level_unticketed(1, Level::Navigate));
    assert_eq!(gate.pane_level(1), Level::Navigate);
    let notes = setup.live(PANE_LEVEL_KIND);
    assert_eq!(notes.len(), 1);
    let listed = |gate: &Gate| {
        gate.unconfirmed()
            .into_iter()
            .filter(|entry| entry.kind == SealedKind::PaneLevel)
            .map(|entry| entry.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(listed(&gate), notes);
    let gate = restart(&mut setup);
    assert_eq!(gate.pane_level(1), Level::Navigate);
    assert_eq!(listed(&gate), notes, "it still waits for room");
    // Raised a little, it is not raised altogether.
    assert!(gate.set_pane_level_unticketed(1, Level::Write));
    assert_eq!(gate.pane_level(1), Level::Write);
    assert_eq!(restart(&mut setup).pane_level(1), Level::Write);
}

/// Planted files must not fill the register (finding D5): one that names a
/// session nobody shows and nobody restricted holds as a note, and goes into
/// the register by the user's word alone.
#[test]
fn a_note_about_a_session_nobody_knows_waits_for_the_users_word() {
    let (setup, gate) = settled();
    let note = json!({"profile": null, "session": OTHER, "highest": 2});
    setup.plant(PANE_LEVEL_KIND, PLANTED, &note);
    gate.settle_seals();
    assert_eq!(in_register(&setup, OTHER), Level::Run);
    assert_eq!(setup.live(PANE_LEVEL_KIND), [PLANTED]);
    let entry = gate
        .unconfirmed()
        .into_iter()
        .find(|entry| entry.kind == SealedKind::PaneLevel)
        .expect("it is listed");
    assert!(gate.confirm(gate.clicked(), &entry));
    assert_eq!(in_register(&setup, OTHER), Level::Navigate);
    assert!(setup.live(PANE_LEVEL_KIND).is_empty());
    show(&gate, 2, OTHER);
    assert_eq!(gate.pane_level(2), Level::Navigate);
}

/// The register is lost after step 5: a level that a seal of before still
/// keeps may be older than the click that lowered it. Fails if
/// `Seals::limits_anew` goes by it.
#[test]
fn a_register_made_anew_does_not_believe_a_seal_of_before() {
    let mut setup = Setup::new(Vault::Open);
    // As a Mimir before the register left it: an entry and its seal.
    let old = json!({"profile": null, "session": takings::SESSION, "highest": 3});
    setup.plant(PANE_LEVEL_KIND, PLANTED, &old);
    assert!(setup.seals.seal_written(PANE_LEVEL_KIND, PLANTED, &old));
    let gate = restart(&mut setup);
    assert_eq!(gate.pane_level(1), Level::Write, "taken over");
    assert!(gate.set_pane_level_unticketed(1, Level::Read));
    setup
        .place
        .take_away(mimir_core::limits::register::LIMITS_NAME);
    let gate = restart(&mut setup);
    assert!(setup.seals.start_anew());
    assert_eq!(gate.pane_level(1), Level::Read);
    assert_eq!(restart(&mut setup).pane_level(1), Level::Read);
}
