//! The file of the arrangement.

use super::*;

#[test]
fn what_is_saved_is_what_is_loaded() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory
        .path()
        .join("state")
        .join("mimir-rs")
        .join("layout.json");

    kept().save(&path).unwrap();

    assert_eq!(Kept::load(&path), (kept(), None));
    // Saving again replaces the file and leaves nothing beside it.
    let other = Kept {
        layout: Some(Layout {
            minimized: Vec::new(),
            ..layout()
        }),
        ..kept()
    };
    other.save(&path).unwrap();
    assert_eq!(Kept::load(&path), (other, None));
    let left: Vec<_> = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(left, ["layout.json"]);
}

#[test]
fn the_file_and_its_directory_are_the_users_alone() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("mimir-rs").join("layout.json");

    kept().save(&path).unwrap();

    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(path.parent().unwrap()), 0o700);
}

#[test]
fn without_a_file_nothing_is_remembered() {
    let directory = tempfile::tempdir().unwrap();

    assert_eq!(
        Kept::load(&directory.path().join("layout.json")),
        (Kept::default(), None)
    );
}

#[test]
fn a_file_of_another_version_is_not_guessed_at() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layout.json");
    kept().save(&path).unwrap();
    let whole = std::fs::read_to_string(&path).unwrap();
    let mut newer: serde_json::Value = serde_json::from_str(&whole).unwrap();
    assert_eq!(newer["version"], json!(VERSION));
    newer["version"] = json!(VERSION + 1);
    // Neither is its part about the window: what a number means there may
    // have changed with the version. Nor its part about the agent panel.
    assert!(newer.get("window").is_some());
    assert!(newer.get("agent_panel").is_some());
    std::fs::write(&path, newer.to_string()).unwrap();

    assert_eq!(Kept::load(&path), (Kept::default(), None));
}

#[test]
fn a_damaged_file_is_an_error_that_names_the_file() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layout.json");
    let whole = serde_json::to_string(&layout()).unwrap();
    for damaged in [
        "not json".to_owned(),
        "[]".to_owned(),
        whole[..whole.len() / 2].to_owned(),
        whole.replace("\"minimized\"", "\"minimised\""),
        whole.replace("150.0", "-1.0"),
        whole.replace(
            "\"sidebar_shown\":false",
            "\"sidebar_shown\":false,\"more\":1",
        ),
    ] {
        std::fs::write(&path, &damaged).unwrap();
        match Kept::load(&path) {
            // "[]" has no version: it is taken for another version's file.
            (read, None) if damaged == "[]" => assert_eq!(read, Kept::default()),
            (read, Some(error)) => {
                assert!(error.to_string().contains("layout.json"), "{error}");
                // No arrangement is made up from what could not be read.
                assert_eq!(read.layout, None, "{damaged:?}");
            }
            other => panic!("{damaged:?} was read as {other:?}"),
        }
    }
}

#[test]
fn the_file_lies_with_the_state_of_programs() {
    let variables = |pairs: &'static [(&'static str, &'static str)]| {
        move |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        }
    };

    assert_eq!(
        layout_path(variables(&[
            ("XDG_STATE_HOME", "/state"),
            ("HOME", "/home/someone")
        ])),
        Some("/state/mimir-rs/layout.json".into())
    );
    assert_eq!(
        layout_path(variables(&[("HOME", "/home/someone")])),
        Some("/home/someone/.local/state/mimir-rs/layout.json".into())
    );
    // A relative path could mean any directory.
    assert_eq!(
        layout_path(variables(&[
            ("XDG_STATE_HOME", "state"),
            ("HOME", "/home/someone")
        ])),
        Some("/home/someone/.local/state/mimir-rs/layout.json".into())
    );
    assert_eq!(layout_path(variables(&[])), None);
}

#[test]
fn a_layout_written_before_there_was_isolation_is_read_with_no_pane_isolated() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layout.json");
    kept().save(&path).unwrap();
    // The file as an older Mimir wrote it: without the list.
    let whole = std::fs::read_to_string(&path).unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&whole).unwrap();
    assert_eq!(value["isolated"], json!(["pane-2"]));
    value.as_object_mut().unwrap().remove("isolated");
    std::fs::write(&path, value.to_string()).unwrap();

    let read = Kept::load(&path).0.layout.expect("a layout");

    assert_eq!(read.isolated, Vec::<String>::new());
    assert_eq!(read.minimized, ["pane-3"]);
}
