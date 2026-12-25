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

#[path = "layout/opening.rs"]
mod opening;
#[path = "layout/panel_in_the_file.rs"]
mod panel_in_the_file;
#[path = "layout/place_of_the_window.rs"]
mod place_of_the_window;
#[path = "layout/remembering.rs"]
mod remembering;
#[path = "layout/saved_file.rs"]
mod saved_file;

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
