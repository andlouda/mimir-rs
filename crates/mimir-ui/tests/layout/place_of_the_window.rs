//! The place of the window in the file.

use super::*;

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
