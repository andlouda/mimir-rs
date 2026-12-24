//! Two Mimir of one instance (`docs/SPEC.md`, "Zwei Mimir nebeneinander"):
//! the second must not delete the first one's sessions from the list, lose
//! the isolation of one, or write over its geometry. Finding S1 of the
//! council.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use mimir_core::store::Store;
use mimir_ui::layout::{Kept, Layout, VERSION};
use mimir_ui::only_run::OnlyRun;
use mimir_ui::places::Paths;
use mimir_ui::session_list::{self, KeepAt};
use mimir_ui::split::Node;
use mimir_ui::startup::Persistence;

fn paths(home: &Path) -> Paths {
    let home = home.to_str().unwrap().to_owned();
    Paths::from_environment(|name| (name == "HOME").then(|| home.clone()))
}

/// A window with one pane for `session`, isolated or not.
fn window_with(session: &str, isolated: bool) -> Kept {
    Kept {
        layout: Some(Layout {
            version: VERSION,
            tree: Some(Node::Pane(session.to_owned())),
            minimized: Vec::new(),
            isolated: isolated.then(|| session.to_owned()).into_iter().collect(),
            sidebar_width: 240.,
            sidebar_shown: true,
            directories: Default::default(),
        }),
        ..Kept::default()
    }
}

/// Keeps what a run has on its screen, as the program does: only in the run
/// that may.
fn keep(run: &OnlyRun, paths: &Paths, kept: &Kept) {
    if !run.keeps_the_window() {
        return;
    }
    let store = Arc::new(Store::open(paths.data.as_deref().unwrap()).unwrap());
    let at = KeepAt::Entries {
        geometry: paths.geometry.clone().unwrap(),
        store,
        hosts: Arc::new(HashMap::new),
    };
    at.save(kept).unwrap();
}

#[test]
fn a_second_mimir_leaves_the_sessions_and_the_isolation_of_the_first_as_they_are() {
    let home = tempfile::tempdir().unwrap();
    let paths = paths(home.path());
    let first = OnlyRun::start(&paths, Duration::ZERO);
    let shown = window_with("pane-1", true);
    keep(&first, &paths, &shown);

    let second = OnlyRun::start(&paths, Duration::ZERO);
    // Its own window has another pane. Written down, it would delete the
    // entry of `pane-1`, and with it that this session is isolated.
    keep(&second, &paths, &window_with("pane-2", false));

    let store = Store::open(paths.data.as_deref().unwrap()).unwrap();
    let (left, refused) = session_list::load(paths.geometry.as_deref().unwrap(), Some(&store));
    assert!(refused.is_none(), "{refused:?}");
    assert_eq!(left.layout, shown.layout);
}

#[test]
fn a_second_mimir_says_so_and_holds_its_programs_in_no_session() {
    let home = tempfile::tempdir().unwrap();
    let paths = paths(home.path());
    let first = OnlyRun::start(&paths, Duration::ZERO);
    assert!(first.keeps_the_window());
    assert_eq!(first.notice(), None);
    assert_eq!(first.persistence(Persistence::Tmux), Persistence::Tmux);

    let second = OnlyRun::start(&paths, Duration::ZERO);
    assert!(!second.keeps_the_window());
    assert!(second.notice().is_some());
    // In a session it would be `pane-1`, as the first one's is.
    assert_eq!(second.persistence(Persistence::Tmux), Persistence::None);

    // The first has ended: whoever starts now keeps the window.
    drop(first);
    let wait = mimir_core::run_lock::START_WAIT;
    assert!(OnlyRun::start(&paths, wait).keeps_the_window());
}

#[test]
fn where_the_lock_cannot_be_had_the_run_keeps_nothing_and_says_why() {
    let home = tempfile::tempdir().unwrap();
    let paths = paths(home.path());
    // Something in the place of the state directory.
    let state = paths.geometry.as_deref().unwrap().parent().unwrap();
    std::fs::create_dir_all(state.parent().unwrap()).unwrap();
    std::fs::write(state, b"in the way").unwrap();

    let run = OnlyRun::start(&paths, Duration::ZERO);

    assert!(!run.keeps_the_window());
    assert!(run.notice().is_some());
}

#[test]
fn only_the_run_that_keeps_the_window_removes_old_deletion_marks() {
    let home = tempfile::tempdir().unwrap();
    let paths = paths(home.path());
    let data = paths.data.as_deref().unwrap();
    // Two sessions that ended long ago, as an earlier run left them, and
    // an approval rule the user took away then: that trace stays.
    let long_ago = Store::open_with_clock(data, || 1_000).unwrap();
    for kind in [session_list::KIND, "approval_rule"] {
        let id = Store::new_id().unwrap();
        long_ago
            .put(kind, &id, &serde_json::json!({"session": "pane-1"}))
            .unwrap();
        assert!(long_ago.delete(kind, &id).unwrap());
    }
    let marks = |kind: &str| std::fs::read_dir(data.join(kind)).unwrap().count();
    let store = Arc::new(Store::open(data).unwrap());
    let first = OnlyRun::start(&paths, Duration::ZERO);
    let second = OnlyRun::start(&paths, Duration::ZERO);

    assert!(second.tidy(store.clone()).is_none());
    assert_eq!(marks(session_list::KIND), 1);

    let removed = first.tidy(store).expect("a thread").join().unwrap();
    assert_eq!(removed, 1);
    assert_eq!(marks(session_list::KIND), 0);
    assert_eq!(marks("approval_rule"), 1);
}

/// Finding SF-5 of the audit of 25 December 2026: the marks of the switches
/// and of the highest levels of panes were never removed, and the gate
/// opens every one of them on every call. Fails where one of the two kinds
/// is taken off the list of what `tidy` purges; a kind that grants by its
/// mark's trace (a rule the user took away) stays as it is.
#[test]
fn old_marks_of_pane_switches_and_pane_levels_go_as_well() {
    use mimir_core::access::{PANE_LEVEL_KIND, RULE_KIND, SWITCH_KIND};

    let home = tempfile::tempdir().unwrap();
    let paths = paths(home.path());
    let data = paths.data.as_deref().unwrap();
    let long_ago = Store::open_with_clock(data, || 1_000).unwrap();
    for kind in [SWITCH_KIND, PANE_LEVEL_KIND, RULE_KIND] {
        let id = Store::new_id().unwrap();
        long_ago
            .put(kind, &id, &serde_json::json!({"session": "pane-1"}))
            .unwrap();
        assert!(long_ago.delete(kind, &id).unwrap());
    }
    let marks = |kind: &str| std::fs::read_dir(data.join(kind)).unwrap().count();
    let store = Arc::new(Store::open(data).unwrap());
    let first = OnlyRun::start(&paths, Duration::ZERO);

    let removed = first.tidy(store).expect("a thread").join().unwrap();
    assert_eq!(removed, 2);
    assert_eq!(marks(SWITCH_KIND), 0);
    assert_eq!(marks(PANE_LEVEL_KIND), 0);
    assert_eq!(marks(RULE_KIND), 1);
}
