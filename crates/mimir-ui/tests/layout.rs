//! The file that keeps the arrangement of the window between runs, and with
//! it how large the window was and where it stood, and whether the agent
//! panel was shown and how wide.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use mimir_ui::layout::{
    layout_path, Fixed, Kept, Layout, Opening, PanelPlace, Screen, Seen, WindowPlace, WindowState,
    DEFAULT_WINDOW, MIN_WINDOW, VERSION,
};
use mimir_ui::split::{Axis, Node};
use serde_json::json;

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
        directories: Default::default(),
    }
}

/// A window as the user left it: not maximised, somewhere on the display.
fn place() -> WindowPlace {
    WindowPlace {
        width: Some(1280.),
        height: Some(800.),
        state: WindowState::Windowed,
        position: Some((120., 80.)),
    }
}

/// The agent panel as the user left it: shown, and wider than it comes.
fn panel() -> PanelPlace {
    PanelPlace {
        shown: true,
        width: Some(520.),
    }
}

/// The arrangement, the place of the window and the agent panel, as a run
/// with sessions keeps them.
fn kept() -> Kept {
    Kept {
        layout: Some(layout()),
        window: place(),
        panel: panel(),
    }
}

/// One display of 1920 by 1080 at the origin.
fn one_screen() -> [Screen; 1] {
    [Screen {
        x: 0.,
        y: 0.,
        width: 1920.,
        height: 1080.,
    }]
}

/// A window that is shown and not maximised, smaller than `place()` and
/// elsewhere.
fn seen() -> Seen {
    Seen {
        shown: true,
        state: WindowState::Windowed,
        width: 900.,
        height: 600.,
        position: Some((40., 30.)),
    }
}

/// A layout file with the arrangement of `layout()` and this about the
/// window, whatever it is.
fn write_with_window(path: &Path, window: serde_json::Value) {
    let mut whole = serde_json::to_value(layout()).unwrap();
    whole["window"] = window;
    std::fs::write(path, whole.to_string()).unwrap();
}

/// The file `kept()` is saved as, with this about the agent panel in the
/// place of what stands there, whatever it is.
fn write_with_panel(path: &Path, panel: serde_json::Value) {
    kept().save(path).unwrap();
    let whole = std::fs::read_to_string(path).unwrap();
    let mut whole: serde_json::Value = serde_json::from_str(&whole).unwrap();
    assert!(whole.get("agent_panel").is_some(), "the file has the part");
    whole["agent_panel"] = panel;
    std::fs::write(path, whole.to_string()).unwrap();
}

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

#[test]
fn a_file_written_before_the_window_was_remembered_is_read_as_before() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layout.json");
    // The file as an older Mimir wrote it: the arrangement and nothing else.
    let whole = serde_json::to_string_pretty(&layout()).unwrap();
    std::fs::write(&path, whole).unwrap();

    assert_eq!(
        Kept::load(&path),
        (
            Kept {
                layout: Some(layout()),
                window: WindowPlace::default(),
                panel: PanelPlace::default(),
            },
            None
        )
    );
}

#[test]
fn the_place_of_the_window_survives_writing_and_reading() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layout.json");
    for window in [
        place(),
        // No whole number of pixels, as a scaled display gives it, and one
        // that has no short form in the file: it comes back exactly.
        WindowPlace {
            width: Some(1280.3),
            height: Some(799.5),
            ..place()
        },
        WindowPlace {
            state: WindowState::Maximized,
            ..place()
        },
        WindowPlace {
            state: WindowState::Fullscreen,
            ..place()
        },
        // Wayland does not say where a window is.
        WindowPlace {
            position: None,
            ..place()
        },
        // A window that hangs over the left edge has a place below zero.
        WindowPlace {
            position: Some((-200., 0.)),
            ..place()
        },
        // Maximised from its first moment: the size it comes back to was
        // never seen.
        WindowPlace {
            width: None,
            height: None,
            state: WindowState::Maximized,
            position: None,
        },
    ] {
        let whole = Kept {
            layout: Some(layout()),
            window,
            panel: panel(),
        };
        whole.save(&path).unwrap();

        assert_eq!(Kept::load(&path), (whole, None), "{window:?}");
    }
}

#[test]
fn the_place_of_the_window_is_kept_without_an_arrangement() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layout.json");
    // A run that keeps no sessions has no arrangement to keep. Its window
    // has a size and a place all the same.
    let only_the_window = Kept {
        layout: None,
        window: place(),
        panel: PanelPlace::default(),
    };

    only_the_window.save(&path).unwrap();

    assert_eq!(Kept::load(&path), (only_the_window, None));
    // The file says of which version it is and nothing about panes.
    let whole = std::fs::read_to_string(&path).unwrap();
    let value: serde_json::Value = serde_json::from_str(&whole).unwrap();
    let mut keys: Vec<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["version", "window"]);
}

#[test]
fn a_place_of_which_nothing_is_known_is_not_written() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layout.json");
    let nothing_known = Kept {
        layout: Some(layout()),
        window: WindowPlace::default(),
        panel: PanelPlace::default(),
    };

    nothing_known.save(&path).unwrap();

    // The file is then the one an older Mimir wrote and reads. That one
    // refuses every key it does not know, as `Layout` read alone does.
    let whole = std::fs::read_to_string(&path).unwrap();
    assert_eq!(serde_json::from_str::<Layout>(&whole).unwrap(), layout());
    assert_eq!(Kept::load(&path), (nothing_known, None));
}

#[test]
fn an_older_mimir_refuses_a_file_with_the_place_of_the_window_and_does_not_misread_it() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layout.json");
    // Nothing but the window beside the arrangement: the refusal is to be
    // about the window.
    let with_the_window = Kept {
        panel: PanelPlace::default(),
        ..kept()
    };

    with_the_window.save(&path).unwrap();

    // An older Mimir reads the file as `Layout` alone and refuses every key
    // it does not know. So it says that it did not use the arrangement and
    // starts as if for the first time; it never takes the file for
    // something it is not. Only a trick could hide the window from it.
    let whole = std::fs::read_to_string(&path).unwrap();
    let refusal = serde_json::from_str::<Layout>(&whole).unwrap_err();
    assert!(refusal.to_string().contains("window"), "{refusal}");
}

#[test]
fn each_piece_of_nonsense_about_the_window_is_dropped_for_itself() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layout.json");
    let sound = json!({
        "width": 1280, "height": 800, "state": "maximized", "x": 120, "y": 80
    });
    let read = WindowPlace {
        width: Some(1280.),
        height: Some(800.),
        state: WindowState::Maximized,
        position: Some((120., 80.)),
    };
    let no_width = WindowPlace {
        width: None,
        ..read
    };
    let no_height = WindowPlace {
        height: None,
        ..read
    };
    let no_state = WindowPlace {
        state: WindowState::Windowed,
        ..read
    };
    // Half a place is no place.
    let no_position = WindowPlace {
        position: None,
        ..read
    };
    write_with_window(&path, sound.clone());
    assert_eq!(Kept::load(&path).0.window, read);

    let cases = [
        // No size a window can have: nothing, less than nothing, less than
        // a pixel, more than any display has, more than the kind of number
        // a size is kept in can say.
        ("width", json!(0), no_width),
        ("width", json!(-1280), no_width),
        ("width", json!(0.25), no_width),
        ("width", json!(1e9), no_width),
        ("height", json!(0.0), no_height),
        ("height", json!(-0.5), no_height),
        ("height", json!(1e300), no_height),
        // No number at all.
        ("width", json!("1280"), no_width),
        ("width", json!(null), no_width),
        ("height", json!([800]), no_height),
        ("height", json!({"is": 800}), no_height),
        ("height", json!(true), no_height),
        // A state nobody knows is the ordinary one.
        ("state", json!("floating"), no_state),
        ("state", json!("Maximized"), no_state),
        ("state", json!(1), no_state),
        ("state", json!(null), no_state),
        // No place a window can be at.
        ("x", json!(1e9), no_position),
        ("x", json!(-1e9), no_position),
        ("x", json!("left"), no_position),
        ("y", json!(1e300), no_position),
        ("y", json!(null), no_position),
        ("y", json!([80]), no_position),
    ];
    for (key, nonsense, expected) in cases {
        let mut window = sound.clone();
        window[key] = nonsense.clone();
        write_with_window(&path, window);

        // The rest of what is said about the window is kept, and so is the
        // arrangement of the panes; nobody is told of an error.
        let expected = Kept {
            layout: Some(layout()),
            window: expected,
            panel: PanelPlace::default(),
        };
        assert_eq!(Kept::load(&path), (expected, None), "{key}: {nonsense}");
    }

    // What is not said is not known, and the rest is.
    for (key, expected) in [
        ("width", no_width),
        ("height", no_height),
        ("state", no_state),
        ("x", no_position),
        ("y", no_position),
    ] {
        let mut window = sound.clone();
        window.as_object_mut().unwrap().remove(key);
        write_with_window(&path, window);

        assert_eq!(Kept::load(&path).0.window, expected, "without {key}");
    }
}

#[test]
fn nonsense_in_the_place_of_the_window_never_loses_the_arrangement() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layout.json");
    let nothing_known = Kept {
        layout: Some(layout()),
        window: WindowPlace::default(),
        panel: PanelPlace::default(),
    };
    for nonsense in [
        json!("large"),
        json!(7),
        json!(null),
        json!(false),
        json!([1280, 800]),
        json!({}),
        // Keys nobody knows say nothing.
        json!({"more": true, "wide": 1280}),
        json!({"width": {"width": 1280}, "height": "high", "state": [], "x": {}, "y": ""}),
    ] {
        write_with_window(&path, nonsense.clone());

        assert_eq!(
            Kept::load(&path),
            (nothing_known.clone(), None),
            "{nonsense}"
        );
    }
}

#[test]
fn a_damaged_arrangement_does_not_take_the_place_of_the_window_with_it() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layout.json");
    kept().save(&path).unwrap();
    let whole = std::fs::read_to_string(&path).unwrap();
    let mut damaged: serde_json::Value = serde_json::from_str(&whole).unwrap();
    damaged["sidebar_width"] = json!(-1.0);
    std::fs::write(&path, damaged.to_string()).unwrap();

    let (read, error) = Kept::load(&path);

    // The window has nothing to do with the panes: it opens where it was,
    // and the user is told that the arrangement was not used. Nor has the
    // agent panel: it is as it was left.
    assert_eq!(
        read,
        Kept {
            layout: None,
            window: place(),
            panel: panel(),
        }
    );
    let error = error.expect("an error about the arrangement");
    assert!(error.to_string().contains("layout.json"), "{error}");
}

#[test]
fn the_agent_panel_survives_writing_and_reading() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layout.json");
    for panel in [
        panel(),
        // Put away, and still as wide as the user made it: it comes back
        // that wide.
        PanelPlace {
            shown: false,
            width: Some(520.),
        },
        // Shown and never dragged: no width is the user's.
        PanelPlace {
            shown: true,
            width: None,
        },
        // No whole number of pixels, as a drag on a scaled display leaves
        // it, and one that has no short form in the file: it comes back
        // exactly.
        PanelPlace {
            shown: true,
            width: Some(431.7),
        },
        // Narrower than a panel can be read at, or wider than a window is:
        // the file keeps what it is given. Whoever shows the panel holds
        // the width to the window that is there then.
        PanelPlace {
            shown: true,
            width: Some(12.),
        },
        PanelPlace {
            shown: false,
            width: Some(9000.),
        },
    ] {
        let whole = Kept { panel, ..kept() };
        whole.save(&path).unwrap();

        assert_eq!(Kept::load(&path), (whole, None), "{panel:?}");
    }
}

#[test]
fn a_file_written_before_the_agent_panel_was_remembered_is_read_as_before() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layout.json");
    // The file as the Mimir before this one wrote it: the arrangement and
    // the place of the window, and nothing about the panel.
    let mut whole = serde_json::to_value(layout()).unwrap();
    whole["window"] = json!({
        "width": 1280, "height": 800, "state": "windowed", "x": 120, "y": 80
    });
    std::fs::write(&path, whole.to_string()).unwrap();

    // The panel is put away and has its usual width, as it was then.
    assert_eq!(
        Kept::load(&path),
        (
            Kept {
                layout: Some(layout()),
                window: place(),
                panel: PanelPlace::default(),
            },
            None
        )
    );
    assert_eq!(
        PanelPlace::default(),
        PanelPlace {
            shown: false,
            width: None,
        }
    );
}

#[test]
fn an_agent_panel_of_which_nothing_is_known_is_not_written() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layout.json");
    // The panel was never brought out and never dragged.
    let untouched = Kept {
        panel: PanelPlace::default(),
        ..kept()
    };

    untouched.save(&path).unwrap();

    // The file is then the one the Mimir before this one wrote and reads.
    let whole = std::fs::read_to_string(&path).unwrap();
    let value: serde_json::Value = serde_json::from_str(&whole).unwrap();
    assert_eq!(value.get("agent_panel"), None);
    assert!(value.get("window").is_some());
    assert_eq!(Kept::load(&path), (untouched, None));
}

#[test]
fn the_agent_panel_is_kept_without_an_arrangement() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layout.json");
    // A run that keeps no sessions has no arrangement to keep. Its panel
    // is as the user left it all the same.
    let without_panes = Kept {
        layout: None,
        window: place(),
        panel: panel(),
    };

    without_panes.save(&path).unwrap();

    assert_eq!(Kept::load(&path), (without_panes, None));
    // The file says of which version it is and nothing about panes.
    let whole = std::fs::read_to_string(&path).unwrap();
    let value: serde_json::Value = serde_json::from_str(&whole).unwrap();
    let mut keys: Vec<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["agent_panel", "version", "window"]);

    // Nor does the panel need the window: a file with the panel alone is
    // read as one without an arrangement, and nobody is told of an error.
    let only_the_panel = Kept {
        layout: None,
        window: WindowPlace::default(),
        panel: panel(),
    };
    only_the_panel.save(&path).unwrap();
    assert_eq!(Kept::load(&path), (only_the_panel, None));
}

#[test]
fn an_older_mimir_refuses_a_file_with_the_agent_panel_and_does_not_misread_it() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layout.json");
    // Nothing but the panel beside the arrangement: the refusal is to be
    // about the panel.
    let with_the_panel = Kept {
        window: WindowPlace::default(),
        ..kept()
    };

    with_the_panel.save(&path).unwrap();

    // As with the place of the window: an older Mimir says that it did not
    // use the arrangement, and never takes the file for something it is
    // not.
    let whole = std::fs::read_to_string(&path).unwrap();
    let refusal = serde_json::from_str::<Layout>(&whole).unwrap_err();
    assert!(refusal.to_string().contains("agent_panel"), "{refusal}");
}

#[test]
fn each_piece_of_nonsense_about_the_agent_panel_is_dropped_for_itself() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layout.json");
    let sound = json!({ "shown": true, "width": 520 });
    let read = PanelPlace {
        shown: true,
        width: Some(520.),
    };
    let no_width = PanelPlace {
        width: None,
        ..read
    };
    // What does not say that the panel is shown leaves it put away.
    let not_shown = PanelPlace {
        shown: false,
        ..read
    };
    write_with_panel(&path, sound.clone());
    assert_eq!(Kept::load(&path).0.panel, read);

    let cases = [
        // No width anything in a window can have: nothing, less than
        // nothing, less than a pixel, more than any display has, more than
        // the kind of number a width is kept in can say.
        ("width", json!(0), no_width),
        ("width", json!(-520), no_width),
        ("width", json!(0.25), no_width),
        ("width", json!(1e9), no_width),
        ("width", json!(1e300), no_width),
        // No number at all.
        ("width", json!("520"), no_width),
        ("width", json!(null), no_width),
        ("width", json!([520]), no_width),
        ("width", json!({"is": 520}), no_width),
        ("width", json!(true), no_width),
        // Only yes is yes.
        ("shown", json!("true"), not_shown),
        ("shown", json!(1), not_shown),
        ("shown", json!(null), not_shown),
        ("shown", json!([true]), not_shown),
        ("shown", json!({"is": true}), not_shown),
    ];
    for (key, nonsense, expected) in cases {
        let mut panel = sound.clone();
        panel[key] = nonsense.clone();
        write_with_panel(&path, panel);

        // The rest of what is said about the panel is kept, and so are the
        // arrangement of the panes and the place of the window; nobody is
        // told of an error.
        let expected = Kept {
            panel: expected,
            ..kept()
        };
        assert_eq!(Kept::load(&path), (expected, None), "{key}: {nonsense}");
    }

    // What is not said is not known, and the rest is.
    for (key, expected) in [("width", no_width), ("shown", not_shown)] {
        let mut panel = sound.clone();
        panel.as_object_mut().unwrap().remove(key);
        write_with_panel(&path, panel);

        assert_eq!(Kept::load(&path).0.panel, expected, "without {key}");
    }
}

#[test]
fn nonsense_about_the_agent_panel_never_loses_the_arrangement_or_the_place_of_the_window() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layout.json");
    let nothing_known = Kept {
        panel: PanelPlace::default(),
        ..kept()
    };
    for nonsense in [
        json!("wide"),
        json!(520),
        json!(null),
        json!(true),
        json!([true, 520]),
        json!({}),
        // Keys nobody knows say nothing.
        json!({"more": true, "wide": 520}),
        json!({"shown": {"shown": true}, "width": "wide"}),
    ] {
        write_with_panel(&path, nonsense.clone());

        assert_eq!(
            Kept::load(&path),
            (nothing_known.clone(), None),
            "{nonsense}"
        );
    }
}

#[test]
fn nonsense_about_the_window_does_not_take_the_agent_panel_with_it() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layout.json");
    kept().save(&path).unwrap();
    let whole = std::fs::read_to_string(&path).unwrap();
    let mut damaged: serde_json::Value = serde_json::from_str(&whole).unwrap();
    damaged["window"] = json!("large");
    std::fs::write(&path, damaged.to_string()).unwrap();

    // The three parts of the file stand each for itself.
    assert_eq!(
        Kept::load(&path),
        (
            Kept {
                window: WindowPlace::default(),
                ..kept()
            },
            None
        )
    );
}

#[test]
fn with_nothing_remembered_the_window_opens_at_its_first_size_where_the_system_puts_it() {
    assert_eq!(
        WindowPlace::default().opening(Fixed::default(), &one_screen(), true),
        Opening {
            width: DEFAULT_WINDOW.0,
            height: DEFAULT_WINDOW.1,
            state: WindowState::Windowed,
            position: None,
        }
    );
}

#[test]
fn the_window_opens_as_large_as_it_was_in_the_state_it_was_in_where_it_was() {
    for state in [
        WindowState::Windowed,
        WindowState::Maximized,
        WindowState::Fullscreen,
    ] {
        let remembered = WindowPlace { state, ..place() };

        // Maximised or fullscreen, the size and the position are the ones
        // the window comes back to when it is neither any more.
        assert_eq!(
            remembered.opening(Fixed::default(), &one_screen(), true),
            Opening {
                width: 1280.,
                height: 800.,
                state,
                position: Some((120., 80.)),
            }
        );
    }
}

#[test]
fn the_position_is_used_only_where_the_window_system_takes_one() {
    // Under Wayland a program does not say where its window goes. A
    // position in the file (written under X11) is not handed on there.
    assert_eq!(
        place().opening(Fixed::default(), &one_screen(), false),
        Opening {
            width: 1280.,
            height: 800.,
            state: WindowState::Windowed,
            position: None,
        }
    );
}

#[test]
fn a_size_out_of_range_is_brought_into_the_range_of_the_display() {
    let screens = one_screen();
    let opened = |width: f32, height: f32| {
        let remembered = WindowPlace {
            width: Some(width),
            height: Some(height),
            ..WindowPlace::default()
        };
        let opening = remembered.opening(Fixed::default(), &screens, true);
        (opening.width, opening.height)
    };

    // Larger than the display (it was a larger one last time): as large as
    // the display, each side for itself.
    assert_eq!(opened(2560., 800.), (1920., 800.));
    assert_eq!(opened(1280., 1440.), (1280., 1080.));
    assert_eq!(opened(5000., 5000.), (1920., 1080.));
    // Smaller than a window that is of any use.
    assert_eq!(opened(40., 800.), (MIN_WINDOW.0, 800.));
    assert_eq!(opened(1280., 1.), (1280., MIN_WINDOW.1));
    // In range, the ends of the range included: as it was.
    assert_eq!(opened(1920., 1080.), (1920., 1080.));
    assert_eq!(opened(MIN_WINDOW.0, MIN_WINDOW.1), MIN_WINDOW);
    assert_eq!(opened(1000.5, 650.25), (1000.5, 650.25));
}

#[test]
fn a_maximised_window_comes_back_to_a_size_the_display_has_room_for() {
    let remembered = WindowPlace {
        width: Some(4000.),
        height: Some(3000.),
        state: WindowState::Maximized,
        position: None,
    };

    assert_eq!(
        remembered.opening(Fixed::default(), &one_screen(), true),
        Opening {
            width: 1920.,
            height: 1080.,
            state: WindowState::Maximized,
            position: None,
        }
    );
}

#[test]
fn among_several_displays_the_largest_bounds_the_size() {
    let screens = [
        Screen {
            x: 0.,
            y: 0.,
            width: 1280.,
            height: 1024.,
        },
        Screen {
            x: 1280.,
            y: 0.,
            width: 2560.,
            height: 720.,
        },
    ];
    let remembered = WindowPlace {
        width: Some(3000.),
        height: Some(3000.),
        ..WindowPlace::default()
    };

    // Which display the window comes to is the choice of the window
    // system. No display is wider or higher than this.
    let opening = remembered.opening(Fixed::default(), &screens, false);

    assert_eq!((opening.width, opening.height), (2560., 1024.));
}

#[test]
fn a_display_smaller_than_the_smallest_window_has_the_last_word() {
    let small = [Screen {
        x: 0.,
        y: 0.,
        width: 300.,
        height: 200.,
    }];
    let tiny = WindowPlace {
        width: Some(40.),
        height: Some(40.),
        ..WindowPlace::default()
    };

    for remembered in [tiny, WindowPlace::default()] {
        let opening = remembered.opening(Fixed::default(), &small, true);

        assert_eq!((opening.width, opening.height), (300., 200.));
    }
}

#[test]
fn without_a_display_the_size_is_held_to_what_a_window_can_have() {
    let remembered = WindowPlace {
        width: Some(5000.),
        height: Some(40.),
        ..WindowPlace::default()
    };
    // A display that says nonsense about itself is no display.
    let nonsense = [
        Screen {
            x: 0.,
            y: 0.,
            width: 0.,
            height: 1080.,
        },
        Screen {
            x: 0.,
            y: 0.,
            width: 1920.,
            height: f32::NAN,
        },
        Screen {
            x: f32::INFINITY,
            y: 0.,
            width: 1920.,
            height: 1080.,
        },
        Screen {
            x: 0.,
            y: 0.,
            width: -1920.,
            height: -1080.,
        },
    ];

    let none: [Screen; 0] = [];

    for screens in [&none[..], &nonsense[..]] {
        let opening = remembered.opening(Fixed::default(), screens, true);

        assert_eq!((opening.width, opening.height), (5000., MIN_WINDOW.1));
    }
}

#[test]
fn a_position_no_display_shows_is_dropped_and_the_size_is_kept() {
    let screens = one_screen();
    let opened_at = |x: f32, y: f32| {
        let remembered = WindowPlace {
            position: Some((x, y)),
            ..place()
        };
        remembered.opening(Fixed::default(), &screens, true)
    };

    // On the display, also with a part of the window beyond an edge of it.
    for (x, y) in [(0., 0.), (120., 80.), (-600., 200.), (1700., 900.)] {
        assert_eq!(opened_at(x, y).position, Some((x, y)), "{x},{y}");
    }
    // Where a display was and is gone, or with so little on the display
    // that nobody sees the window or can take hold of it: at the right, at
    // the left, above, below, far away.
    for (x, y) in [
        (2000., 80.),
        (1900., 80.),
        (-1250., 80.),
        (120., -40.),
        (120., 1050.),
        (120., 5000.),
        (-9000., -9000.),
    ] {
        let opening = opened_at(x, y);

        assert_eq!(opening.position, None, "{x},{y}");
        // The window system then puts the window where it likes, as large
        // as it was.
        assert_eq!((opening.width, opening.height), (1280., 800.), "{x},{y}");
    }
}

#[test]
fn a_second_display_shows_what_the_first_does_not() {
    let both = [
        Screen {
            x: 0.,
            y: 0.,
            width: 1920.,
            height: 1080.,
        },
        Screen {
            x: 1920.,
            y: 0.,
            width: 1920.,
            height: 1080.,
        },
    ];
    let on_the_second = WindowPlace {
        position: Some((2000., 80.)),
        ..place()
    };

    let with_both = on_the_second.opening(Fixed::default(), &both, true);
    // The second display has been taken away since.
    let with_one = on_the_second.opening(Fixed::default(), &both[..1], true);

    assert_eq!(with_both.position, Some((2000., 80.)));
    assert_eq!(with_one.position, None);
}

#[test]
fn where_no_display_is_known_no_position_is_used() {
    // Nothing says that anybody would see the window there.
    assert_eq!(place().opening(Fixed::default(), &[], true).position, None);
}

#[test]
fn numbers_no_window_can_have_are_not_used_wherever_they_come_from() {
    // A place that never was in a file is checked like one that was.
    for nonsense in [
        0.,
        -5.,
        0.5,
        1e9,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ] {
        let wide = WindowPlace {
            width: Some(nonsense),
            ..place()
        };
        let high = WindowPlace {
            height: Some(nonsense),
            ..place()
        };

        let wide = wide.opening(Fixed::default(), &one_screen(), true);
        let high = high.opening(Fixed::default(), &one_screen(), true);

        // The side that is nonsense is as at the first start; the other
        // side and the position are as remembered.
        assert_eq!((wide.width, wide.height), (DEFAULT_WINDOW.0, 800.));
        assert_eq!((high.width, high.height), (1280., DEFAULT_WINDOW.1));
        assert_eq!(wide.position, Some((120., 80.)), "{nonsense}");
        assert_eq!(high.position, Some((120., 80.)), "{nonsense}");
    }
    for nonsense in [1e9, -1e9, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for position in [(nonsense, 80.), (120., nonsense)] {
            let remembered = WindowPlace {
                position: Some(position),
                ..place()
            };

            let opening = remembered.opening(Fixed::default(), &one_screen(), true);

            assert_eq!(opening.position, None, "{position:?}");
            assert_eq!((opening.width, opening.height), (1280., 800.));
        }
    }
}

#[test]
fn what_a_test_fixes_wins_over_what_is_remembered() {
    let remembered = WindowPlace {
        state: WindowState::Maximized,
        ..place()
    };

    // The size: as the test says it, and not maximised, or the window
    // would not have that size.
    let sized = Fixed {
        size: Some((640, 400)),
        position: None,
    };
    assert_eq!(
        remembered.opening(sized, &one_screen(), true),
        Opening {
            width: 640.,
            height: 400.,
            state: WindowState::Windowed,
            position: Some((120., 80.)),
        }
    );
    // The position: handed on whatever the window system does with it, as
    // it was before anything was remembered.
    let placed = Fixed {
        size: None,
        position: Some((0, 260)),
    };
    assert_eq!(
        remembered.opening(placed, &one_screen(), false),
        Opening {
            width: 1280.,
            height: 800.,
            state: WindowState::Maximized,
            position: Some((0., 260.)),
        }
    );
    // Both, taken as they are said: a test may want a window larger than
    // the display, smaller than is of use, or beyond the display.
    let both = Fixed {
        size: Some((3000, 100)),
        position: Some((5000, 5000)),
    };
    assert_eq!(
        remembered.opening(both, &one_screen(), true),
        Opening {
            width: 3000.,
            height: 100.,
            state: WindowState::Windowed,
            position: Some((5000., 5000.)),
        }
    );
}

#[test]
fn the_window_is_remembered_as_it_was_last_seen() {
    let as_seen = WindowPlace {
        width: Some(900.),
        height: Some(600.),
        state: WindowState::Windowed,
        position: Some((40., 30.)),
    };

    assert_eq!(place().seen(seen(), Fixed::default()), as_seen);
    // Also when nothing was remembered before.
    assert_eq!(
        WindowPlace::default().seen(seen(), Fixed::default()),
        as_seen
    );
}

#[test]
fn a_maximised_window_keeps_the_size_and_the_place_it_comes_back_to() {
    for state in [WindowState::Maximized, WindowState::Fullscreen] {
        // The window fills the display now. What it says of its size is the
        // size of the display, not the one to open with next time.
        let filling = Seen {
            state,
            width: 1920.,
            height: 1080.,
            position: Some((0., 0.)),
            ..seen()
        };

        let remembered = place().seen(filling, Fixed::default());

        assert_eq!(remembered, WindowPlace { state, ..place() });
        // Back to the ordinary state, it is seen as it is again.
        assert_eq!(
            remembered.seen(seen(), Fixed::default()),
            WindowPlace {
                width: Some(900.),
                height: Some(600.),
                state: WindowState::Windowed,
                position: Some((40., 30.)),
            }
        );
    }
}

#[test]
fn where_the_system_does_not_say_where_the_window_is_no_position_is_remembered() {
    // Wayland: nobody knows where the window is now. The place an X11
    // session left in the file is not the place of this window.
    let unplaced = Seen {
        position: None,
        ..seen()
    };

    assert_eq!(
        place().seen(unplaced, Fixed::default()),
        WindowPlace {
            width: Some(900.),
            height: Some(600.),
            state: WindowState::Windowed,
            position: None,
        }
    );
}

#[test]
fn a_window_that_is_not_shown_says_nothing_about_its_place() {
    // A maximised window that was put away says under X11 that it is not
    // maximised, and still has the size of the display.
    let put_away = Seen {
        shown: false,
        state: WindowState::Windowed,
        width: 1920.,
        height: 1080.,
        position: Some((0., 0.)),
    };
    let remembered = WindowPlace {
        state: WindowState::Maximized,
        ..place()
    };

    assert_eq!(remembered.seen(put_away, Fixed::default()), remembered);
}

#[test]
fn what_the_window_says_is_checked_like_what_a_file_says() {
    // A window may say nonsense about itself, before the window system has
    // given it its size for instance. Each number stands for itself.
    let no_size = Seen {
        width: 0.,
        height: f32::NAN,
        ..seen()
    };
    assert_eq!(
        place().seen(no_size, Fixed::default()),
        WindowPlace {
            position: Some((40., 30.)),
            ..place()
        }
    );
    let half_a_size = Seen {
        height: -1.,
        ..seen()
    };
    assert_eq!(
        place().seen(half_a_size, Fixed::default()),
        WindowPlace {
            width: Some(900.),
            height: Some(800.),
            state: WindowState::Windowed,
            position: Some((40., 30.)),
        }
    );
    for nowhere in [(f32::NAN, 30.), (40., f32::INFINITY), (1e9, 30.)] {
        let misplaced = Seen {
            position: Some(nowhere),
            ..seen()
        };

        // A place that is none is not remembered, and the old one is not
        // where the window is.
        assert_eq!(
            place().seen(misplaced, Fixed::default()).position,
            None,
            "{nowhere:?}"
        );
    }
}

#[test]
fn what_a_test_fixes_is_not_remembered_as_the_users() {
    let users = WindowPlace {
        state: WindowState::Maximized,
        ..place()
    };

    // A fixed size: neither it nor the state it forces is the user's.
    let sized = Fixed {
        size: Some((640, 400)),
        position: None,
    };
    let seen_sized = Seen {
        width: 640.,
        height: 400.,
        ..seen()
    };
    assert_eq!(
        users.seen(seen_sized, sized),
        WindowPlace {
            position: Some((40., 30.)),
            ..users
        }
    );
    // A fixed position: the size and the state are the user's still.
    let placed = Fixed {
        size: None,
        position: Some((0, 260)),
    };
    let seen_placed = Seen {
        position: Some((0., 260.)),
        ..seen()
    };
    assert_eq!(
        users.seen(seen_placed, placed),
        WindowPlace {
            width: Some(900.),
            height: Some(600.),
            state: WindowState::Windowed,
            position: Some((120., 80.)),
        }
    );
    // Both: nothing about the window is the user's in this run.
    let both = Fixed {
        size: Some((640, 400)),
        position: Some((0, 260)),
    };
    assert_eq!(users.seen(seen(), both), users);
}

#[test]
fn a_run_with_the_switches_of_a_test_leaves_the_users_window_in_the_file_as_it_was() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layout.json");
    kept().save(&path).unwrap();
    let (users, _) = Kept::load(&path);
    let fixed = Fixed {
        size: Some((640, 400)),
        position: Some((0, 260)),
    };

    // The run opens its window as the test says ...
    let opening = users.window.opening(fixed, &one_screen(), true);
    assert_eq!(
        opening,
        Opening {
            width: 640.,
            height: 400.,
            state: WindowState::Windowed,
            position: Some((0., 260.)),
        }
    );
    // ... sees it like that, and writes what it keeps.
    let as_opened = Seen {
        shown: true,
        state: opening.state,
        width: opening.width,
        height: opening.height,
        position: opening.position,
    };
    let after = Kept {
        window: users.window.seen(as_opened, fixed),
        ..users
    };
    after.save(&path).unwrap();

    assert_eq!(Kept::load(&path), (kept(), None));
}
