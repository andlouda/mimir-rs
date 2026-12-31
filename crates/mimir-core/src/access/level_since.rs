//! Since when a level is on, and because of whom: for the page "AI", which
//! shows the levels and has no switches for them any more (`docs/SPEC.md`,
//! "Zwei Arten von Panes: offen und geschlossen", "Oberfläche"). Known of
//! this run alone; nothing is let through because of it, and nothing of it is
//! written anywhere: the log has its own entries.

use std::collections::BTreeMap;

use mimir_proto::control::Level;

use super::Gate;

/// Since when a level is on in this run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LevelSince {
    /// By the clock of the gate, in milliseconds since the Unix epoch.
    pub at: u64,
    /// The user switched it on in this run, with a yes to a bar; else it is
    /// on as the run began with it.
    pub by_the_user: bool,
}

impl Gate {
    /// The levels that are in force right now, each with since when.
    pub fn levels_since(&self) -> BTreeMap<Level, LevelSince> {
        let levels = self.settings().levels;
        let state = self.state();
        let since = state.levels_since.iter();
        since
            .filter(|(level, _)| levels.allows(**level))
            .map(|(level, since)| (*level, *since))
            .collect()
    }
}
