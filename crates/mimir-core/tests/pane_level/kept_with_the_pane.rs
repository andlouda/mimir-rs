//! A level lives as long as its pane or session.

use super::*;

#[tokio::test]
async fn a_level_comes_back_with_its_pane_after_a_restart_before_anything_is_asked() {
    let mut setup = setup();
    setup.shows(1, "pane-1");
    assert!(setup.gate.set_pane_level_unticketed(1, Level::Read));
    assert_eq!(setup.kept().len(), 1);
    assert_eq!(setup.kept()[0].1, level_of("pane-1", 1));

    setup.restart(true);

    // The window names the session before the host has said when it was
    // made: the level holds from here on.
    setup.shows(2, "pane-1");
    setup.shows(3, "pane-3");
    assert_eq!(setup.gate.pane_levels(), BTreeMap::from([(2, Level::Read)]));
    // A new session under the name (the machine was started anew) keeps
    // the lower level: what a host says of its age raises nothing.
    setup.gate.set_pane_session(
        2,
        PaneSession {
            profile: None,
            session: "pane-1".to_owned(),
            created: LATER,
        },
    );
    assert_eq!(setup.gate.pane_level(2), Level::Read);
}

#[tokio::test]
async fn a_level_stays_with_its_session_until_that_is_gone() {
    let setup = setup();
    for (pane, session) in [(1, "pane-1"), (2, "pane-2")] {
        setup.shows(pane, session);
        assert!(setup.gate.set_pane_level_unticketed(pane, Level::Read));
    }

    // The pane goes, as the window says it: the level does not (decision 18
    // of 25 December 2026, turned round: it ended with the pane before, and
    // a client could let the pane go and open the session again).
    setup.gate.forget_pane(1);
    setup.gate.end_switch(1, None, "pane-1");
    assert_eq!(setup.kept().len(), 2);
    setup.shows(3, "pane-1");
    assert_eq!(setup.gate.pane_level(3), Level::Read);

    // At a start, only where the list of sessions is known.
    setup.gate.end_gone_switches(None, Some(&[]));
    assert_eq!(setup.kept().len(), 2);
    setup
        .gate
        .end_gone_switches(Some(&["pane-2".to_owned()]), None);
    assert_eq!(setup.kept().len(), 1);
    assert_eq!(
        setup.gate.pane_level(3),
        Level::Run,
        "also its seal is gone"
    );
    setup.gate.end_gone_switches(Some(&[]), None);
    assert!(setup.kept().is_empty());
}

/// Whoever writes the files of the user's can take the entry away, raise it
/// or break it: with the vault open the level the user sealed holds on.
#[tokio::test]
async fn a_sealed_level_holds_when_its_entry_is_gone_raised_or_broken() {
    let setup = setup();
    setup.shows(1, "pane-1");
    assert!(setup.gate.set_pane_level_unticketed(1, Level::Navigate));
    let (id, _) = setup.kept().remove(0);
    let file = setup
        .directory
        .path()
        .join(PANE_LEVEL_KIND)
        .join(format!("{id}.json"));

    setup
        .store
        .put(PANE_LEVEL_KIND, &id, &level_of("pane-1", 4))
        .unwrap();
    assert_eq!(setup.gate.pane_level(1), Level::Navigate, "raised");
    std::fs::write(&file, b"{ not an entry").unwrap();
    assert_eq!(setup.gate.pane_level(1), Level::Navigate, "broken");
    std::fs::remove_file(&file).unwrap();
    assert_eq!(setup.gate.pane_level(1), Level::Navigate, "gone");
    // Also while the vault is locked, from what this run read.
    setup.place.lock();
    assert_eq!(setup.gate.pane_level(1), Level::Navigate, "locked");
    setup.place.unlock();

    // The page lists it, with what was sealed; the user keeps the level.
    let listed = setup.gate.unconfirmed();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].kind, SealedKind::PaneLevelRemoved);
    assert_eq!(listed[0].what, "pane-1");
    assert!(discard_listed(
        &setup.gate,
        SealedKind::PaneLevelRemoved,
        &id
    ));
    assert_eq!(setup.kept(), [(id.clone(), level_of("pane-1", 2))]);
    assert!(setup.gate.unconfirmed().is_empty());

    // Or says that the removal was theirs.
    std::fs::remove_file(&file).unwrap();
    let listed = setup.gate.unconfirmed();
    assert!(setup.gate.confirm(setup.gate.clicked(), &listed[0]));
    assert_eq!(setup.gate.pane_level(1), Level::Run);
}

#[tokio::test]
async fn a_stored_lower_level_counts_whoever_wrote_it_and_the_lowest_holds() {
    let setup = setup();
    setup.shows(1, "pane-1");
    assert!(setup.gate.set_pane_level_unticketed(1, Level::Write));

    let planted = setup.plant(&level_of("pane-1", 2));

    assert_eq!(setup.gate.pane_level(1), Level::Navigate);
    let listed = setup.gate.unconfirmed();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(
        (listed[0].kind, listed[0].id.as_str()),
        (SealedKind::PaneLevel, planted.as_str())
    );
    assert_eq!(listed[0].before, SealedBefore::Never);
    // Taken away on the page, the user's own holds again.
    assert!(discard_listed(&setup.gate, SealedKind::PaneLevel, &planted));
    assert_eq!(setup.gate.pane_level(1), Level::Write);
    // An entry that names the session and no level that can be is level 1.
    setup.plant(&json!({"profile": null, "session": "pane-1", "highest": 9}));
    assert_eq!(setup.gate.pane_level(1), Level::Read);
    // What the user chooses then is what holds, and one entry says it.
    assert!(setup.gate.set_pane_level_unticketed(1, Level::Write));
    assert_eq!(setup.kept().len(), 1);
    assert_eq!(setup.gate.pane_level(1), Level::Write);
}

/// Nobody can say whose level a broken entry held: every pane with a known
/// session is at level 1, and the user raises them one by one.
#[tokio::test]
async fn an_entry_that_does_not_say_whose_it_is_raises_no_pane() {
    for place in [MemorySeals::open(), MemorySeals::not_set_up()] {
        let setup = setup_with(place);
        setup.shows(1, "pane-1");
        setup.shows(2, "pane-2");
        setup.plant(&json!({"highest": 1}));
        let both = BTreeMap::from([(1, Level::Read), (2, Level::Read)]);
        assert_eq!(setup.gate.pane_levels(), both);

        assert!(setup.gate.set_pane_level_unticketed(1, Level::Run));

        assert_eq!(setup.gate.pane_levels(), BTreeMap::from([(2, Level::Read)]));
        assert!(setup.gate.set_pane_level_unticketed(2, Level::Run));
        assert!(setup.gate.pane_levels().is_empty());
        assert!(setup.kept().is_empty());
    }
}

#[tokio::test]
async fn while_the_vault_is_locked_a_level_is_lowered_and_never_raised() {
    let mut setup = setup();
    setup.shows(1, "pane-1");
    assert!(setup.gate.set_pane_level_unticketed(1, Level::Write));
    setup.place.lock();
    let said = setup.said();

    assert!(!setup.gate.set_pane_level_unticketed(1, Level::Run));
    assert_eq!(setup.gate.pane_level(1), Level::Write);
    assert_eq!(setup.said(), said, "nothing is logged");
    assert!(setup.gate.set_pane_level_unticketed(1, Level::Read));
    assert_eq!(setup.gate.pane_level(1), Level::Read);

    // Its seal is made at the next opening in this run.
    setup.place.unlock();
    assert_eq!(setup.gate.pane_level(1), Level::Read);
    assert!(setup.gate.unconfirmed().is_empty());
    setup.restart(true);
    std::fs::remove_dir_all(setup.directory.path().join(PANE_LEVEL_KIND)).unwrap();
    setup.shows(1, "pane-1");
    assert_eq!(setup.gate.pane_level(1), Level::Read, "it is sealed");
}

/// Locked since the start nobody can say whether a level was removed. A
/// session from before may have had one; one made in this run had none.
#[tokio::test]
async fn locked_since_the_start_a_session_from_before_is_at_level_one() {
    let mut setup = setup();
    setup.shows(1, "pane-1");
    assert!(setup.gate.set_pane_level_unticketed(1, Level::Read));
    std::fs::remove_dir_all(setup.directory.path().join(PANE_LEVEL_KIND)).unwrap();
    setup.place.lock();
    setup.restart(true);

    let made = |session: &str, created| PaneSession {
        profile: None,
        session: session.to_owned(),
        created,
    };
    setup.gate.set_pane_session(1, made("pane-1", LONG_AGO));
    setup.gate.set_pane_session(2, made("pane-2", LATER));
    // Not told yet when it was made: it may be from before.
    setup.shows(3, "pane-3");

    assert_eq!(
        setup.gate.pane_levels(),
        BTreeMap::from([(1, Level::Read), (3, Level::Read)])
    );
    // The seals say which had one.
    setup.place.unlock();
    assert_eq!(setup.gate.pane_levels(), BTreeMap::from([(1, Level::Read)]));
}

#[tokio::test]
async fn a_pane_without_a_known_session_has_its_level_for_this_run_and_then_for_its_session() {
    let setup = setup();
    assert!(setup.gate.set_pane_level_unticketed(1, Level::Navigate));
    assert_eq!(setup.gate.pane_level(1), Level::Navigate);
    assert!(setup.kept().is_empty());

    setup.shows(1, "pane-1");

    assert_eq!(setup.kept().len(), 1);
    assert_eq!(setup.gate.pane_level(1), Level::Navigate);
    // It never takes the place of a lower one the session has.
    assert!(setup.gate.set_pane_level_unticketed(2, Level::Write));
    setup.shows(2, "pane-1");
    assert_eq!(setup.gate.pane_level(2), Level::Navigate);
    // A closed pane takes nothing any more.
    setup.gate.forget_pane(1);
    assert!(!setup.gate.set_pane_level_unticketed(1, Level::Read));
}

/// Finding S6: the window only begins a change, and another thread writes
/// it. A level that is lowered, and the session a pane shows, hold from the
/// beginning; one that is raised only once it is written.
#[tokio::test]
async fn a_level_that_is_lowered_holds_before_it_is_written_and_a_raised_one_after() {
    let setup = setup();
    setup.shows(1, "work");
    let level = |highest| UserChange::PaneLevel { pane: 1, highest };

    let lowered = setup.gate.begin_unticketed(level(Level::Read));
    assert_eq!(setup.gate.pane_level(1), Level::Read);
    // Since 24 December 2026 (finding R6): what takes is written at the
    // click, so that an end before `finish` loses nothing.
    assert_eq!(setup.kept().len(), 1, "written at the click");
    assert!(setup.gate.finish(lowered));
    assert_eq!(setup.kept().len(), 1);
    assert_eq!(setup.gate.pane_level(1), Level::Read);

    let raised = setup.gate.begin_unticketed(level(Level::Write));
    assert_eq!(setup.gate.pane_level(1), Level::Read);
    assert!(setup.gate.finish(raised));
    assert_eq!(setup.gate.pane_level(1), Level::Write);

    // Another pane comes to show the session: its level is known at once.
    let shown = setup.gate.begin_unticketed(UserChange::PanePlace {
        pane: 2,
        profile: None,
        session: "work".to_owned(),
        new: false,
    });
    assert_eq!(setup.gate.pane_level(2), Level::Write);
    assert!(setup.gate.finish(shown));
    assert_eq!(setup.gate.pane_level(2), Level::Write);
}

/// The seals made anew keep the levels: they grant nothing.
#[tokio::test]
async fn seals_made_anew_keep_the_levels_of_panes() {
    let setup = setup();
    setup.shows(1, "pane-1");
    assert!(setup.gate.set_pane_level_unticketed(1, Level::Read));
    std::fs::remove_dir_all(setup.directory.path().join(PANE_LEVEL_KIND)).unwrap();
    setup
        .place
        .put_raw(mimir_core::seal::INDEX_NAME, b"nonsense");
    setup.place.lock();
    setup.place.unlock();
    assert_eq!(setup.gate.pane_level(1), Level::Read, "from memory");

    assert!(setup.seals.start_anew());

    assert_eq!(setup.gate.pane_level(1), Level::Read);
}
