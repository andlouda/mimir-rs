//! The agent panel in the file.

use super::*;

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
