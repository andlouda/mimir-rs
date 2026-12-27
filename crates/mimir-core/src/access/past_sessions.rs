//! The earlier sessions of an agent at the gate (`docs/SPEC.md`,
//! "Werkzeuge für frühere Sitzungen"): both tools of the control interface
//! are held back, and this is the one place that says so.
//!
//! `list_agent_sessions` and `resume_agent_session` stay in the protocol,
//! with their names, their levels and their forms, and every call of
//! either is refused with one fixed sentence ([`HELD_BACK`]). Nothing
//! about earlier sessions reaches a client: no name, no count, and no
//! difference in what is answered or in how long the answer takes that
//! would tell whether a machine has sessions, is connected or exists. For
//! that the gate asks nobody for these two tools: not the window, not the
//! core, not a host.
//!
//! Why: which earlier sessions ran in a pane the user had isolated cannot
//! be decided soundly yet. Four reviews in a row found ways by which such
//! a session was named to a client or could be resumed by one; the design
//! that tried to decide it (marks, fingerprints, marking by interval) is
//! parked on the branch `w-resume-4` and is not in this program. A client
//! that manages agents still sees the ones that run now, through
//! `list_panes`, `read_agent`, `read_inbox` and `wait_for`.
//!
//! The user resumes an earlier session on the page of sessions; that way
//! does not pass the gate.

use mimir_proto::control::{RefusalCode, Tool};

use super::{fixed, Refusal};

/// What every call of `list_agent_sessions` and of `resume_agent_session`
/// is told. Fixed words, the same for both and for every call: nothing of
/// the call, of a machine or of why Mimir cannot decide.
pub(super) const HELD_BACK: &str = "Earlier sessions are not available to clients yet: \
     list_panes, read_agent, read_inbox and wait_for tell the agents that run now, \
     and the user resumes a session on Mimir's page of sessions.";

/// THE ONE GUARD. Refuses `list_agent_sessions` and `resume_agent_session`,
/// always, with [`HELD_BACK`]; every other tool passes.
///
/// Asked in `Gate::decide` after the checks every call passes (access, the
/// level, a server profile) and before everything else: the form of the
/// call, the entry "allowed" of the log, the window, the question. And
/// where `Gate::perform` says what a tool has to give back, these two have
/// no answer at all: there is no way from a call of either to the window.
///
/// It looks at the tool and at nothing else: no setting, no rule, no
/// permission of a pane, no mode and no entry of the store is asked, so
/// none of them can open it.
pub(super) fn held_back(tool: &Tool) -> Result<(), Refusal> {
    match tool {
        Tool::ListAgentSessions { .. } | Tool::ResumeAgentSession { .. } => {
            Err(fixed(RefusalCode::Barred, HELD_BACK))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use mimir_proto::control::THIS_MACHINE;

    use super::*;

    // Fails if `held_back` lets either tool through in any form (take one
    // of the two names out of its pattern), or refuses another tool.
    #[test]
    fn both_tools_are_refused_whatever_they_name_and_no_other_tool_is() {
        let held = |tool: Tool| {
            let refused = held_back(&tool).expect_err("held back");
            assert_eq!(refused.code, RefusalCode::Barred);
            assert_eq!(refused.message, HELD_BACK);
        };
        for profile in [
            THIS_MACHINE,
            "0123456789abcdef0123456789abcdef",
            "",
            "; reboot",
        ] {
            held(Tool::ListAgentSessions {
                profile: profile.to_owned(),
            });
            for name in [None, Some("a name".to_owned())] {
                held(Tool::ResumeAgentSession {
                    profile: profile.to_owned(),
                    project: "-home-u-proj".to_owned(),
                    session: "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e".to_owned(),
                    name,
                });
            }
        }
        for name in Tool::NAMES {
            let tool = Tool::plain(name).expect("a tool of that name");
            let held = matches!(name, "list_agent_sessions" | "resume_agent_session");
            assert_eq!(held_back(&tool).is_err(), held, "{name}");
        }
    }

    // Fails if the words of the one refusal name the vault, an isolation,
    // a mark or a number, or grow beyond what a client is handed whole: a
    // client reads them, and none of that is a client's to know.
    #[test]
    fn the_refusal_tells_a_client_nothing_of_why() {
        let words = HELD_BACK.to_lowercase();
        for not_for_a_client in ["vault", "lock", "isolat", "mark", "key", "hidden"] {
            assert!(!words.contains(not_for_a_client), "{not_for_a_client}");
        }
        assert!(!words.chars().any(|character| character.is_ascii_digit()));
        // Short enough to be read whole where an adapter cuts what Mimir
        // says (`mimir mcp` hands on 200 characters).
        assert!(HELD_BACK.chars().count() <= 200, "{}", HELD_BACK.len());
    }
}
