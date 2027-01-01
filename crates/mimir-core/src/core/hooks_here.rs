//! Whether hooks of Mimir's on this machine will tell the core what an agent
//! does, by the settings files of Claude Code (`docs/SPEC.md`, "Der Agent
//! fragt gerade selbst etwas"; finding M1 of the review of
//! `c481c9e0..9d07e04f`).
//!
//! What was heard so far says nothing about that right after a start: the core
//! has heard of no pane then. So the files are asked, and where they do not
//! answer, hooks are expected.

use std::path::PathBuf;

use serde_json::Value;

use crate::claude_hooks::{self, FileState};
use crate::core::CoreOptions;

/// The events without which no doubt about a question ends
/// (`super::question_doubt`).
const NEEDED: [&str; 2] = ["UserPromptSubmit", "Stop"];

/// The files an entry of Mimir's may stand in: that of the user and Mimir's
/// own. `None` where nobody can say which those are.
pub(super) fn files(options: &CoreOptions) -> Option<Vec<PathBuf>> {
    let user = claude_hooks::user_settings_path(options.home.as_deref()?);
    let own = options
        .data
        .as_deref()
        .map(claude_hooks::mimir_settings_path);
    Some(std::iter::once(user).chain(own).collect())
}

/// Whether a hook of Mimir's reports the end of a turn or a prompt by one of
/// these files, of whatever instance and time; also where a file cannot be
/// read. Reads them: never on the thread of the core.
pub(super) fn may_report(files: &[PathBuf]) -> bool {
    files.iter().any(|file| {
        let loaded = claude_hooks::load(file);
        matches!(loaded.state, FileState::Invalid(_))
            || NEEDED
                .iter()
                .filter_map(|event| loaded.hooks.get(event))
                .any(names_the_hook)
    })
}

/// Whether the name of the hook stands anywhere in here: how an entry is
/// written does not matter.
fn names_the_hook(value: &Value) -> bool {
    match value {
        Value::String(text) => text.contains(claude_hooks::HOOK_PROGRAM),
        Value::Array(values) => values.iter().any(names_the_hook),
        Value::Object(fields) => fields.values().any(names_the_hook),
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The production change this fails for: a file nobody can read passing
    /// for one without hooks, a checking hook alone for one that reports, or
    /// an entry in the second file not counting.
    #[test]
    fn hooks_are_expected_unless_the_files_say_that_there_are_none() {
        let place = tempfile::tempdir().unwrap();
        let (user, own) = (place.path().join("user"), place.path().join("own"));
        let files = [user.clone(), own.clone()];
        let entry = |event: &str, command: &str| {
            format!(
                r#"{{"hooks":{{"{event}":[{{"hooks":[{{"type":"command","command":"{command}"}}]}}]}}}}"#
            )
        };
        assert!(!may_report(&files), "no file");
        for (text, reports) in [
            (entry("PreToolUse", "/opt/mimir-hook check"), false),
            (entry("Stop", "/opt/another"), false),
            (entry("Stop", "/opt/mimir-hook"), true),
            (entry("UserPromptSubmit", "/opt/mimir-hook"), true),
            ("no settings".to_owned(), true),
        ] {
            for file in [&user, &own] {
                std::fs::write(file, &text).unwrap();
                assert_eq!(may_report(&files), reports, "{text}");
                std::fs::remove_file(file).unwrap();
            }
        }
    }

    #[test]
    fn without_a_home_nobody_can_say() {
        assert!(files(&CoreOptions::default()).is_none());
    }
}
