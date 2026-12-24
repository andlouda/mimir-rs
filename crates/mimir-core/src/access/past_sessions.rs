//! The earlier sessions of an agent at the gate (`docs/SPEC.md`,
//! "Werkzeuge für frühere Sitzungen" and "Isolierte Panes und frühere
//! Sitzungen"): that no client resumes one, and what `list_agent_sessions`
//! passes on to a client.
//!
//! A session file stays when its pane goes, and which file of a directory
//! belongs to which pane cannot be told for certain. Mimir does not mark
//! which session ever ran in an isolated pane. So:
//!
//! - `resume_agent_session` is held back: every call is refused
//!   ([`held_back`]), whoever asks and whatever the user allowed. A client
//!   that could resume could read what was said in isolation.
//! - `list_agent_sessions` tells a client no session of a machine on which
//!   a pane was isolated in this run, be it closed or released since, or
//!   on which a pane is kept from clients right now (a seal, a server
//!   profile), and none where a pane kept from clients shows a session of
//!   the list. The list is whole or empty: the gate never takes single
//!   sessions out, so neither its length nor `more` says how many are kept
//!   from a client (finding RS-10 of the review).
//!
//! Nothing here reads a session file, and no name of a project or id of a
//! session goes into a refusal or the log.

use std::collections::BTreeSet;

use mimir_proto::control::{AgentSessionInfo, RefusalCode, Tool, THIS_MACHINE};
use mimir_proto::{is_agent_session_id, MAX_PAST_SESSIONS};

use super::{fixed, Gate, Refusal};
use crate::audit::is_profile_id;
use crate::host::plain_name;
use crate::pane_name;

/// What a call is told that names an earlier session by anything but the
/// name of its project directory and its id.
const NO_SESSION_NAMED: &str = "An earlier session is named by its project and its session id, \
     as list_agent_sessions gives them.";

/// What is wrong with a call about earlier sessions in itself, if anything:
/// the profile is an id or the word for this machine, the project a plain
/// name, the session an id of the one form ([`is_agent_session_id`]), and a
/// name for the new pane one a pane may have. `None` for a call that is
/// right, and for every other tool.
pub(super) fn wrong_in(tool: &Tool) -> Option<&'static str> {
    let names_host = |profile: &str| profile == THIS_MACHINE || is_profile_id(profile);
    match tool {
        Tool::ListAgentSessions { profile } if !names_host(profile) => Some(super::NO_PROFILE_ID),
        Tool::ResumeAgentSession { profile, .. } if !names_host(profile) => {
            Some(super::NO_PROFILE_ID)
        }
        Tool::ResumeAgentSession {
            project, session, ..
        } if !plain_name(project) || !is_agent_session_id(session) => Some(NO_SESSION_NAMED),
        Tool::ResumeAgentSession {
            name: Some(name), ..
        } if pane_name::cleaned(name).is_err() => Some(super::LONG_NAME),
        _ => None,
    }
}

/// Whether the list the window gave is one a client may get at all: no
/// more sessions than one answer holds, each named by a plain name and an
/// id of the one form. Anything else the window may have put there does
/// not reach a client as a session.
pub(super) fn sessions_fit(sessions: &[AgentSessionInfo]) -> bool {
    sessions.len() <= MAX_PAST_SESSIONS
        && sessions
            .iter()
            .all(|session| plain_name(&session.project) && is_agent_session_id(&session.session))
}

/// What every call of `resume_agent_session` is told.
pub(super) const RESUME_HELD_BACK: &str = "resume_agent_session is not available until sessions \
     of isolated panes can be marked: the user resumes a session on Mimir's page of sessions.";

/// Refuses `resume_agent_session`, always; every other tool passes.
///
/// The one place that holds the tool back. Before it may be lifted, Mimir
/// has to mark for good which sessions were ever seen in an isolated pane
/// (a sealed entry of the store, certain only with hooks) and keep those
/// from clients, and the owner has to say so (`docs/BLOCKED.md`, "Prüfung
/// RS-4 und RS-10 (Pforte)", 2.). Then the gate needs again what it had: a
/// look at the list of the window before the question and after the yes.
pub(super) fn held_back(tool: &Tool) -> Result<(), Refusal> {
    match tool {
        Tool::ResumeAgentSession { .. } => Err(fixed(RefusalCode::Barred, RESUME_HELD_BACK)),
        _ => Ok(()),
    }
}

/// Where a pane is, seen from the host that was asked about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    /// On the host that was asked about.
    Here,
    /// On another one.
    Elsewhere,
    /// On an SSH host, and the gate was not told which: it counts for
    /// every host.
    Unknown,
}

/// Whether every session of the host asked about is kept from clients:
/// one of the panes kept from them right now (`hidden`), or one of those
/// that were isolated at any time of this run (`once`), is or was on it.
pub(super) fn keeps_all(
    hidden: &BTreeSet<u64>,
    once: &BTreeSet<u64>,
    place: impl Fn(u64) -> Place,
) -> bool {
    hidden
        .iter()
        .chain(once)
        .any(|pane| place(*pane) != Place::Elsewhere)
}

impl Gate {
    /// The sessions of a list of the window as a client is told them, with
    /// how many more there are: the list as it is, or none and 0 (see the
    /// top of this file). Looked up after the window has answered: a pane
    /// the user isolated meanwhile empties the list as well.
    pub(super) fn told_sessions(
        &self,
        profile: &str,
        sessions: Vec<AgentSessionInfo>,
        more: u32,
    ) -> (Vec<AgentSessionInfo>, u32) {
        let local = profile == THIS_MACHINE;
        // Not with the state locked: it is locked again in there.
        let hidden = self.hidden_panes();
        let (once, mut profiles) = {
            let state = self.state();
            (state.once_isolated.clone(), state.once_profiles.clone())
        };
        profiles.extend(self.state().pane_profiles.clone());
        let agents = self.agents.borrow();
        let place = |pane: u64| match profiles.get(&pane) {
            Some(of_pane) if !local && of_pane == profile => Place::Here,
            Some(_) => Place::Elsewhere,
            // No profile was noted for it. The window says it is on an SSH
            // host: which one is not known.
            None if agents.remote.contains(&pane) => Place::Unknown,
            None if local => Place::Here,
            None => Place::Elsewhere,
        };
        let kept = |pane: u64| hidden.contains(&pane) || once.contains(&pane);
        let shown_by_kept = sessions
            .iter()
            .any(|session| session.pane.is_some_and(kept));
        if shown_by_kept || keeps_all(&hidden, &once, place) {
            (Vec::new(), 0)
        } else {
            (sessions, more)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SESSION: &str = "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";

    fn session(project: &str, pane: Option<u64>) -> AgentSessionInfo {
        AgentSessionInfo {
            project: project.to_owned(),
            session: SESSION.to_owned(),
            modified_ms: 1,
            pane,
        }
    }

    fn hidden(panes: &[u64]) -> BTreeSet<u64> {
        panes.iter().copied().collect()
    }

    // Fails if `held_back` lets `Tool::ResumeAgentSession` pass, or
    // refuses with another code or sentence.
    #[test]
    fn resuming_is_held_back_and_nothing_else_is() {
        let resume = Tool::ResumeAgentSession {
            profile: THIS_MACHINE.to_owned(),
            project: "-home-u-proj".to_owned(),
            session: SESSION.to_owned(),
            name: None,
        };
        let refused = held_back(&resume).unwrap_err();
        assert_eq!(refused.code, RefusalCode::Barred);
        assert_eq!(refused.message, RESUME_HELD_BACK);
        let list = Tool::ListAgentSessions {
            profile: THIS_MACHINE.to_owned(),
        };
        assert_eq!(held_back(&list), Ok(()));
        assert_eq!(held_back(&Tool::ListPanes {}), Ok(()));
    }

    // Fails if `keeps_all` no longer looks at `once` (drop `.chain(once)`):
    // a pane that was isolated and is closed or released would hide
    // nothing.
    #[test]
    fn a_pane_isolated_at_any_time_of_the_run_keeps_every_session_of_its_host() {
        let none = hidden(&[]);
        assert!(keeps_all(&none, &hidden(&[4]), |_| Place::Here));
        assert!(keeps_all(&hidden(&[4]), &none, |_| Place::Here));
        assert!(!keeps_all(&none, &none, |_| Place::Here));
    }

    // Fails if `keeps_all` counts a pane that is elsewhere (an isolated
    // pane on one host would empty the list of every other), or skips one
    // whose host nobody named.
    #[test]
    fn a_kept_pane_counts_for_its_own_host_and_one_nobody_named_for_every_host() {
        let none = hidden(&[]);
        assert!(!keeps_all(&hidden(&[4]), &hidden(&[5]), |_| Place::Elsewhere));
        assert!(keeps_all(&none, &hidden(&[5]), |_| Place::Unknown));
        let place = |pane: u64| match pane {
            4 => Place::Elsewhere,
            _ => Place::Here,
        };
        assert!(!keeps_all(&hidden(&[4]), &none, place));
        assert!(keeps_all(&hidden(&[4]), &hidden(&[6]), place));
    }

    // Fails if `wrong_in` drops one of its arms, or if `sessions_fit`
    // stops checking the names the window gave.
    #[test]
    fn a_call_and_a_list_name_sessions_in_the_one_form() {
        let resume = |profile: &str, project: &str, session: &str| Tool::ResumeAgentSession {
            profile: profile.to_owned(),
            project: project.to_owned(),
            session: session.to_owned(),
            name: None,
        };
        assert_eq!(wrong_in(&resume(THIS_MACHINE, "-home-u-proj", SESSION)), None);
        assert_eq!(
            wrong_in(&resume("somewhere", "-home-u-proj", SESSION)),
            Some(super::super::NO_PROFILE_ID)
        );
        for project in ["", "..", "../x", "a/b", "a;b", "$(id)", "a b", "a\nb"] {
            assert_eq!(
                wrong_in(&resume(THIS_MACHINE, project, SESSION)),
                Some(NO_SESSION_NAMED),
                "{project:?}"
            );
        }
        for id in ["", "-0b7d1c9e", "0b7d1c9e;id", "0b7d1c9e\nid", "$(id)0000"] {
            assert_eq!(
                wrong_in(&resume(THIS_MACHINE, "-home-u-proj", id)),
                Some(NO_SESSION_NAMED),
                "{id:?}"
            );
        }
        assert!(sessions_fit(&[session("-home-u-proj", None)]));
        assert!(!sessions_fit(&[session("../x", None)]));
        let mut bad_id = session("-home-u-proj", None);
        bad_id.session = "x; reboot".to_owned();
        assert!(!sessions_fit(&[bad_id]));
        let many = vec![session("-home-u-proj", None); MAX_PAST_SESSIONS + 1];
        assert!(!sessions_fit(&many));
    }
}
