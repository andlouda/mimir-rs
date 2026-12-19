//! The file that keeps the arrangement of the window between runs.

use std::os::unix::fs::PermissionsExt;

use mimir_ui::layout::{layout_path, Layout, VERSION};
use mimir_ui::split::{Axis, Node};

fn layout() -> Layout {
    Layout {
        version: VERSION,
        tree: Some(Node::Split {
            axis: Axis::Row,
            children: vec![
                Node::Pane("pane-1".to_owned()),
                Node::Split {
                    axis: Axis::Column,
                    children: vec![
                        Node::Pane("pane-2".to_owned()),
                        Node::Pane("pane-3".to_owned()),
                    ],
                    shares: vec![0.25, 0.75],
                },
            ],
            shares: vec![0.5, 0.5],
        }),
        minimized: vec!["pane-3".to_owned()],
        isolated: vec!["pane-2".to_owned()],
        sidebar_width: 150.,
        sidebar_shown: false,
    }
}

#[test]
fn what_is_saved_is_what_is_loaded() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory
        .path()
        .join("state")
        .join("mimir-rs")
        .join("layout.json");

    layout().save(&path).unwrap();

    assert_eq!(Layout::load(&path), Ok(Some(layout())));
    // Saving again replaces the file and leaves nothing beside it.
    let other = Layout {
        minimized: Vec::new(),
        ..layout()
    };
    other.save(&path).unwrap();
    assert_eq!(Layout::load(&path), Ok(Some(other)));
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

    layout().save(&path).unwrap();

    let mode =
        |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(path.parent().unwrap()), 0o700);
}

#[test]
fn without_a_file_there_is_no_layout() {
    let directory = tempfile::tempdir().unwrap();

    assert_eq!(
        Layout::load(&directory.path().join("layout.json")),
        Ok(None)
    );
}

#[test]
fn a_file_of_another_version_is_not_guessed_at() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layout.json");
    let newer = serde_json::to_string(&layout())
        .unwrap()
        .replace("\"version\":1", "\"version\":2");
    assert!(newer.contains("\"version\":2"));
    std::fs::write(&path, newer).unwrap();

    assert_eq!(Layout::load(&path), Ok(None));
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
        match Layout::load(&path) {
            // "[]" has no version: it is taken for another version's file.
            Ok(None) if damaged == "[]" => {}
            Err(error) => assert!(error.to_string().contains("layout.json"), "{error}"),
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
    layout().save(&path).unwrap();
    // The file as an older Mimir wrote it: without the list.
    let whole = std::fs::read_to_string(&path).unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&whole).unwrap();
    assert_eq!(value["isolated"], serde_json::json!(["pane-2"]));
    value.as_object_mut().unwrap().remove("isolated");
    std::fs::write(&path, value.to_string()).unwrap();

    let read = Layout::load(&path).unwrap().expect("a layout");

    assert_eq!(read.isolated, Vec::<String>::new());
    assert_eq!(read.minimized, ["pane-3"]);
}
