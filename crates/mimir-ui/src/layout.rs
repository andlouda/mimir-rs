//! The arrangement of the window as it is kept between runs: where the
//! panes stand, which are minimised, how wide the sidebar is. And the
//! window itself: how large it is, whether it fills the display, and where
//! it stands. And the agent panel: whether it is shown, and how wide the
//! user made it.
//!
//! This is the geometry of one device and nothing else. It is kept apart
//! from the list of sessions, which may travel between devices one day; a
//! pane is named here by its session. Nothing secret belongs in this file.
//!
//! The three parts of the file do not depend on each other. A run that
//! keeps no sessions keeps no arrangement and keeps the place of its window
//! and its agent panel all the same. Nonsense in the part about the window
//! or in the one about the panel is dropped piece by piece and never costs
//! another part, and an arrangement that cannot be read costs neither the
//! place of the window nor the panel.
//!
//! Since 21 December 2026 this file, `layout.json`, is no longer where a
//! run keeps things: the list of sessions is entries in the store and the
//! geometry has a file of its own ([`crate::session_list`]). [`Kept`] is
//! still how the window and `main` speak of what is kept, with panes named
//! by their sessions; [`Kept::load`] reads a `layout.json` of before for
//! its one-time takeover, and [`Kept::save`] writes one only in a run whose
//! takeover failed, so that nothing is lost until the next start tries
//! again.

use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::split::Node;

/// The version of the file this program writes and reads.
pub const VERSION: u32 = 1;
/// More than any arrangement needs; a larger file is not read.
pub(crate) const MAX_BYTES: u64 = 1 << 20;
/// The key under which the file has the place of the window. A file
/// written before the window was remembered has no such key.
pub(crate) const WINDOW: &str = "window";
/// The key under which the file has what is remembered of the agent panel.
/// A file written before the panel was remembered has no such key.
pub(crate) const PANEL: &str = "agent_panel";

/// How wide and how high the window opens when nothing is remembered.
pub const DEFAULT_WINDOW: (f32, f32) = (1000., 650.);
/// The smallest window that is still of use. One remembered smaller (a
/// damaged file, a narrow tile of a tiling window manager) opens this
/// large.
pub const MIN_WINDOW: (f32, f32) = (320., 240.);
/// No side of a window is longer than this. A longer one is not a large
/// window but a damaged file, and is not used at all.
const LONGEST_SIDE: f64 = 16_384.;
/// No window is further from the origin than this, in any direction: the
/// furthest place X11 can name, and X11 is the one system that takes a
/// place from a program.
const FURTHEST_PLACE: f64 = 32_767.;
/// How much of a window's upper edge a display has to show, sideways and
/// downwards, for the window to be seen there and taken hold of.
const HOLD: f32 = 100.;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub version: u32,
    /// The panes where they stand, each named by its session. A minimised
    /// pane stands where it comes back to.
    pub tree: Option<Node<String>>,
    /// The sessions whose panes are minimised, the one minimised last at
    /// the end.
    pub minimized: Vec<String>,
    /// The sessions whose panes are isolated: no AI client is told about
    /// them. A file written before there was isolation has none.
    #[serde(default)]
    pub isolated: Vec<String>,
    pub sidebar_width: f32,
    pub sidebar_shown: bool,
    /// Where the shell of each session of this machine works, as far as
    /// it is known: session name to path. Kept in the list of open
    /// sessions (`crate::session_list`), never in the `layout.json` of
    /// before, which has none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub directories: BTreeMap<String, String>,
}

/// Why the arrangement in a layout file was not used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{}: {reason}", path.display())]
pub struct LayoutError {
    pub path: PathBuf,
    pub reason: String,
}

/// How a window takes its room on the display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WindowState {
    /// With a size and a place of its own.
    #[default]
    Windowed,
    Maximized,
    Fullscreen,
}

impl WindowState {
    /// What the state is called in the file.
    fn name(self) -> &'static str {
        match self {
            Self::Windowed => "windowed",
            Self::Maximized => "maximized",
            Self::Fullscreen => "fullscreen",
        }
    }

    fn named(name: &str) -> Option<Self> {
        [Self::Windowed, Self::Maximized, Self::Fullscreen]
            .into_iter()
            .find(|state| state.name() == name)
    }
}

/// The size and the place of the window as they are remembered. Every part
/// stands for itself: what is not known is `None`, and the window then
/// opens in that respect as at the first start.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WindowPlace {
    /// How wide the window is while it is neither maximised nor
    /// fullscreen: the width it comes back to.
    pub width: Option<f32>,
    /// How high it is then.
    pub height: Option<f32>,
    pub state: WindowState,
    /// Where its upper left corner is then, if the window system said so.
    /// X11 does; under Wayland a program neither learns nor says where its
    /// window is.
    pub position: Option<(f32, f32)>,
}

/// A display as the window system describes it: where it lies among the
/// displays and how large it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Screen {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// What a test fixes about the window with `--test-size` and
/// `--test-position`. It wins over what is remembered and is never
/// remembered itself: it is not the user's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Fixed {
    pub size: Option<(u32, u32)>,
    pub position: Option<(u32, u32)>,
}

/// What a window says about itself at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seen {
    /// Whether the window is shown at all. One that is put away says
    /// nothing that can be relied on.
    pub shown: bool,
    pub state: WindowState,
    pub width: f32,
    pub height: f32,
    /// Where its upper left corner is, if the window system says so.
    pub position: Option<(f32, f32)>,
}

/// How the window opens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Opening {
    /// The size of the window while it is neither maximised nor
    /// fullscreen.
    pub width: f32,
    pub height: f32,
    pub state: WindowState,
    /// Where the upper left corner goes. `None` leaves the place to the
    /// window system.
    pub position: Option<(f32, f32)>,
}

/// A width or a height, if it is one a window can have: at least a pixel
/// and no longer than the longest side. Not finite is neither.
fn side(number: f64) -> Option<f32> {
    (1.0..=LONGEST_SIDE)
        .contains(&number)
        .then_some(number as f32)
}

/// A place along one axis, if it is one a window can be at. A place left
/// of the origin or above it is one: a window may hang over an edge.
fn coordinate(number: f64) -> Option<f32> {
    (-FURTHEST_PLACE..=FURTHEST_PLACE)
        .contains(&number)
        .then_some(number as f32)
}

/// A place, if both of its numbers are places. Half a place is none.
fn place((x, y): (f32, f32)) -> Option<(f32, f32)> {
    coordinate(x.into()).zip(coordinate(y.into()))
}

/// One side of the window as it opens: the remembered one if a window can
/// have it, else the one of the first start; no shorter than a window of
/// use, and no longer than the longest display, which has the last word.
fn fit(remembered: Option<f32>, first: f32, least: f32, most: Option<f32>) -> f32 {
    let wanted = remembered
        .and_then(|remembered| side(remembered.into()))
        .unwrap_or(first)
        .max(least);
    most.map_or(wanted, |most| wanted.min(most))
}

/// The width of the widest display and the height of the highest. `None`
/// if no display is known.
fn largest(screens: &[Screen]) -> Option<(f32, f32)> {
    screens
        .iter()
        .filter(|screen| screen.sound())
        .map(|screen| (screen.width, screen.height))
        .reduce(|most, next| (most.0.max(next.0), most.1.max(next.1)))
}

impl Screen {
    /// Whether this is something a display can be. One that says nonsense
    /// about itself is treated as not there.
    fn sound(&self) -> bool {
        let finite = [self.x, self.y, self.width, self.height]
            .iter()
            .all(|number| number.is_finite());
        finite && self.width > 0. && self.height > 0.
    }

    /// Whether a window this wide with its upper left corner at this place
    /// has enough of its upper edge on this display to be seen and taken
    /// hold of. A window may hang over the sides and the lower edge; one
    /// whose upper edge is above the display or hardly on it is lost.
    fn shows(&self, x: f32, y: f32, width: f32) -> bool {
        let sideways = (x + width).min(self.x + self.width) - x.max(self.x);
        sideways >= HOLD.min(width) && y >= self.y && y + HOLD <= self.y + self.height
    }
}

impl WindowPlace {
    /// How the window opens, given what is remembered, what a test fixed,
    /// the displays the window system knows, and whether that system takes
    /// a position from a program at all.
    ///
    /// What is remembered is checked before it is used, whatever file it
    /// came from. A number no window can have is dropped for itself. A
    /// size out of range is brought into range: no smaller than a window
    /// of use, no larger than the largest display. A position is used only
    /// where the system takes one and only if a display shows the window
    /// there; a display that is gone shows nothing. What a test fixed is
    /// taken as the test said it.
    pub fn opening(&self, fixed: Fixed, screens: &[Screen], takes_position: bool) -> Opening {
        let (width, height, state) = match fixed.size {
            // A window of a fixed size is not maximised, or it would not
            // have that size.
            Some((width, height)) => (width as f32, height as f32, WindowState::Windowed),
            None => {
                // Which display the window comes to is the choice of the
                // window system: none is wider or higher than this.
                let most = largest(screens);
                (
                    fit(
                        self.width,
                        DEFAULT_WINDOW.0,
                        MIN_WINDOW.0,
                        most.map(|most| most.0),
                    ),
                    fit(
                        self.height,
                        DEFAULT_WINDOW.1,
                        MIN_WINDOW.1,
                        most.map(|most| most.1),
                    ),
                    self.state,
                )
            }
        };
        let position = match fixed.position {
            Some((x, y)) => Some((x as f32, y as f32)),
            None => self
                .position
                .filter(|_| takes_position)
                .and_then(place)
                .filter(|&(x, y)| {
                    screens
                        .iter()
                        .any(|screen| screen.sound() && screen.shows(x, y, width))
                }),
        };
        Opening {
            width,
            height,
            state,
            position,
        }
    }

    /// What is remembered once the window has been seen like this. `self`
    /// is what was remembered until now.
    ///
    /// A maximised or fullscreen window is as large as its display: its
    /// size and its position stay the ones it comes back to. A window that
    /// is not shown changes nothing. What a test fixed is not the user's
    /// and changes nothing either: with a fixed size neither the size nor
    /// the state is taken from the window, with a fixed position not the
    /// position. What the window says is checked like what a file says.
    pub fn seen(&self, now: Seen, fixed: Fixed) -> Self {
        let mut remembered = *self;
        if !now.shown {
            return remembered;
        }
        let windowed = now.state == WindowState::Windowed;
        if fixed.size.is_none() {
            remembered.state = now.state;
            if windowed {
                remembered.width = side(now.width.into()).or(remembered.width);
                remembered.height = side(now.height.into()).or(remembered.height);
            }
        }
        if fixed.position.is_none() && windowed {
            // Where the window system does not say where the window is,
            // nobody knows: a place from an earlier run is not the place
            // of this window.
            remembered.position = now.position.and_then(place);
        }
        remembered
    }

    /// What a part of a file says about the window, as far as a window
    /// can be like that. Whatever else stands there is dropped, each piece
    /// for itself; this never fails.
    pub(crate) fn from_value(part: &Value) -> Self {
        let number = |name: &str| part.get(name).and_then(Value::as_f64);
        Self {
            width: number("width").and_then(side),
            height: number("height").and_then(side),
            state: part
                .get("state")
                .and_then(Value::as_str)
                .and_then(WindowState::named)
                .unwrap_or_default(),
            position: number("x")
                .and_then(coordinate)
                .zip(number("y").and_then(coordinate)),
        }
    }

    /// The part of the file about the window. `None` if nothing is known:
    /// then the file says nothing about the window, as a file of an older
    /// Mimir does.
    pub(crate) fn to_value(self) -> Option<Value> {
        if self == Self::default() {
            return None;
        }
        let mut part = serde_json::Map::new();
        if let Some(width) = self.width {
            part.insert("width".to_owned(), Value::from(width));
        }
        if let Some(height) = self.height {
            part.insert("height".to_owned(), Value::from(height));
        }
        part.insert("state".to_owned(), Value::from(self.state.name()));
        if let Some((x, y)) = self.position {
            part.insert("x".to_owned(), Value::from(x));
            part.insert("y".to_owned(), Value::from(y));
        }
        Some(Value::Object(part))
    }
}

/// The agent panel as it is remembered: whether it is shown at the right of
/// the panes, and how wide the user made it. Each part stands for itself;
/// with nothing known the panel is put away and has its usual width, as at
/// the first start.
///
/// The width is kept as the user chose it. Whoever shows the panel holds it
/// to the window that is there then, which may be a smaller one than the
/// window the width was chosen in.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PanelPlace {
    /// Whether the panel is shown at the right of the panes.
    pub shown: bool,
    /// How wide the user made it. `None` if they never dragged its edge.
    pub width: Option<f32>,
}

impl PanelPlace {
    /// What a part of a file says about the panel, as far as a panel can
    /// be like that. Whatever else stands there is dropped, each piece for
    /// itself; this never fails. Only a plain yes shows the panel.
    pub(crate) fn from_value(part: &Value) -> Self {
        Self {
            shown: part
                .get("shown")
                .and_then(Value::as_bool)
                .unwrap_or_default(),
            width: part.get("width").and_then(Value::as_f64).and_then(side),
        }
    }

    /// The part of the file about the panel. `None` if nothing is known:
    /// then the file says nothing about the panel, as a file of an older
    /// Mimir does. A width that is none is not written, wherever it came
    /// from.
    pub(crate) fn to_value(self) -> Option<Value> {
        let width = self.width.and_then(|width| side(width.into()));
        if !self.shown && width.is_none() {
            return None;
        }
        let mut part = serde_json::Map::new();
        part.insert("shown".to_owned(), Value::from(self.shown));
        if let Some(width) = width {
            part.insert("width".to_owned(), Value::from(width));
        }
        Some(Value::Object(part))
    }
}

/// What the layout file holds.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Kept {
    /// The arrangement of the panes. `None` if the file has none: a run
    /// that keeps no sessions writes none, and leaves the one it found in
    /// the file as it is.
    pub layout: Option<Layout>,
    /// The size and the place of the window, as far as they are known.
    pub window: WindowPlace,
    /// Whether the agent panel is shown, and how wide the user made it.
    pub panel: PanelPlace,
}

/// The entries of the file, if it is one of this version: `None` if there
/// is no file or it is of another version. The error says why the file
/// could not be read.
fn read(path: &Path) -> Result<Option<serde_json::Map<String, Value>>, String> {
    let size = match std::fs::metadata(path) {
        Ok(file) => file.len(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    if size > MAX_BYTES {
        return Err(format!("{size} bytes are too many for a layout"));
    }
    let content = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let value: Value = serde_json::from_str(&content).map_err(|error| error.to_string())?;
    // A file of another version is not guessed at, in neither of its parts.
    if value.get("version").and_then(Value::as_u64) != Some(VERSION.into()) {
        return Ok(None);
    }
    match value {
        Value::Object(entries) => Ok(Some(entries)),
        // Only an object has a version.
        _ => Ok(None),
    }
}

impl Kept {
    /// Reads what the last run left. Without a file, or with one of
    /// another version, that is nothing: the window starts as if for the
    /// first time.
    ///
    /// The error says why the arrangement in the file was not used. The
    /// place of the window and the agent panel are read all the same where
    /// the file can be read at all, and what is wrong in them is never an
    /// error.
    pub fn load(path: &Path) -> (Self, Option<LayoutError>) {
        let invalid = |reason: String| LayoutError {
            path: path.to_owned(),
            reason,
        };
        let mut entries = match read(path) {
            Ok(Some(entries)) => entries,
            Ok(None) => return (Self::default(), None),
            Err(reason) => return (Self::default(), Some(invalid(reason))),
        };
        // The place of the window and the agent panel are taken out before
        // the arrangement is read: the arrangement refuses every key it
        // does not know.
        let window = entries
            .remove(WINDOW)
            .map(|part| WindowPlace::from_value(&part))
            .unwrap_or_default();
        let panel = entries
            .remove(PANEL)
            .map(|part| PanelPlace::from_value(&part))
            .unwrap_or_default();
        // A run that keeps no arrangement writes none. The version is then
        // all that is left.
        if entries.len() == 1 {
            return (
                Self {
                    layout: None,
                    window,
                    panel,
                },
                None,
            );
        }
        let layout = serde_json::from_value::<Layout>(Value::Object(entries))
            .map_err(|error| error.to_string())
            .and_then(|layout| {
                if layout.sidebar_width.is_finite() && layout.sidebar_width > 0. {
                    Ok(layout)
                } else {
                    Err("the width of the sidebar is no width".to_owned())
                }
            });
        match layout {
            Ok(layout) => (
                Self {
                    layout: Some(layout),
                    window,
                    panel,
                },
                None,
            ),
            Err(reason) => (
                Self {
                    layout: None,
                    window,
                    panel,
                },
                Some(invalid(reason)),
            ),
        }
    }

    /// Writes the file so that it is either the old one or the new one,
    /// never half of either: into a file beside it first, then over it.
    /// The file and its directory are the user's alone.
    ///
    /// The arrangement stands in the file as it always did, and the place
    /// of the window and the agent panel beside it, each under a key of its
    /// own. A file without an arrangement says its version and nothing
    /// about panes.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let directory = path.parent().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "the path has no directory",
            )
        })?;
        let mut whole = match &self.layout {
            Some(layout) => serde_json::to_value(layout)?,
            None => serde_json::json!({ "version": VERSION }),
        };
        if let Some(entries) = whole.as_object_mut() {
            if let Some(window) = self.window.to_value() {
                entries.insert(WINDOW.to_owned(), window);
            }
            if let Some(panel) = self.panel.to_value() {
                entries.insert(PANEL.to_owned(), panel);
            }
        }
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)?;
        let mut beside = path.as_os_str().to_owned();
        beside.push(".new");
        let beside = PathBuf::from(beside);
        let written = (|| {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&beside)?;
            file.write_all(&serde_json::to_vec_pretty(&whole)?)?;
            file.write_all(b"\n")?;
            file.sync_all()?;
            std::fs::rename(&beside, path)
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&beside);
        }
        written
    }
}

/// Where the layout file is, from the environment: with the state of
/// programs, not with their settings. `variable` looks up an environment
/// variable.
pub fn layout_path(variable: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let absolute = |name: &str| {
        variable(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let state = absolute("XDG_STATE_HOME")
        .or_else(|| absolute("HOME").map(|home| home.join(".local").join("state")))?;
    Some(state.join("mimir-rs").join("layout.json"))
}
