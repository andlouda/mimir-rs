//! Who draws the bar of the window, and what Mimir asks of the window when
//! it draws the bar itself (`docs/SPEC.md`, "Fensterleiste und Tabs der
//! Agenten").
//!
//! The bar of a window is the operating system's by default: its name in
//! the middle, three controls at the end. Where the window system lets a
//! program draw it, Mimir takes its room for the strip of the agents
//! (`crate::agent_tabs`) and has to do what the system's bar did: move the
//! window, resize it, minimise, maximise and close it, and show its title
//! where the title says more than the name of the program.
//!
//! Nothing here draws. This module decides and names:
//!
//! - [`WindowBar`] is the user's setting, [`wanted`] what the window system
//!   is asked for because of it, and [`holds`] why what holds is not what
//!   was chosen, where it is not.
//! - [`Frame`] is what the window system answered, read from the window at
//!   every picture: the system draws the bar, or Mimir does, and then which
//!   edges of the window are held (maximised, tiled, full screen).
//! - [`WindowActs`] is the handful of things the strip asks of the window.
//!   The program asks the window itself ([`OfTheWindow`]); a test puts a
//!   recorder in its place, because the window of GPUI's tests panics on
//!   most of them.
//!
//! # Why the ground of the window is painted on Wayland
//!
//! `gpui_platform_linux` 0.3.0 makes the surface of a Wayland window that
//! draws its own bar a see-through one (`wayland/window.rs`,
//! `is_transparent`), for the shadows and round corners other programs
//! draw there, and the renderer clears every picture to "nothing". Mimir
//! drawn in software paints no ground under its panes, its sidebar and its
//! pages, because a cleared window was black (`theme`, "Large areas are not
//! painted twice"). With its own bar the same window would show the
//! desktop through every pane. So where [`ground_needed`] says so the
//! window paints its whole ground, and [`wanted`] does not ask for Mimir's
//! bar by itself where that painting is what Probe 8 took out to make
//! typing fast: on Wayland, drawn in software.

use std::rc::Rc;

use gpui::{
    App, Decorations, Pixels, Point, ResizeEdge, Tiling, Window, WindowControls, WindowDecorations,
};
use serde::Deserialize;

/// Who draws the bar of the window, as the user set it: the value of the
/// setting `window_bar`, written `"auto"`, `"mimir"` or `"system"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowBar {
    /// Mimir, wherever that costs nothing: see [`wanted`].
    #[default]
    Auto,
    /// Mimir, wherever the window system allows it.
    Mimir,
    /// The window system, wherever it draws one.
    System,
}

impl WindowBar {
    /// Every choice, in the order the page lists them.
    pub const ALL: [WindowBar; 3] = [WindowBar::Auto, WindowBar::Mimir, WindowBar::System];

    /// The choice as the entry of the setting writes it.
    pub const fn word(self) -> &'static str {
        match self {
            WindowBar::Auto => "auto",
            WindowBar::Mimir => "mimir",
            WindowBar::System => "system",
        }
    }
}

/// The window system the program runs under, as far as it matters here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WindowSystem {
    Wayland,
    X11,
    /// Neither, or not known: a test, a machine without a display.
    #[default]
    Other,
}

impl WindowSystem {
    /// The window system GPUI names so (`App::compositor_name`).
    pub fn named(compositor: &str) -> Self {
        match compositor {
            "Wayland" => WindowSystem::Wayland,
            "X11" => WindowSystem::X11,
            _ => WindowSystem::Other,
        }
    }
}

/// What the program tells the window of itself, once, before its first
/// picture (`Workspace::frame_window`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Framing {
    /// The title of the window, where it says more than the name of the
    /// program: the name of an instance beside the user's own, the word
    /// for a run a test drives (`docs/SPEC.md`, "Instanzen", "Testmodus").
    /// The system's bar shows it, where there is one to be seen; the corner
    /// of the strip says it on hover, whole (`crate::corner`).
    pub title: Option<String>,
    /// The name of the instance, for another one than the user's own. The
    /// corner of the strip shows it at all times, whoever draws the bar of
    /// the window: a compositor can hide the system's bar without Mimir
    /// hearing of it.
    pub instance: Option<String>,
    /// A test drives this run. The corner shows that at all times too.
    pub test_mode: bool,
    /// Who draws the bar, as the setting says.
    pub choice: WindowBar,
    pub system: WindowSystem,
    /// Whether the window is drawn by the processor.
    pub software: bool,
}

/// What the window system is asked for: Mimir's bar
/// ([`WindowDecorations::Client`]) or its own. It may answer otherwise;
/// [`Frame::of`] reads what holds.
///
/// `software`: the window is drawn by the processor. With [`WindowBar::Auto`]
/// Mimir's bar is asked for everywhere but on Wayland in software: there it
/// would have the whole ground of the window painted at every key press
/// (see the head of this module), and the speed of typing was measured
/// without that.
pub fn wanted(choice: WindowBar, system: WindowSystem, software: bool) -> WindowDecorations {
    match choice {
        WindowBar::Mimir => WindowDecorations::Client,
        WindowBar::System => WindowDecorations::Server,
        WindowBar::Auto if system == WindowSystem::Wayland && software => WindowDecorations::Server,
        WindowBar::Auto => WindowDecorations::Client,
    }
}

/// Whether the window has to paint its whole ground: on Wayland while it
/// draws its own bar, where everything it leaves unpainted would show what
/// lies behind the window. Whatever was chosen: a compositor without bars
/// of its own (GNOME) gives no choice.
pub fn ground_needed(system: WindowSystem, decorations: Decorations) -> bool {
    system == WindowSystem::Wayland && matches!(decorations, Decorations::Client { .. })
}

/// Why the bar of the window is whose it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Holds {
    /// Mimir draws it, as it asked.
    Own,
    /// The system draws it, as the user chose.
    SystemChosen,
    /// The system draws it: nothing was chosen, and on Wayland in software
    /// Mimir does not ask for its own.
    SystemForSpeed,
    /// The system draws it although Mimir asked for its own: it insists.
    SystemInsists,
    /// Mimir draws it although the system's was asked for: this system
    /// draws none.
    OwnForWantOfOne,
}

/// Why the bar is whose it is: what was asked for against what the window
/// system answered.
pub fn holds(
    choice: WindowBar,
    system: WindowSystem,
    software: bool,
    decorations: Decorations,
) -> Holds {
    let own = matches!(decorations, Decorations::Client { .. });
    match (wanted(choice, system, software), own) {
        (WindowDecorations::Client, true) => Holds::Own,
        (WindowDecorations::Client, false) => Holds::SystemInsists,
        (WindowDecorations::Server, true) => Holds::OwnForWantOfOne,
        (WindowDecorations::Server, false) if choice == WindowBar::Auto => Holds::SystemForSpeed,
        (WindowDecorations::Server, false) => Holds::SystemChosen,
    }
}

/// How the window is framed right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frame {
    /// The window system draws the bar of the window, or the window has
    /// none to draw (a test, a display without a window manager).
    Systems,
    /// Mimir draws it.
    Own {
        /// The edges of the window that are held: by the edge of the
        /// screen, by another window, or all of them.
        tiling: Tiling,
        maximized: bool,
        fullscreen: bool,
        /// What the window system says it can do with a window.
        controls: WindowControls,
    },
}

impl Frame {
    /// The frame of this window, as the window system has it now.
    pub fn of(window: &Window) -> Self {
        match window.window_decorations() {
            Decorations::Server => Frame::Systems,
            Decorations::Client { tiling } => Frame::Own {
                tiling,
                maximized: window.is_maximized(),
                fullscreen: window.is_fullscreen(),
                controls: window.window_controls(),
            },
        }
    }

    /// Whether Mimir draws the bar.
    pub const fn is_own(self) -> bool {
        matches!(self, Frame::Own { .. })
    }

    /// The controls at the end of the strip, in their order: none under the
    /// system's bar; else minimise and maximise where the window system
    /// offers them, and close. A window that is maximised or fills the
    /// screen shows the way back in the place of maximise.
    pub fn controls(self) -> Vec<Control> {
        let Frame::Own {
            maximized,
            fullscreen,
            controls,
            ..
        } = self
        else {
            return Vec::new();
        };
        let mut shown = Vec::with_capacity(3);
        if controls.minimize {
            shown.push(Control::Minimise);
        }
        if fullscreen {
            shown.push(Control::LeaveFullscreen);
        } else if controls.maximize {
            shown.push(if maximized {
                Control::Restore
            } else {
                Control::Maximise
            });
        }
        shown.push(Control::Close);
        shown
    }

    /// The edges and corners of the window that take the pointer to resize
    /// it: all eight of a window that floats, none of one that is
    /// maximised or fills the screen, and of a tiled one those no edge of
    /// which is held.
    pub fn grips(self) -> Vec<ResizeEdge> {
        let Frame::Own {
            tiling,
            maximized,
            fullscreen,
            ..
        } = self
        else {
            return Vec::new();
        };
        if maximized || fullscreen {
            return Vec::new();
        }
        let free = [
            (ResizeEdge::Top, !tiling.top),
            (ResizeEdge::Bottom, !tiling.bottom),
            (ResizeEdge::Left, !tiling.left),
            (ResizeEdge::Right, !tiling.right),
            (ResizeEdge::TopLeft, !tiling.top && !tiling.left),
            (ResizeEdge::TopRight, !tiling.top && !tiling.right),
            (ResizeEdge::BottomLeft, !tiling.bottom && !tiling.left),
            (ResizeEdge::BottomRight, !tiling.bottom && !tiling.right),
        ];
        free.into_iter()
            .filter_map(|(edge, free)| free.then_some(edge))
            .collect()
    }

    /// Whether the window has a zoom to toggle: the double click on the
    /// strip maximises a window and brings a maximised one back, where the
    /// window system offers that.
    pub fn zooms(self) -> bool {
        matches!(
            self,
            Frame::Own {
                controls,
                fullscreen: false,
                ..
            } if controls.maximize
        )
    }

    /// Whether the window system has a menu of the window to show.
    pub fn has_menu(self) -> bool {
        matches!(self, Frame::Own { controls, .. } if controls.window_menu)
    }
}

/// A control of the window at the end of the strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Control {
    Minimise,
    Maximise,
    /// Back from maximised.
    Restore,
    /// Back from the full screen.
    LeaveFullscreen,
    Close,
}

impl Control {
    /// The sign of the control, a glyph of the terminal's typeface: a
    /// stroke on the ground line (the mark of a minimised pane), a square,
    /// a square with one inside it for the way back, and the sign that
    /// closes a pane. Never the cross of a failure.
    pub const fn sign(self) -> &'static str {
        match self {
            Control::Minimise => "\u{2581}",
            Control::Maximise => "\u{25a1}",
            Control::Restore | Control::LeaveFullscreen => "\u{25a3}",
            Control::Close => "\u{d7}",
        }
    }

    /// The name of the control for tests.
    pub const fn selector(self) -> &'static str {
        match self {
            Control::Minimise => "window-minimise",
            Control::Maximise => "window-maximise",
            Control::Restore => "window-restore",
            Control::LeaveFullscreen => "window-leave-fullscreen",
            Control::Close => "window-close",
        }
    }
}

/// What the pointer does to the window on the strip and at the edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Gesture {
    /// Held and moved on the strip: the window follows.
    Move,
    /// Held at an edge or a corner.
    Resize,
    /// The right button on the strip: the window system's menu.
    Menu,
    /// A double click on the strip: maximise, or back.
    Zoom,
}

/// What the strip asks of the window. The window system does all of it;
/// Mimir only says when.
pub trait WindowActs {
    fn minimise(&self, window: &mut Window);
    /// Maximises the window, or brings a maximised one back.
    fn zoom(&self, window: &mut Window);
    fn leave_fullscreen(&self, window: &mut Window);
    /// Lets the window follow the pointer, which holds a button.
    fn start_move(&self, window: &mut Window);
    /// Lets this edge follow the pointer, which holds a button.
    fn start_resize(&self, edge: ResizeEdge, window: &mut Window);
    /// Shows the window system's menu of the window at this place.
    fn show_menu(&self, at: Point<Pixels>, window: &mut Window);
}

/// The window itself, asked through GPUI.
#[derive(Debug, Clone, Copy, Default)]
pub struct OfTheWindow;

impl WindowActs for OfTheWindow {
    fn minimise(&self, window: &mut Window) {
        window.minimize_window();
    }

    fn zoom(&self, window: &mut Window) {
        window.zoom_window();
    }

    fn leave_fullscreen(&self, window: &mut Window) {
        if window.is_fullscreen() {
            window.toggle_fullscreen();
        }
    }

    fn start_move(&self, window: &mut Window) {
        window.start_window_move();
    }

    fn start_resize(&self, edge: ResizeEdge, window: &mut Window) {
        window.start_window_resize(edge);
    }

    fn show_menu(&self, at: Point<Pixels>, window: &mut Window) {
        window.show_window_menu(at);
    }
}

/// What is asked before the window closes: `true` lets it close. The
/// program hands the same one to GPUI for the window system's own close
/// (`Window::on_window_should_close`) and to the workspace for the control
/// of the strip, so that both ways out are one.
pub type CloseAsk = Rc<dyn Fn(&mut Window, &mut App) -> bool>;

/// Makes a [`CloseAsk`] of what the program does before its window closes.
pub fn close_ask(ask: impl Fn(&mut Window, &mut App) -> bool + 'static) -> CloseAsk {
    Rc::new(ask)
}

/// Closes the window as the window system's own control does: asks what
/// the program asks then, and on its yes removes the window. The program
/// ends from there as it does when the system closes the window
/// (`App::on_window_closed`).
///
/// Call it where no view of the window is being updated (`Window::defer`):
/// what is asked may read them.
pub fn close(ask: Option<&CloseAsk>, window: &mut Window, cx: &mut App) {
    if ask.is_none_or(|ask| ask(window, cx)) {
        window.remove_window();
    }
}

/// How wide the room is in which the pointer takes hold of an edge of the
/// window, inside the window; a corner is twice that along both edges.
/// Pixels, whatever the text size: an edge is an edge.
pub const GRIP: f32 = 4.;
