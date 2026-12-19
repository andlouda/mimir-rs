//! The arrangement of the window as it is kept between runs: where the
//! panes stand, which are minimised, how wide the sidebar is.
//!
//! This is the geometry of one device and nothing else. It is kept apart
//! from the list of sessions, which may travel between devices one day; a
//! pane is named here by its session. Nothing secret belongs in this file.

use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::split::Node;

/// The version of the file this program writes and reads.
pub const VERSION: u32 = 1;
/// More than any arrangement needs; a larger file is not read.
const MAX_BYTES: u64 = 1 << 20;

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
}

/// Why a layout file was not used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{}: {reason}", path.display())]
pub struct LayoutError {
    pub path: PathBuf,
    pub reason: String,
}

impl Layout {
    /// Reads the arrangement of the last run. `None` if there is no file,
    /// or one of another version: then the window starts as if for the
    /// first time.
    pub fn load(path: &Path) -> Result<Option<Self>, LayoutError> {
        let invalid = |reason: String| LayoutError {
            path: path.to_owned(),
            reason,
        };
        let size = match std::fs::metadata(path) {
            Ok(file) => file.len(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(invalid(error.to_string())),
        };
        if size > MAX_BYTES {
            return Err(invalid(format!("{size} bytes are too many for a layout")));
        }
        let content = std::fs::read_to_string(path).map_err(|error| invalid(error.to_string()))?;
        let value: serde_json::Value =
            serde_json::from_str(&content).map_err(|error| invalid(error.to_string()))?;
        // A file of another version is not guessed at.
        if value.get("version").and_then(serde_json::Value::as_u64) != Some(VERSION.into()) {
            return Ok(None);
        }
        let layout: Self =
            serde_json::from_value(value).map_err(|error| invalid(error.to_string()))?;
        if !(layout.sidebar_width.is_finite() && layout.sidebar_width > 0.) {
            return Err(invalid("the width of the sidebar is no width".to_owned()));
        }
        Ok(Some(layout))
    }

    /// Writes the arrangement so that the file is either the old one or the
    /// new one, never half of either: into a file beside it first, then
    /// over it. The file and its directory are the user's alone.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let directory = path.parent().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "the path has no directory",
            )
        })?;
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
            file.write_all(&serde_json::to_vec_pretty(self)?)?;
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
