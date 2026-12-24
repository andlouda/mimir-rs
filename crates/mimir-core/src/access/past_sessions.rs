//! The earlier sessions of an agent at the gate (`docs/SPEC.md`,
//! "Werkzeuge für frühere Sitzungen" and "Isolierte Panes und frühere
//! Sitzungen"): what `list_agent_sessions` passes on to a client, and which
//! session `resume_agent_session` may resume.
//!
//! A session file stays when its pane goes, and which file of a directory
//! belongs to which pane cannot be told for certain. So a session is kept
//! from clients, in the list and for resuming alike and with the answer a
//! session gets that is not there,
//!
//! - if the pane that shows it is kept from clients (isolated by the user,
//!   or held back by a seal or a server profile);
//! - if the agent of a pane kept from clients works, on the same host, in
//!   the directory its project directory stands for;
//! - every session of a host while a pane kept from clients there has an
//!   agent whose directory is not known, or while nobody can say whether
//!   an agent runs in such a pane: before the window has told the agents at
//!   all, and for a pane on an SSH host in which none was found (a host is
//!   asked about agents only where its profile says so, and the gate cannot
//!   tell "none" from "not asked").
//!
//! What stays open is said in `docs/BLOCKED.md`: a session that ran in an
//! isolated pane which is gone is not marked. The question before every
//! `resume_agent_session` is what guards it.
//!
//! Nothing here reads a session file, and no name of a project or id of a
//! session goes into a refusal or the log.

use std::collections::BTreeSet;

use mimir_agents::project_directory_name;
use mimir_proto::control::{AgentSessionInfo, RefusalCode, Tool, THIS_MACHINE};
use mimir_proto::{is_agent_session_id, PaneAgent, MAX_PAST_SESSIONS};

use super::{fixed, from_executor, Carried, Gate, Refusal};
use crate::audit::is_profile_id;
use crate::host::plain_name;
use crate::pane_name;

/// What `resume_agent_session` is told for a session that is not in the
/// list of its host, and for one that is kept from clients: one sentence
/// for both, so that the two cannot be told apart.
pub(super) const NO_SUCH_SESSION: &str = "There is no such earlier session to resume: \
     list_agent_sessions says which there are on this host.";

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

/// What of the earlier sessions of one host is kept from clients.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Kept {
    /// Every session of the host.
    all: bool,
    /// The sessions in these project directories.
    projects: BTreeSet<String>,
    /// The sessions these panes show, on whichever host.
    panes: BTreeSet<u64>,
}

impl Kept {
    /// Whether this session is kept from clients.
    pub(super) fn hides(&self, session: &AgentSessionInfo) -> bool {
        self.all
            || self.projects.contains(&session.project)
            || session.pane.is_some_and(|pane| self.panes.contains(&pane))
    }
}

/// The one rule (see the top of this file). `hidden` are the panes kept
/// from clients, `place` says where each of them is, `agents` are the
/// agents as the window told them last (`None` before it told any), and
/// `local` says that the host asked about is this machine.
pub(super) fn kept_from_clients(
    hidden: &BTreeSet<u64>,
    place: impl Fn(u64) -> Place,
    agents: Option<&[PaneAgent]>,
    local: bool,
) -> Kept {
    let mut kept = Kept {
        all: false,
        projects: BTreeSet::new(),
        panes: hidden.clone(),
    };
    for pane in hidden {
        if place(*pane) == Place::Elsewhere {
            continue;
        }
        let Some(agents) = agents else {
            kept.all = true;
            continue;
        };
        match agents.iter().find(|agent| agent.pane.0 == *pane) {
            Some(agent) => match agent.directory.as_deref() {
                Some(directory) => {
                    kept.projects.insert(project_directory_name(directory));
                }
                None => kept.all = true,
            },
            // On this machine the agents of every pane are looked for all
            // the time: none was found. On an SSH host that cannot be said.
            None if local && place(*pane) == Place::Here => {}
            None => kept.all = true,
        }
    }
    kept
}

impl Gate {
    /// What of the earlier sessions of the host of `profile` (or of this
    /// machine, [`THIS_MACHINE`]) is kept from clients at this moment.
    fn kept_sessions(&self, profile: &str) -> Kept {
        let local = profile == THIS_MACHINE;
        // Not with the state locked: it is locked again in there.
        let hidden = self.hidden_panes();
        let profiles = self.state().pane_profiles.clone();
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
        let told = agents.told.then_some(agents.agents.as_slice());
        kept_from_clients(&hidden, place, told, local)
    }

    /// The sessions of a list of the window that a client may be told of,
    /// in their order. Looked up after the window has answered: a pane the
    /// user isolated meanwhile hides its session as well.
    pub(super) fn told_sessions(
        &self,
        profile: &str,
        sessions: Vec<AgentSessionInfo>,
    ) -> Vec<AgentSessionInfo> {
        let kept = self.kept_sessions(profile);
        sessions
            .into_iter()
            .filter(|session| !kept.hides(session))
            .collect()
    }

    /// Whether the session a `resume_agent_session` names is one a client
    /// may resume right now: it is in the list of its host as the window
    /// gives it, and it is not kept from clients. Every other tool passes.
    /// The window is asked for the list as for `list_agent_sessions`; an
    /// answer that is no list of sessions is no session.
    pub(super) async fn past_session_there(&self, tool: &Tool) -> Result<(), Refusal> {
        let Tool::ResumeAgentSession {
            profile,
            project,
            session,
            ..
        } = tool
        else {
            return Ok(());
        };
        let list = Tool::ListAgentSessions {
            profile: profile.clone(),
        };
        let listed = self.executor.carry_out(list).await.map_err(from_executor)?;
        let Carried::AgentSessions { sessions, .. } = listed else {
            return Err(fixed(RefusalCode::Invalid, NO_SUCH_SESSION));
        };
        if !sessions_fit(&sessions) {
            return Err(fixed(RefusalCode::Invalid, NO_SUCH_SESSION));
        }
        let there = self
            .told_sessions(profile, sessions)
            .iter()
            .any(|listed| listed.project == *project && listed.session == *session);
        if there {
            Ok(())
        } else {
            Err(fixed(RefusalCode::Invalid, NO_SUCH_SESSION))
        }
    }
}

#[cfg(test)]
mod tests {
    use mimir_proto::{AgentKind, AgentState, PaneId};

    use super::*;

    const SESSION: &str = "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";

    fn agent(pane: u64, directory: Option<&str>) -> PaneAgent {
        PaneAgent {
            pane: PaneId(pane),
            kind: AgentKind::ClaudeCode,
            directory: directory.map(str::to_owned),
            state: AgentState::Unknown,
            running: None,
            from_hooks: false,
            subagents: 0,
            waits_for: None,
        }
    }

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

    // Fails if `kept_from_clients` no longer starts with `panes:
    // hidden.clone()`: the session an isolated pane shows would be listed.
    #[test]
    fn the_session_a_hidden_pane_shows_is_kept_wherever_the_pane_is() {
        let kept = kept_from_clients(&hidden(&[4]), |_| Place::Elsewhere, Some(&[]), true);
        assert!(kept.hides(&session("-home-u-proj", Some(4))));
        assert!(!kept.hides(&session("-home-u-proj", Some(5))));
        assert!(!kept.hides(&session("-home-u-proj", None)));
    }

    // Fails if the arm `Some(directory) => kept.projects.insert(..)` is
    // taken out of `kept_from_clients`: another file of the directory an
    // isolated agent works in would be listed.
    #[test]
    fn every_session_of_the_directory_of_a_hidden_agent_is_kept() {
        let agents = [agent(4, Some("/home/u/proj")), agent(5, Some("/home/u/other"))];
        let kept = kept_from_clients(&hidden(&[4]), |_| Place::Here, Some(&agents), true);
        assert!(kept.hides(&session("-home-u-proj", None)));
        // The agent of a pane that is not hidden hides nothing.
        assert!(!kept.hides(&session("-home-u-other", None)));
    }

    // Fails if `None => kept.all = true` for an agent without a directory
    // becomes nothing in `kept_from_clients`.
    #[test]
    fn a_hidden_agent_whose_directory_is_not_known_keeps_every_session() {
        let agents = [agent(4, None)];
        let kept = kept_from_clients(&hidden(&[4]), |_| Place::Here, Some(&agents), true);
        assert!(kept.hides(&session("-anything", None)));
    }

    // Fails if the `let Some(agents) = agents else { kept.all = true; .. }`
    // of `kept_from_clients` lets the pane pass instead.
    #[test]
    fn before_the_agents_were_told_a_hidden_pane_keeps_every_session() {
        let kept = kept_from_clients(&hidden(&[4]), |_| Place::Here, None, true);
        assert!(kept.hides(&session("-anything", None)));
        // Without a hidden pane there is nothing to keep, told or not.
        let kept = kept_from_clients(&hidden(&[]), |_| Place::Here, None, true);
        assert!(!kept.hides(&session("-anything", None)));
    }

    // Fails if the arm `None if local && ..` of `kept_from_clients` loses
    // its condition `local`: on an SSH host "no agent found" may mean that
    // nobody looked.
    #[test]
    fn a_hidden_pane_without_an_agent_keeps_nothing_here_and_all_on_a_host() {
        let here = kept_from_clients(&hidden(&[4]), |_| Place::Here, Some(&[]), true);
        assert!(!here.hides(&session("-home-u-proj", None)));
        let there = kept_from_clients(&hidden(&[4]), |_| Place::Here, Some(&[]), false);
        assert!(there.hides(&session("-home-u-proj", None)));
    }

    // Fails if `kept_from_clients` skips a pane whose place is
    // `Place::Unknown` as it skips one that is elsewhere, or takes it for a
    // pane of this machine.
    #[test]
    fn a_hidden_pane_on_a_host_nobody_named_counts_for_every_host() {
        let agents = [agent(4, Some("/home/u/proj"))];
        let kept = kept_from_clients(&hidden(&[4]), |_| Place::Unknown, Some(&agents), false);
        assert!(kept.hides(&session("-home-u-proj", None)));
        // Asked about this machine, and no agent found in it: it is on a
        // host, where that says nothing.
        let kept = kept_from_clients(&hidden(&[4]), |_| Place::Unknown, Some(&[]), true);
        assert!(kept.hides(&session("-anything", None)));
    }

    // Fails if `kept_from_clients` no longer skips a pane that is
    // elsewhere: an isolated pane on one host would empty the list of
    // every other.
    #[test]
    fn a_hidden_pane_on_another_host_keeps_only_its_own_session() {
        let agents = [agent(4, None)];
        let kept = kept_from_clients(&hidden(&[4]), |_| Place::Elsewhere, Some(&agents), true);
        assert!(!kept.hides(&session("-home-u-proj", None)));
        assert!(kept.hides(&session("-home-u-proj", Some(4))));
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
