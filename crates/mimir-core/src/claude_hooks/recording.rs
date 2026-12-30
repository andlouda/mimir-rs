//! Whether the level of the record that was chosen for this machine is the one
//! its hooks send at (`docs/SPEC.md`, "Die Stufe der Aufzeichnung dieses
//! Rechners trägt ein Siegel").
//!
//! The level stands as a word in the entry of the recording hook, and that
//! entry stands at the events of the level alone. The core drops whatever is
//! beyond the level, so a lower one holds at once; a higher one holds only
//! once the entries are written anew.

use std::path::Path;

use mimir_proto::RecordLevel;
use serde_json::Value;

use super::{hook_command, recorded_level, remove_recording, status};

/// How the recording entries of a settings file differ from the chosen level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingGap {
    /// They send less, or are not whole: the level does not hold yet.
    SendsLess,
    /// They send more; Mimir keeps none of it.
    SendsMore,
}

/// Whether the entries in `hooks` send something else than `level` says.
/// `None` where they fit, and where the file has none of Mimir's hooks: there
/// is nothing to write anew then, and the page says that they are missing.
pub fn recording_gap(hooks: &Value, program: &Path, level: RecordLevel) -> Option<RecordingGap> {
    let records = remove_recording(hooks, program) != *hooks;
    let reports = status(hooks, &hook_command(program))
        .iter()
        .any(|(_, on)| *on);
    if !records && !reports {
        return None;
    }
    match (level, recorded_level(hooks, program)) {
        (RecordLevel::Off, _) => records.then_some(RecordingGap::SendsMore),
        (chosen, Some(sent)) if chosen == sent => None,
        (RecordLevel::Actions, Some(RecordLevel::Prompts)) => Some(RecordingGap::SendsMore),
        _ => Some(RecordingGap::SendsLess),
    }
}
