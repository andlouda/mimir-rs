//! What `mimir mcp` says about the two tools for the earlier sessions of an
//! agent (`list_agent_sessions`, `resume_agent_session`): that neither is
//! available yet (`docs/SPEC.md`, "Werkzeuge für frühere Sitzungen"). Both
//! stay in the list of tools with their forms, so that a client knows them
//! and knows not to look for another way; the gate refuses every call, and
//! no answer of either is handed on.

use mimir_proto::MAX_SESSION_ID_CHARS;
use serde_json::{json, Value};

use super::{new_pane_name, object_schema, session_profile_schema};

/// What `list_agent_sessions` does: nothing yet.
pub(super) const LISTS: &str =
    "Not available yet: every call is refused, whatever it names. Mimir tells a client \
     nothing about earlier sessions of Claude Code: no names, no number, not whether \
     there are any. The agents that run now are told by list_panes (each pane with the \
     state of its agent), read_agent, read_inbox and wait_for. The user sees the earlier \
     sessions on Mimir's page of sessions (show_page with sessions brings it out)";

/// What `resume_agent_session` does: nothing yet.
pub(super) const RESUMES: &str =
    "Not available yet: every call is refused, whatever it names. An earlier session of \
     Claude Code is resumed by the user alone, on Mimir's page of sessions (show_page \
     with sessions brings it out). The agents that run now are told by list_panes, \
     read_agent, read_inbox and wait_for. The tool is named here so that you know not to \
     look for another way: do not type a command that resumes a session into a pane \
     yourself";

/// The arguments of `resume_agent_session`.
pub(super) fn resume_input() -> Value {
    object_schema(
        json!({
            "profile": session_profile_schema(),
            "project": {
                "type": "string",
                "maxLength": 255,
                "description": "The name of the project directory of the session: letters, \
                    digits, dashes, underscores and dots.",
            },
            "session": {
                "type": "string",
                "maxLength": MAX_SESSION_ID_CHARS,
                "description": "The id of the session: letters, digits and dashes.",
            },
            "name": new_pane_name(),
        }),
        &["profile", "project", "session"],
    )
}

/// What either tool returns: nothing, ever. An object without a field,
/// which no answer of Mimir is; a call ends as an error with the gate's
/// one sentence.
pub(super) fn no_output() -> Value {
    object_schema(json!({}), &[])
}

#[cfg(test)]
mod tests {
    use super::*;

    // Fails if one of the two descriptions is written as one physical line
    // again with blanks where a line break of the source was meant (a
    // missing `\` at the end of a line): a client reads the run of blanks
    // (finding R5-L8).
    #[test]
    fn the_two_descriptions_have_no_runs_of_blanks_and_no_line_breaks() {
        for text in [LISTS, RESUMES] {
            assert!(!text.contains("  "), "{text}");
            assert!(!text.contains('\n'), "{text}");
            assert!(text.starts_with("Not available yet: every call is refused"));
        }
    }
}
