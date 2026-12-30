//! While the data directory does not open, the window says so for as long
//! as it runs, and every pane begins isolated (finding SF-1 of the audit of
//! 25 December 2026; `docs/SPEC.md`, "Ein Datenverzeichnis, das sich nicht
//! öffnen lässt").
//!
//! The fake core and the helpers are shared with the other
//! `workspace_*.rs` programs; not every program uses every one of them.
#![allow(dead_code, unused_imports)]

include!("support/workspace.rs");

const SAID: &str = "the data directory cannot be used";

/// Fails where `add_pane` does not isolate a pane while the standing
/// notice is set (remove the block that reads `data_unusable` there), and,
/// since finding SO-2 of the review of 25 December 2026, where the toggle
/// lets a pane go that this run did not make (remove the call of
/// `refuses_to_let_go` in `isolate_by_user`): such a pane may be the one
/// whose isolation was sealed.
#[gpui::test]
fn every_pane_begins_isolated_and_one_from_before_the_run_stays_so(cx: &mut TestAppContext) {
    let mut setup = open_two(cx);
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.stand_on_unusable_data(SAID.to_owned(), cx);
    });
    setup.event(Event::PaneOpened {
        pane: PaneId(3),
        columns: 80,
        rows: 24,
    });
    assert_eq!(isolated(&mut setup), [3]);
    // The core says whose it is: it stays isolated.
    setup.workspace.read_with(setup.cx, |workspace, _| {
        assert!(workspace.is_isolation_kept(PaneId(3), true));
    });
    // The user's toggle does not end it: this run did not make the pane.
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(3)));
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    assert_eq!(isolated(&mut setup), [3]);
    let said = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.notice().map(str::to_owned)
    });
    let expected = mimir_ui::text("notice.data_unusable_no_lift", "en").replace("%{pane}", "3");
    assert_eq!(said, Some(expected));
}

/// A pane this run made, in a session of its own, is the user's to let go.
/// Fails where `refuses_to_let_go` refuses every pane.
#[gpui::test]
fn a_pane_this_run_made_can_be_let_go(cx: &mut TestAppContext) {
    // No session from before: the first pane is in a new one.
    let mut setup = open_with_sessions(cx, &[], false);
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.stand_on_unusable_data(SAID.to_owned(), cx);
    });
    setup.announce(1);
    assert_eq!(
        isolated(&mut setup),
        [1],
        "it begins isolated like every pane"
    );
    choose_in_sidebar(&mut setup, SidebarEvent::PaneChosen(PaneId(1)));
    setup.cx.dispatch_action(ToggleIsolation);
    setup.cx.run_until_parked();
    confirm_lift(&mut setup);
    assert!(isolated(&mut setup).is_empty());
}

/// Finding SO-1: a session made while the data directory could not be used
/// has no entry; after the mend it was attached as an ordinary pane, with
/// all it had shown while "isolated". Fails where `in_session_here` does
/// not isolate a session from before the run that the kept list does not
/// name (remove the `unnamed` block there).
#[gpui::test]
fn a_session_from_before_the_run_that_nothing_kept_names_begins_isolated(cx: &mut TestAppContext) {
    cx.update(workspace::init);
    let core = Rc::new(FakeCore::default());
    let client: Rc<dyn CoreClient> = core.clone();
    let sessions = vec!["pane-1".to_owned(), "pane-2".to_owned()];
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let mut workspace = Workspace::new(client, FirstPanes::Sessions(sessions), window, cx);
        // What the last run kept names the first of them only.
        workspace.sessions_named_by_the_list(["pane-1".to_owned()].into_iter().collect());
        workspace
    });
    cx.run_until_parked();
    let mut setup = Setup {
        core,
        workspace,
        cx,
    };
    assert_eq!(layout_of(&mut setup).isolated, ["pane-2"]);
    // Nothing says that it was isolated: the core writes that word down, and
    // not that the isolation was carried over.
    let pane = isolated(&mut setup)[0];
    let how = setup.workspace.read_with(setup.cx, |workspace, _| {
        workspace.isolation_began(PaneId(pane))
    });
    assert_eq!(how, mimir_proto::IsolatedHow::Unproven);
}

/// A run that keeps no list (a workspace built directly, as tests do)
/// isolates nothing for it: as before.
#[gpui::test]
fn without_a_kept_list_no_session_is_isolated_for_lack_of_a_name(cx: &mut TestAppContext) {
    let mut setup = open_with_sessions(cx, &["pane-1", "pane-2"], false);
    assert!(layout_of(&mut setup).isolated.is_empty());
}

/// Finding SO-16 of the review of 25 December 2026: the standing notice
/// was the last in line, and any failure, notice or note hid it. Fails
/// where it has no place of its own (`said` in `workspace/said.rs`), and
/// where another notice, or closing another one, takes it away. Since the
/// owner's rule of 30 December 2026 its own control closes it
/// (`workspace_said.rs`).
#[gpui::test]
fn the_standing_notice_has_a_bar_of_its_own_and_no_other_notice_takes_it_away(
    cx: &mut TestAppContext,
) {
    let setup = open_two(cx);
    setup.workspace.update(setup.cx, |workspace, cx| {
        assert_eq!(workspace.unusable_data_notice(), None);
        workspace.stand_on_unusable_data(SAID.to_owned(), cx);
        // Something else is said beside it, and clicked away alone.
        workspace.show_notice("newer".to_owned(), cx);
        assert_eq!(workspace.notice(), Some("newer"));
        assert_eq!(workspace.unusable_data_notice(), Some(SAID));
        workspace.dismiss_notice(cx);
        workspace.dismiss_notice(cx);
        assert_eq!(workspace.notice(), None);
        assert_eq!(workspace.unusable_data_notice(), Some(SAID));
    });
    setup.cx.run_until_parked();
    // Both bars are in the window at once.
    setup.workspace.update(setup.cx, |workspace, cx| {
        workspace.show_notice("newer".to_owned(), cx);
    });
    setup.cx.run_until_parked();
    assert!(setup.cx.debug_bounds("unusable-data-notice").is_some());
    assert!(setup.cx.debug_bounds("notice").is_some());
}

/// Finding SO-3: an environment that names no home gave the program "no
/// place", and nothing was said. Fails where `main` would get anything but
/// an unusable place for such paths, or where there are no words for it.
#[test]
fn an_environment_without_a_home_is_an_unusable_place_with_words() {
    use mimir_core::data_place::{Damage, DataPlace};

    let paths = mimir_ui::places::Paths::from_environment(|_| None);
    assert_eq!(paths.data, None);
    let place = DataPlace::of_program(paths.data.as_deref());
    let unusable = place.unusable().expect("never `no place` in the program");
    assert_eq!(unusable.damage, Damage::NoDirectory);
    for locale in ["en", "de"] {
        let said = mimir_ui::text("notice.data_unnamed", locale);
        assert!(
            said.contains("HOME") && !said.starts_with("notice."),
            "{said}"
        );
    }
    assert!(mimir_ui::data_notice::standing(unusable).contains("HOME"));
}

/// Finding SO-12: that Mimir does not follow the stored level of the record
/// was said only on the page "Hooks". Fails where the start has no words
/// for it, or says them where the stored level is the one that holds.
#[test]
fn a_stored_record_level_that_is_not_followed_is_said_at_the_start() {
    use mimir_proto::{RecordLevel, RecordStatus};

    let status = |stored: Option<RecordLevel>| -> RecordStatus {
        serde_json::from_value(serde_json::json!({
            "local": "actions",
            "local_stored": stored,
            "bytes": 0,
            "max_bytes": 0,
            "max_pane_bytes": 0,
            "max_age_days": 0,
            "encrypted": true,
            "dropped": 0,
        }))
        .expect("a status as the core sends it")
    };
    assert_eq!(
        mimir_ui::data_notice::record_not_followed(&status(None)),
        None
    );
    let said = mimir_ui::data_notice::record_not_followed(&status(Some(RecordLevel::Off)))
        .expect("said at the start");
    let off = mimir_ui::text("hooks.record_off", "en");
    let actions = mimir_ui::text("hooks.record_actions", "en");
    assert!(said.contains(&off) && said.contains(&actions), "{said}");
    assert!(!said.starts_with("notice."));
}

/// Finding SO-15: a run on an unusable data directory still read and wrote
/// the settings file of before, which the next start takes over above the
/// entries. Fails where `settings_file_of_before` hands the file to such a
/// run.
#[test]
fn an_unusable_run_has_no_settings_file_of_before() {
    use mimir_core::data_place::DataPlace;
    use std::path::PathBuf;

    let file = Some(PathBuf::from("/home/u/.config/mimir-rs/settings.json"));
    let unusable = DataPlace::of_program(None);
    assert_eq!(
        mimir_ui::data_notice::settings_file_of_before(&unusable, file.clone()),
        None
    );
    let directory = tempfile::tempdir().unwrap();
    let open = DataPlace::of_program(Some(directory.path()));
    assert_eq!(
        mimir_ui::data_notice::settings_file_of_before(&open, file.clone()),
        file
    );
}
