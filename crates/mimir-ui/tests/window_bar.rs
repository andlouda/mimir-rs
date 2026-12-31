//! Who draws the bar of the window (`docs/SPEC.md`, "Fensterleiste und Tabs
//! der Agenten"): what the setting asks the window system for, where the
//! window has to paint its ground, why the bar is whose it is, and what a
//! window that draws its own bar offers at its edges and at the end of the
//! strip. Everything here is decided without a window; the window itself is
//! in `workspace_agent_tabs.rs`.

use gpui::{Decorations, ResizeEdge, Tiling, WindowControls, WindowDecorations};
use mimir_ui::startup::Settings;
use mimir_ui::window_bar::{
    ground_needed, holds, wanted, Control, Frame, Holds, WindowBar, WindowSystem,
};
use serde_json::json;

const SYSTEMS: [WindowSystem; 3] = [
    WindowSystem::Wayland,
    WindowSystem::X11,
    WindowSystem::Other,
];

fn own(tiling: Tiling) -> Decorations {
    Decorations::Client { tiling }
}

fn every_control() -> WindowControls {
    WindowControls {
        fullscreen: true,
        maximize: true,
        minimize: true,
        window_menu: true,
    }
}

fn floating() -> Frame {
    Frame::Own {
        tiling: Tiling::default(),
        maximized: false,
        fullscreen: false,
        controls: every_control(),
    }
}

/// Fails if the default asks for Mimir's own bar on Wayland while the window
/// is drawn in software: there the window would paint its whole ground at
/// every key press, which is what Probe 8 took out.
#[test]
fn auto_asks_for_mimirs_bar_everywhere_but_on_wayland_in_software() {
    assert_eq!(WindowBar::default(), WindowBar::Auto);
    for system in SYSTEMS {
        for software in [false, true] {
            let asked = wanted(WindowBar::Auto, system, software);
            let expected = if system == WindowSystem::Wayland && software {
                WindowDecorations::Server
            } else {
                WindowDecorations::Client
            };
            assert_eq!(asked, expected, "{system:?}, software {software}");
        }
    }
}

/// Fails if an explicit choice is bent by what draws the window: the user
/// who chose Mimir's bar gets it asked for on Wayland in software too.
#[test]
fn an_explicit_choice_is_asked_for_whatever_draws_the_window() {
    for system in SYSTEMS {
        for software in [false, true] {
            assert_eq!(
                wanted(WindowBar::Mimir, system, software),
                WindowDecorations::Client
            );
            assert_eq!(
                wanted(WindowBar::System, system, software),
                WindowDecorations::Server
            );
        }
    }
}

/// Fails if a Wayland window that draws its own bar is left without a
/// ground (the desktop would show through every pane), or if a window
/// under the system's bar, or on X11, paints one it does not need.
#[test]
fn the_ground_is_painted_exactly_where_the_window_would_be_see_through() {
    let client = own(Tiling::default());
    assert!(ground_needed(WindowSystem::Wayland, client));
    assert!(ground_needed(WindowSystem::Wayland, own(Tiling::tiled())));
    assert!(!ground_needed(WindowSystem::Wayland, Decorations::Server));
    assert!(!ground_needed(WindowSystem::X11, client));
    assert!(!ground_needed(WindowSystem::Other, client));
}

/// Fails if the page Settings would give a wrong reason for whose the bar
/// is: each of the five has its own.
#[test]
fn what_holds_says_why_the_bar_is_whose_it_is() {
    let client = own(Tiling::default());
    let server = Decorations::Server;
    let wayland = WindowSystem::Wayland;
    assert_eq!(holds(WindowBar::Auto, wayland, false, client), Holds::Own);
    assert_eq!(holds(WindowBar::Mimir, wayland, true, client), Holds::Own);
    // Nothing chosen, drawn in software on Wayland: the system's, for speed.
    assert_eq!(
        holds(WindowBar::Auto, wayland, true, server),
        Holds::SystemForSpeed
    );
    assert_eq!(
        holds(WindowBar::System, wayland, false, server),
        Holds::SystemChosen
    );
    // Asked for Mimir's and answered with the system's: X11 without a
    // compositing manager, a compositor that knows only its own bars.
    assert_eq!(
        holds(WindowBar::Auto, WindowSystem::X11, true, server),
        Holds::SystemInsists
    );
    assert_eq!(
        holds(WindowBar::Mimir, wayland, true, server),
        Holds::SystemInsists
    );
    // Asked for the system's where the system draws none (GNOME).
    assert_eq!(
        holds(WindowBar::System, wayland, false, client),
        Holds::OwnForWantOfOne
    );
    assert_eq!(
        holds(WindowBar::Auto, wayland, true, client),
        Holds::OwnForWantOfOne
    );
}

/// Fails if a window under the system's bar gets grips or controls of
/// Mimir's (both would be there twice), if a floating window lacks an edge
/// or a corner, or if a held edge can be dragged.
#[test]
fn a_window_that_floats_has_every_grip_and_a_held_edge_has_none() {
    assert!(Frame::Systems.grips().is_empty());
    assert!(Frame::Systems.controls().is_empty());
    assert!(!Frame::Systems.is_own());

    assert_eq!(floating().grips().len(), 8);

    let left_half = Frame::Own {
        tiling: Tiling {
            top: true,
            left: true,
            bottom: true,
            right: false,
        },
        maximized: false,
        fullscreen: false,
        controls: every_control(),
    };
    // Only its free edge; no corner, for each corner touches a held edge.
    assert_eq!(left_half.grips(), [ResizeEdge::Right]);

    for (maximized, fullscreen) in [(true, false), (false, true)] {
        let held = Frame::Own {
            tiling: Tiling::tiled(),
            maximized,
            fullscreen,
            controls: every_control(),
        };
        assert!(held.grips().is_empty(), "{held:?}");
    }
}

/// Fails if a control stands there that the window system does not offer,
/// if close is ever missing, or if a maximised or full-screen window shows
/// "maximise" in the place of the way back.
#[test]
fn the_controls_follow_what_the_window_system_offers() {
    assert_eq!(
        floating().controls(),
        [Control::Minimise, Control::Maximise, Control::Close]
    );
    let bare = Frame::Own {
        tiling: Tiling::default(),
        maximized: false,
        fullscreen: false,
        controls: WindowControls {
            fullscreen: false,
            maximize: false,
            minimize: false,
            window_menu: false,
        },
    };
    assert_eq!(bare.controls(), [Control::Close]);
    assert!(!bare.zooms(), "no double click maximises what cannot be");
    assert!(!bare.has_menu());

    let maximized = Frame::Own {
        tiling: Tiling::tiled(),
        maximized: true,
        fullscreen: false,
        controls: every_control(),
    };
    assert_eq!(
        maximized.controls(),
        [Control::Minimise, Control::Restore, Control::Close]
    );
    assert!(maximized.zooms(), "a double click brings it back");

    let fullscreen = Frame::Own {
        tiling: Tiling::tiled(),
        maximized: false,
        fullscreen: true,
        controls: every_control(),
    };
    assert_eq!(
        fullscreen.controls(),
        [Control::Minimise, Control::LeaveFullscreen, Control::Close]
    );
    assert!(!fullscreen.zooms());
}

/// Fails if two controls share a name for tests or a sign that says two
/// things, or if close uses the cross of a failure.
#[test]
fn every_control_has_its_own_name_and_close_is_not_the_mark_of_a_failure() {
    let all = [
        Control::Minimise,
        Control::Maximise,
        Control::Restore,
        Control::LeaveFullscreen,
        Control::Close,
    ];
    let mut names: Vec<&str> = all.iter().map(|control| control.selector()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), all.len());
    assert_ne!(
        Control::Close.sign(),
        mimir_ui::theme::AgentState::Failed.mark()
    );
    assert_ne!(Control::Maximise.sign(), Control::Restore.sign());
}

/// Fails if the setting is read under another key or with other words than
/// `docs/SPEC.md` names, or if a word nobody knows passes as a choice.
#[test]
fn the_setting_is_written_window_bar_with_one_of_three_words() {
    for choice in WindowBar::ALL {
        let read: Settings =
            serde_json::from_value(json!({ "window_bar": choice.word() })).expect("a choice");
        assert_eq!(read.window_bar, choice);
    }
    let words: Vec<&str> = WindowBar::ALL.iter().map(|choice| choice.word()).collect();
    assert_eq!(words, ["auto", "mimir", "system"]);
    assert_eq!(Settings::default().window_bar, WindowBar::Auto);
    assert!(serde_json::from_value::<Settings>(json!({ "window_bar": "none" })).is_err());
}

/// Fails if GPUI's name of the window system is read wrongly: on Wayland
/// the ground would not be painted.
#[test]
fn the_window_system_is_known_by_the_name_gpui_gives_it() {
    assert_eq!(WindowSystem::named("Wayland"), WindowSystem::Wayland);
    assert_eq!(WindowSystem::named("X11"), WindowSystem::X11);
    assert_eq!(WindowSystem::named(""), WindowSystem::Other);
    assert_eq!(WindowSystem::named("Headless"), WindowSystem::Other);
}
