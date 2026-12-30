//! The settings as single entries, and the one-time takeover of the
//! `settings.json` of before (docs/SPEC.md, "Was Mimir sich über einen
//! Neustart merkt, und wo").
//!
//! The text size in a sample file is written by the writer that wrote it
//! (`Settings::save_text_size`). `rendering` and `persistence` never had a
//! writer: the user typed them, so a sample of them is typed here too.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use mimir_core::store::testing::RawStore;
use mimir_core::store::Store;
use mimir_proto::PaneRuntime;
use mimir_ui::session_list::TakeOver;
use mimir_ui::settings_entries::{take_over, SettingsEntries, KEYS, KIND};
use mimir_ui::startup::{Persistence, Rendering, Settings};
use mimir_ui::theme::TextSize;
use mimir_ui::window_bar::WindowBar;
use serde_json::{json, Value};

fn size(pixels: u32) -> TextSize {
    TextSize::from_pixels(pixels).expect("a step")
}

struct Places {
    _directory: tempfile::TempDir,
    file: PathBuf,
    data: PathBuf,
}

fn places() -> Places {
    let directory = tempfile::tempdir().expect("a directory");
    let configuration = directory.path().join("config").join("mimir-rs");
    std::fs::create_dir_all(&configuration).unwrap();
    Places {
        file: configuration.join("settings.json"),
        data: directory.path().join("data").join("mimir-rs"),
        _directory: directory,
    }
}

fn store(places: &Places) -> Arc<Store> {
    Arc::new(Store::open(&places.data).expect("the store opens"))
}

/// Every live entry of the settings: key, value, id and time.
fn entries(store: &Store) -> Vec<(String, Value, String, u64)> {
    let listing = store.raw_list::<Value>(KIND).expect("listed");
    assert!(listing.damaged.is_empty(), "{:?}", listing.damaged);
    let mut found: Vec<_> = listing
        .live()
        .map(|entry| {
            let value = entry.value.clone().expect("a value");
            (
                value["key"].as_str().expect("a key").to_owned(),
                value["value"].clone(),
                entry.id.clone(),
                entry.modified,
            )
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

fn taken_over(old: &Path) -> PathBuf {
    let mut name = old.as_os_str().to_owned();
    name.push(".taken-over");
    PathBuf::from(name)
}

#[test]
fn the_settings_file_of_before_is_taken_over_with_every_value() {
    let places = places();
    std::fs::write(
        &places.file,
        b"{\n  \"rendering\": \"software\",\n  \"persistence\": \"none\"\n}\n",
    )
    .unwrap();
    Settings::save_text_size(&places.file, size(18)).expect("the old writer writes");
    let bytes = std::fs::read(&places.file).unwrap();
    let before = Settings::load(&places.file).unwrap();
    let store = store(&places);
    let settings = SettingsEntries::new(store.clone());

    let result = take_over(&places.file, &settings);

    assert_eq!(
        result,
        TakeOver::Done {
            kept_at: taken_over(&places.file)
        }
    );
    assert!(!places.file.exists());
    assert_eq!(std::fs::read(taken_over(&places.file)).unwrap(), bytes);
    let kept: Vec<(String, Value)> = entries(&store)
        .into_iter()
        .map(|(key, value, _, _)| (key, value))
        .collect();
    assert_eq!(
        kept,
        vec![
            ("pane_runtime".to_owned(), Value::Null),
            ("persistence".to_owned(), json!("none")),
            ("rendering".to_owned(), json!("software")),
            ("text_size".to_owned(), json!(18)),
            ("window_bar".to_owned(), Value::Null),
        ]
    );
    let (after, refused) = settings.load().unwrap();
    assert!(refused.is_empty(), "{refused:?}");
    assert_eq!(after, before);
    assert_eq!(
        after,
        Settings {
            rendering: Rendering::Software,
            persistence: Persistence::None,
            // A file of before does not know it: the box.
            pane_runtime: PaneRuntime::Plain,
            text_size: size(18),
            // A file of before does not know it either: Mimir's default.
            window_bar: WindowBar::Auto,
        }
    );
}

#[test]
fn a_second_start_takes_over_nothing_and_writes_nothing() {
    let places = places();
    Settings::save_text_size(&places.file, size(16)).unwrap();
    let store = store(&places);
    let settings = SettingsEntries::new(store.clone());
    assert!(matches!(
        take_over(&places.file, &settings),
        TakeOver::Done { .. }
    ));
    let written = entries(&store);
    assert_eq!(written.len(), KEYS.len());

    assert_eq!(take_over(&places.file, &settings), TakeOver::Nothing);
    settings.fill_missing().unwrap();

    assert_eq!(entries(&store), written);
}

#[test]
fn a_setting_the_file_did_not_have_is_null_and_has_its_default() {
    let places = places();
    Settings::save_text_size(&places.file, size(20)).unwrap();
    let store = store(&places);
    let settings = SettingsEntries::new(store.clone());

    take_over(&places.file, &settings);

    let kept: Vec<(String, Value)> = entries(&store)
        .into_iter()
        .map(|(key, value, _, _)| (key, value))
        .collect();
    assert_eq!(
        kept,
        vec![
            ("pane_runtime".to_owned(), Value::Null),
            ("persistence".to_owned(), Value::Null),
            ("rendering".to_owned(), Value::Null),
            ("text_size".to_owned(), json!(20)),
            ("window_bar".to_owned(), Value::Null),
        ]
    );
    let (loaded, _) = settings.load().unwrap();
    assert_eq!(loaded.rendering, Rendering::default());
    assert_eq!(loaded.persistence, Persistence::default());
    assert_eq!(loaded.text_size, size(20));
}

#[test]
fn a_broken_settings_file_is_kept_where_it_is_and_reported() {
    let contents: [&[u8]; 3] = [b"{ not json", b"{\"text_size\": 13}", b"[1]"];
    for content in contents {
        let places = places();
        std::fs::write(&places.file, content).unwrap();
        let store = store(&places);
        let settings = SettingsEntries::new(store.clone());

        let result = take_over(&places.file, &settings);

        assert!(
            matches!(&result, TakeOver::Damaged { reason } if !reason.is_empty()),
            "{result:?}"
        );
        assert_eq!(std::fs::read(&places.file).unwrap(), content);
        assert!(!taken_over(&places.file).exists());
        assert!(entries(&store).is_empty());
    }
}

#[test]
fn a_mended_settings_file_is_taken_over_at_the_next_start() {
    let places = places();
    std::fs::write(&places.file, b"{\"persistence\": \"never\"}").unwrap();
    let store = store(&places);
    let settings = SettingsEntries::new(store.clone());
    assert!(matches!(
        take_over(&places.file, &settings),
        TakeOver::Damaged { .. }
    ));

    std::fs::write(&places.file, b"{\"persistence\": \"none\"}").unwrap();

    assert!(matches!(
        take_over(&places.file, &settings),
        TakeOver::Done { .. }
    ));
    assert_eq!(settings.load().unwrap().0.persistence, Persistence::None);
}

#[test]
fn every_setting_gets_an_entry_of_its_own_with_null_at_the_first_start() {
    let places = places();
    let store = store(&places);
    let settings = SettingsEntries::new(store.clone());

    settings.fill_missing().unwrap();

    let kept = entries(&store);
    let keys: Vec<&str> = kept.iter().map(|(key, ..)| key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "pane_runtime",
            "persistence",
            "rendering",
            "text_size",
            "window_bar"
        ]
    );
    assert!(kept.iter().all(|(_, value, ..)| value.is_null()));
    assert_eq!(settings.load().unwrap(), (Settings::default(), Vec::new()));
}

/// Fails if the choice is not kept, if a word nobody knows (a runtime of a
/// later Mimir) opens panes without a box, or if it is not reported.
#[test]
fn what_panes_run_in_is_kept_and_an_unknown_word_is_the_box() {
    let places = places();
    let store = store(&places);
    let settings = SettingsEntries::new(store.clone());
    settings.fill_missing().unwrap();
    assert_eq!(settings.load().unwrap().0.pane_runtime, PaneRuntime::Plain);

    settings.save_pane_runtime(PaneRuntime::Box).unwrap();
    assert_eq!(settings.load().unwrap().0.pane_runtime, PaneRuntime::Box);
    assert_eq!(entries(&store).len(), KEYS.len(), "no second entry");

    let id = entries(&store)
        .into_iter()
        .find(|(key, ..)| key == "pane_runtime")
        .map(|(_, _, id, _)| id)
        .unwrap();
    store
        .put(
            KIND,
            &id,
            &json!({ "key": "pane_runtime", "value": "container" }),
        )
        .unwrap();
    let (loaded, refused) = settings.load().unwrap();
    assert_eq!(loaded.pane_runtime, PaneRuntime::Box);
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0].key, "pane_runtime");
}

/// Fails if the choice of who draws the bar of the window is not kept in
/// its one entry, or if a word nobody knows is taken for anything but the
/// default, without a word about it (`docs/SPEC.md`, "Fensterleiste und Tabs
/// der Agenten").
#[test]
fn who_draws_the_bar_of_the_window_is_kept_and_an_unknown_word_is_the_default() {
    let places = places();
    let store = store(&places);
    let settings = SettingsEntries::new(store.clone());
    settings.fill_missing().unwrap();
    assert_eq!(settings.load().unwrap().0.window_bar, WindowBar::Auto);

    for choice in [WindowBar::Mimir, WindowBar::System, WindowBar::Auto, WindowBar::Mimir] {
        settings.save_window_bar(choice).unwrap();
        assert_eq!(settings.load().unwrap().0.window_bar, choice);
    }
    let kept = entries(&store);
    assert_eq!(kept.len(), KEYS.len(), "no second entry");
    let (_, value, id, _) = kept
        .into_iter()
        .find(|(key, ..)| key == "window_bar")
        .unwrap();
    assert_eq!(value, json!("mimir"));

    store
        .put(
            KIND,
            &id,
            &json!({ "key": "window_bar", "value": "none" }),
        )
        .unwrap();
    let (loaded, refused) = settings.load().unwrap();
    assert_eq!(loaded.window_bar, WindowBar::Auto);
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0].key, "window_bar");
}

#[test]
fn a_chosen_text_size_is_kept_in_its_entry() {
    let places = places();
    let store = store(&places);
    let settings = SettingsEntries::new(store.clone());
    settings.fill_missing().unwrap();
    let id = entries(&store)
        .into_iter()
        .find(|(key, ..)| key == "text_size")
        .map(|(_, _, id, _)| id)
        .unwrap();

    settings.save_text_size(size(12)).unwrap();

    assert_eq!(settings.load().unwrap().0.text_size, size(12));
    let after = entries(&store);
    assert_eq!(after.len(), KEYS.len());
    assert!(after
        .iter()
        .any(|(key, value, kept_id, _)| key == "text_size"
            && *value == json!(12)
            && *kept_id == id));
}

#[test]
fn a_wrong_value_costs_only_its_own_setting() {
    let places = places();
    let store = store(&places);
    let put = |key: &str, value: Value| {
        store
            .put(
                KIND,
                &Store::new_id().unwrap(),
                &json!({ "key": key, "value": value }),
            )
            .unwrap();
    };
    put("text_size", json!(13));
    put("persistence", json!("none"));
    let settings = SettingsEntries::new(store.clone());

    let (loaded, refused) = settings.load().unwrap();

    assert_eq!(loaded.persistence, Persistence::None);
    assert_eq!(loaded.text_size, TextSize::DEFAULT);
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0].key, "text_size");
}

#[test]
fn of_two_entries_for_one_setting_the_one_changed_last_counts() {
    let places = places();
    let clock = Arc::new(AtomicU64::new(1_000));
    let ticking = clock.clone();
    let store = Arc::new(
        Store::open_with_clock(&places.data, move || ticking.fetch_add(1, Ordering::SeqCst))
            .unwrap(),
    );
    for value in ["none", "tmux"] {
        store
            .put(
                KIND,
                &Store::new_id().unwrap(),
                &json!({ "key": "persistence", "value": value }),
            )
            .unwrap();
    }
    let settings = SettingsEntries::new(store);

    assert_eq!(settings.load().unwrap().0.persistence, Persistence::Tmux);
}

#[test]
fn the_rendering_of_another_device_does_not_count() {
    let places = places();
    let store = store(&places);
    let elsewhere = tempfile::tempdir().unwrap();
    let other = Store::open(elsewhere.path()).unwrap();
    let id = Store::new_id().unwrap();
    other
        .put(KIND, &id, &json!({ "key": "rendering", "value": "gpu" }))
        .unwrap();
    std::fs::create_dir_all(places.data.join(KIND)).unwrap();
    let file = format!("{id}.json");
    std::fs::copy(
        elsewhere.path().join(KIND).join(&file),
        places.data.join(KIND).join(&file),
    )
    .unwrap();
    let settings = SettingsEntries::new(store);

    assert_eq!(settings.load().unwrap().0.rendering, Rendering::Auto);
}
