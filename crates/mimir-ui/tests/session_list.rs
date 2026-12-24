//! The list of open sessions as single entries, the geometry of the window
//! apart from it, and the one-time takeover of the `layout.json` of before
//! (docs/SPEC.md, "Was Mimir sich über einen Neustart merkt, und wo").
//!
//! Every sample of an old file is made by the writer that wrote such files
//! (`Kept::save`), not by hand, except where a test needs a file no writer
//! makes (one that is no JSON at all).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use mimir_core::store::testing::RawStore;
use mimir_core::store::{Entry, Store};
use mimir_ui::layout::{Kept, Layout, PanelPlace, WindowPlace, WindowState, VERSION};
use mimir_ui::session_list::{
    self, load, save, take_over, OpenSession, TakeOver, GEOMETRY_VERSION, KIND,
};
use mimir_ui::split::{Axis, Node};
use serde_json::Value;

/// A session on a host, in the form the core gives them names.
const ON_HOST: &str = "mimir-0123abcd-5f0c2a9e7b3d";
/// The profile of that host.
const PROFILE: &str = "0123abcd0123abcd0123abcd0123abcd";
/// Sessions on this machine.
const LOCAL: &str = "mimir-1";
const MINIMISED: &str = "mimir-2";

/// What a run with sessions kept until 21 December 2026: three panes, one
/// minimised, one isolated, the window and the agent panel as the user left
/// them. `isolated` holds one session, so its order is the one a load gives.
fn kept_before() -> Kept {
    Kept {
        layout: Some(Layout {
            version: VERSION,
            tree: Some(Node::Split {
                axis: Axis::Row,
                children: vec![
                    Node::Pane(LOCAL.to_owned()),
                    Node::Split {
                        axis: Axis::Column,
                        children: vec![
                            Node::Pane(ON_HOST.to_owned()),
                            Node::Pane(MINIMISED.to_owned()),
                        ],
                        shares: vec![0.25, 0.75],
                    },
                ],
                shares: vec![0.5, 0.5],
            }),
            minimized: vec![MINIMISED.to_owned()],
            isolated: vec![ON_HOST.to_owned()],
            sidebar_width: 150.,
            sidebar_shown: false,
            directories: Default::default(),
        }),
        window: WindowPlace {
            width: Some(1280.),
            height: Some(800.),
            state: WindowState::Maximized,
            position: Some((120., 80.)),
        },
        panel: PanelPlace {
            shown: true,
            width: Some(520.),
        },
    }
}

fn hosts() -> HashMap<String, String> {
    HashMap::from([(ON_HOST.to_owned(), PROFILE.to_owned())])
}

struct Places {
    _directory: tempfile::TempDir,
    old: PathBuf,
    geometry: PathBuf,
    data: PathBuf,
}

fn places() -> Places {
    let directory = tempfile::tempdir().expect("a directory");
    let state = directory.path().join("state").join("mimir-rs");
    Places {
        old: state.join("layout.json"),
        geometry: state.join("geometry.json"),
        data: directory.path().join("data").join("mimir-rs"),
        _directory: directory,
    }
}

fn store(places: &Places) -> Store {
    Store::open(&places.data).expect("the store opens")
}

/// The live entries of the list, by session.
fn live(store: &Store) -> HashMap<String, Entry<OpenSession>> {
    let listing = store
        .raw_list::<OpenSession>(KIND)
        .expect("the list is read");
    assert!(listing.damaged.is_empty(), "{:?}", listing.damaged);
    listing
        .live()
        .map(|entry| {
            let session = entry.value.as_ref().expect("a value").session.clone();
            (session, entry.clone())
        })
        .collect()
}

fn taken_over(old: &Path) -> PathBuf {
    let mut name = old.as_os_str().to_owned();
    name.push(".taken-over");
    PathBuf::from(name)
}

#[test]
fn the_layout_file_of_before_is_taken_over_into_entries_and_geometry_with_every_field() {
    let places = places();
    let before = kept_before();
    before.save(&places.old).expect("the old writer writes");
    let old_bytes = std::fs::read(&places.old).unwrap();
    let store = store(&places);

    let result = take_over(&places.old, &places.geometry, &store, &hosts());

    assert_eq!(
        result,
        TakeOver::Done {
            kept_at: taken_over(&places.old)
        }
    );
    // Nothing is deleted: the old file is beside, byte for byte.
    assert!(!places.old.exists());
    assert_eq!(std::fs::read(taken_over(&places.old)).unwrap(), old_bytes);
    // One entry per session, with its host and its isolation.
    let entries = live(&store);
    assert_eq!(entries.len(), 3, "{entries:?}");
    let value = |name: &str| entries[name].value.clone().expect("a value");
    assert_eq!(
        value(ON_HOST),
        OpenSession {
            profile: Some(PROFILE.to_owned()),
            session: ON_HOST.to_owned(),
            isolated: true,
            directory: None,
        }
    );
    for name in [LOCAL, MINIMISED] {
        assert_eq!(
            value(name),
            OpenSession {
                profile: None,
                session: name.to_owned(),
                isolated: false,
                directory: None,
            }
        );
    }
    for entry in entries.values() {
        assert_eq!(entry.device, store.device());
        assert_eq!(entry.deleted, None);
    }
    // Read back, every field is what the old file held.
    let (after, refused) = load(&places.geometry, Some(&store));
    assert_eq!(refused, None);
    assert_eq!(after, before);
}

#[test]
fn the_geometry_names_panes_by_the_ids_of_their_entries_and_no_session_by_name() {
    let places = places();
    let store = store(&places);

    save(&kept_before(), &places.geometry, &store, &hosts()).expect("saved");

    let text = std::fs::read_to_string(&places.geometry).unwrap();
    for name in [ON_HOST, LOCAL, MINIMISED, PROFILE] {
        assert!(!text.contains(name), "{name} in {text}");
    }
    let geometry: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(geometry["version"], Value::from(GEOMETRY_VERSION));
    let entries = live(&store);
    let minimized = geometry["arrangement"]["minimized"].clone();
    assert_eq!(minimized, serde_json::json!([entries[MINIMISED].id]));
    for name in [ON_HOST, LOCAL, MINIMISED] {
        assert!(text.contains(&entries[name].id), "{name}: {text}");
    }
    // Isolation is the session's, not the device's.
    assert!(!text.contains("isolated"), "{text}");
}

#[test]
fn a_second_start_takes_over_nothing_and_writes_nothing() {
    let places = places();
    kept_before().save(&places.old).unwrap();
    let store = store(&places);
    assert!(matches!(
        take_over(&places.old, &places.geometry, &store, &hosts()),
        TakeOver::Done { .. }
    ));
    let entries = live(&store);
    let geometry = std::fs::read(&places.geometry).unwrap();

    let again = take_over(&places.old, &places.geometry, &store, &hosts());

    assert_eq!(again, TakeOver::Nothing);
    assert_eq!(live(&store), entries);
    assert_eq!(std::fs::read(&places.geometry).unwrap(), geometry);
    // Saving what was loaded changes no entry either.
    let (loaded, _) = load(&places.geometry, Some(&store));
    save(&loaded, &places.geometry, &store, &hosts()).unwrap();
    assert_eq!(live(&store), entries);
}

#[test]
fn a_broken_layout_file_is_kept_where_it_is_and_reported() {
    // One that is no JSON, and one the old writer wrote but whose
    // arrangement the old reader refuses.
    let unreadable = |path: &Path| std::fs::write(path, b"{ not json").unwrap();
    let refused = |path: &Path| {
        let mut kept = kept_before();
        if let Some(layout) = &mut kept.layout {
            layout.sidebar_width = -1.;
        }
        kept.save(path).unwrap();
    };
    let makers: [&dyn Fn(&Path); 2] = [&unreadable, &refused];
    for make in makers {
        let places = places();
        std::fs::create_dir_all(places.old.parent().unwrap()).unwrap();
        make(&places.old);
        let bytes = std::fs::read(&places.old).unwrap();
        let store = store(&places);

        let result = take_over(&places.old, &places.geometry, &store, &hosts());

        assert!(matches!(&result, TakeOver::Damaged { reason } if !reason.is_empty()));
        assert_eq!(std::fs::read(&places.old).unwrap(), bytes);
        assert!(!taken_over(&places.old).exists());
        assert!(!places.geometry.exists());
        assert!(live(&store).is_empty());
        // The next start reports it again rather than losing it.
        assert!(matches!(
            take_over(&places.old, &places.geometry, &store, &hosts()),
            TakeOver::Damaged { .. }
        ));
    }
}

#[test]
fn a_takeover_that_fails_half_way_loses_nothing_and_the_next_start_finishes_it() {
    let places = places();
    kept_before().save(&places.old).unwrap();
    let bytes = std::fs::read(&places.old).unwrap();
    let store = store(&places);
    // A file where the directory of the geometry would be: the entries are
    // written, the geometry is not.
    let blocked = places.old.parent().unwrap().join("blocked");
    std::fs::write(&blocked, b"").unwrap();
    let geometry = blocked.join("geometry.json");

    let first = take_over(&places.old, &geometry, &store, &hosts());

    assert!(matches!(&first, TakeOver::Failed { .. }), "{first:?}");
    assert_eq!(std::fs::read(&places.old).unwrap(), bytes);
    assert!(!taken_over(&places.old).exists());
    let written = live(&store);
    assert_eq!(written.len(), 3);

    std::fs::remove_file(&blocked).unwrap();
    let second = take_over(&places.old, &geometry, &store, &hosts());

    assert!(matches!(second, TakeOver::Done { .. }), "{second:?}");
    // The same sessions keep the same entries: nothing twice.
    let after = live(&store);
    assert_eq!(after.len(), 3);
    for (name, entry) in &written {
        assert_eq!(after[name].id, entry.id, "{name}");
    }
    let (loaded, refused) = load(&geometry, Some(&store));
    assert_eq!(refused, None);
    assert_eq!(loaded, kept_before());
}

#[test]
fn a_session_that_goes_leaves_a_deletion_mark() {
    let places = places();
    let store = store(&places);
    save(&kept_before(), &places.geometry, &store, &hosts()).unwrap();
    let gone_id = live(&store)[MINIMISED].id.clone();
    let mut fewer = kept_before();
    if let Some(layout) = &mut fewer.layout {
        layout.tree = Some(Node::Split {
            axis: Axis::Row,
            children: vec![Node::Pane(LOCAL.to_owned()), Node::Pane(ON_HOST.to_owned())],
            shares: vec![0.5, 0.5],
        });
        layout.minimized.clear();
    }

    save(&fewer, &places.geometry, &store, &hosts()).unwrap();

    let gone = store
        .raw_get::<OpenSession>(KIND, &gone_id)
        .unwrap()
        .expect("the mark is there");
    assert!(gone.deleted.is_some());
    assert_eq!(gone.value, None);
    assert_eq!(live(&store).len(), 2);
    let (loaded, _) = load(&places.geometry, Some(&store));
    assert_eq!(loaded, fewer);
}

#[test]
fn an_isolated_session_stays_isolated_without_the_geometry_file() {
    let places = places();
    let store = store(&places);
    save(&kept_before(), &places.geometry, &store, &hosts()).unwrap();
    std::fs::remove_file(&places.geometry).unwrap();

    let (loaded, refused) = load(&places.geometry, Some(&store));

    assert_eq!(refused, None);
    let layout = loaded.layout.expect("the isolation is kept");
    assert_eq!(layout.isolated, vec![ON_HOST.to_owned()]);
    assert_eq!(layout.tree, None);
}

#[test]
fn an_entry_of_another_device_is_neither_used_nor_touched() {
    let places = places();
    let store = store(&places);
    // Written by another device: a store of its own, copied over.
    let elsewhere = tempfile::tempdir().unwrap();
    let other = Store::open(elsewhere.path()).unwrap();
    let id = Store::new_id().unwrap();
    other
        .put(
            KIND,
            &id,
            &OpenSession {
                profile: None,
                session: "mimir-9".to_owned(),
                isolated: true,
                directory: None,
            },
        )
        .unwrap();
    std::fs::create_dir_all(places.data.join(KIND)).unwrap();
    let file = format!("{id}.json");
    let foreign = std::fs::read(elsewhere.path().join(KIND).join(&file)).unwrap();
    std::fs::write(places.data.join(KIND).join(&file), &foreign).unwrap();

    save(&kept_before(), &places.geometry, &store, &hosts()).unwrap();
    let (loaded, _) = load(&places.geometry, Some(&store));

    assert_eq!(loaded, kept_before());
    assert_eq!(
        std::fs::read(places.data.join(KIND).join(&file)).unwrap(),
        foreign
    );
}

#[test]
fn a_layout_file_of_another_version_is_left_alone() {
    let places = places();
    std::fs::create_dir_all(places.old.parent().unwrap()).unwrap();
    std::fs::write(&places.old, b"{\"version\": 7}").unwrap();
    let store = store(&places);

    assert_eq!(
        take_over(&places.old, &places.geometry, &store, &hosts()),
        TakeOver::Nothing
    );
    assert!(places.old.exists());
    assert!(!places.geometry.exists());
}

#[test]
fn an_earlier_taken_over_file_is_not_overwritten() {
    let places = places();
    kept_before().save(&places.old).unwrap();
    std::fs::write(taken_over(&places.old), b"earlier").unwrap();
    let store = store(&places);

    let result = take_over(&places.old, &places.geometry, &store, &hosts());

    let mut second = taken_over(&places.old).into_os_string();
    second.push(".1");
    assert_eq!(
        result,
        TakeOver::Done {
            kept_at: PathBuf::from(&second)
        }
    );
    assert_eq!(std::fs::read(taken_over(&places.old)).unwrap(), b"earlier");
    assert_eq!(
        session_list::taken_over_files(&places.old),
        vec![taken_over(&places.old), PathBuf::from(second)]
    );
}

// Where the shell of a session of this machine works, for a restart of the
// machine (docs/SPEC.md, "Lokale Panes nach einem Neustart des Rechners").

/// What a run keeps whose shells work in these directories, by session.
fn kept_with_directories(directories: &[(&str, &str)]) -> Kept {
    let mut kept = kept_before();
    if let Some(layout) = &mut kept.layout {
        layout.directories = directories
            .iter()
            .map(|(session, directory)| (session.to_string(), directory.to_string()))
            .collect();
    }
    kept
}

#[test]
fn the_directory_of_a_session_of_this_machine_is_in_its_entry_and_comes_back() {
    let places = places();
    let store = store(&places);
    // The window never knows a directory for a session on a host; if it
    // did, it would not be kept.
    let kept = kept_with_directories(&[(LOCAL, "/home/dev/work"), (ON_HOST, "/srv/elsewhere")]);

    save(&kept, &places.geometry, &store, &hosts()).expect("written");

    let entries = live(&store);
    let directory = |name: &str| entries[name].value.clone().expect("a value").directory;
    assert_eq!(directory(LOCAL).as_deref(), Some("/home/dev/work"));
    assert_eq!(directory(MINIMISED), None);
    assert_eq!(directory(ON_HOST), None);
    let (after, refused) = load(&places.geometry, Some(&store));
    assert_eq!(refused, None);
    let layout = after.layout.expect("an arrangement");
    assert_eq!(
        layout.directories,
        std::collections::BTreeMap::from([(LOCAL.to_owned(), "/home/dev/work".to_owned())])
    );
}

#[test]
fn a_directory_the_window_does_not_know_now_stays_as_its_entry_has_it() {
    let places = places();
    let store = store(&places);
    save(
        &kept_with_directories(&[(LOCAL, "/home/dev/work")]),
        &places.geometry,
        &store,
        &hosts(),
    )
    .expect("written");

    // The next run has not heard from the core yet.
    save(
        &kept_with_directories(&[]),
        &places.geometry,
        &store,
        &hosts(),
    )
    .expect("written");

    let entries = live(&store);
    assert_eq!(
        entries[LOCAL]
            .value
            .clone()
            .expect("a value")
            .directory
            .as_deref(),
        Some("/home/dev/work")
    );
    // A directory that changes is written.
    save(
        &kept_with_directories(&[(LOCAL, "/home/dev/other")]),
        &places.geometry,
        &store,
        &hosts(),
    )
    .expect("written");
    let entries = live(&store);
    assert_eq!(
        entries[LOCAL]
            .value
            .clone()
            .expect("a value")
            .directory
            .as_deref(),
        Some("/home/dev/other")
    );
    // A directory that is no absolute path is never kept.
    save(
        &kept_with_directories(&[(LOCAL, "not/absolute")]),
        &places.geometry,
        &store,
        &hosts(),
    )
    .expect("written");
    let entries = live(&store);
    assert_eq!(
        entries[LOCAL]
            .value
            .clone()
            .expect("a value")
            .directory
            .as_deref(),
        Some("/home/dev/other")
    );
}

#[test]
fn an_entry_whose_directory_cannot_be_one_is_not_used() {
    let places = places();
    let store = store(&places);
    for (session, profile, directory) in [
        ("mimir-5", None, "not/absolute"),
        ("mimir-6", None, "/home/dev/a\nline"),
        // A session on a host has no directory here.
        (ON_HOST, Some(PROFILE.to_owned()), "/srv/x"),
    ] {
        let id = Store::new_id().unwrap();
        store
            .put(
                KIND,
                &id,
                &OpenSession {
                    profile,
                    session: session.to_owned(),
                    isolated: true,
                    directory: Some(directory.to_owned()),
                },
            )
            .unwrap();
    }

    // Isolated entries would be isolated even without a geometry: these
    // are no entries of Mimir's.
    let (kept, refused) = load(&places.geometry, Some(&store));

    assert_eq!(refused, None);
    assert_eq!(kept.layout, None);
}

#[test]
fn the_file_of_before_is_written_without_directories() {
    let places = places();
    let at = session_list::KeepAt::OldFile(places.old.clone());

    at.save(&kept_with_directories(&[(LOCAL, "/home/dev/work")]))
        .expect("written");

    let written = std::fs::read_to_string(&places.old).unwrap();
    assert!(!written.contains("/home/dev/work"), "{written}");
    assert_eq!(Kept::load(&places.old), (kept_before(), None));
}

/// Finding R8 of the seventh review: what a run beside this one isolated is
/// in no list of the window's. Fails if the sessions do not come into what
/// the start reads, with or without an arrangement.
#[test]
fn sessions_isolated_in_a_run_beside_this_one_are_isolated_at_the_next_start() {
    use mimir_ui::session_list::isolate_also;
    let names = || std::collections::BTreeSet::from(["mimir-b", "mimir-a"].map(str::to_owned));
    let mut kept = Kept::default();
    isolate_also(&mut kept, Default::default());
    assert!(kept.layout.is_none(), "nothing to say makes no arrangement");

    isolate_also(&mut kept, names());
    isolate_also(&mut kept, names());
    let layout = kept.layout.expect("they are kept without an arrangement");
    assert_eq!(layout.isolated, ["mimir-a", "mimir-b"]);
    assert!(layout.tree.is_none());
}
