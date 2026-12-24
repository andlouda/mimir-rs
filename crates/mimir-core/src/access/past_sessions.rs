//! The earlier sessions of an agent at the gate (`docs/SPEC.md`,
//! "Werkzeuge für frühere Sitzungen" and "Isolierte Panes und frühere
//! Sitzungen"): what `list_agent_sessions` passes on to a client, and which
//! session `resume_agent_session` may resume.
//!
//! Two layers keep a session from clients, in the list and for resuming
//! alike and with the answer a session gets that is not there:
//!
//! - The core, which the window asks as a client, leaves out every session
//!   that ran in an isolated pane (it keeps a record of such panes and
//!   knows their sessions by a keyed fingerprint), every session it cannot
//!   decide yet, and all of them while the vault that holds the key is
//!   locked (`marks_unknown`). The gate knows nothing of those marks.
//! - The gate, here, leaves out every session shown by a pane that is kept
//!   from clients right now (isolated by the user, held back by a seal or
//!   a server profile): the whole session, not only the number of its
//!   pane. It looks after the window has answered, so a pane isolated
//!   meanwhile takes its session along.
//!
//! A client learns that there are sessions beyond the ones it is told
//! (`more`), never how many and never which: one hidden session and five
//! give the same answer (finding RS-10 of the review).
//!
//! `resume_agent_session` resumes only what the list would tell this
//! client right now, and only if the window can show the user the very
//! line that will run: resuming sends that line with Enter, and nobody
//! says yes to a line they have not seen.
//!
//! **Held back.** Until the record of the panes that ran isolated is
//! reviewed again (`docs/SPEC.md`, "`resume_agent_session` ist
//! zurückgehalten"), [`Gate::held_back`] refuses every call of
//! `resume_agent_session`. It is the one guard: everything said above of
//! resuming stands behind it, unchanged, and is what the gate does once
//! the guard goes.
//!
//! Nothing here reads a session file, and no name of a project or id of a
//! session goes into a refusal or the log.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};

use mimir_proto::control::{AgentSessionInfo, RefusalCode, ServerMessage, Tool, THIS_MACHINE};
use mimir_proto::{is_agent_session_id, MAX_PAST_SESSIONS};

use super::{fixed, from_executor, Carried, Gate, Refusal, WRONG_ANSWER};
use crate::audit::is_profile_id;
use crate::host::plain_name;
use crate::pane_name;

/// What `resume_agent_session` is told for a session that is not in the
/// list of its host, and for one that is kept from clients: one sentence
/// for both, so that the two cannot be told apart.
pub(super) const NO_SUCH_SESSION: &str = "There is no such earlier session to resume: \
     list_agent_sessions says which there are on this host.";

/// What every call of `resume_agent_session` is told while the tool is
/// held back. Fixed words: nothing of the call, and nothing of why Mimir
/// cannot decide (the vault is not a client's to know).
pub(super) const RESUME_HELD_BACK: &str = "resume_agent_session is not available yet: \
     the user resumes a session on Mimir's page of sessions.";

/// Whether `resume_agent_session` is open to clients. It is not: the
/// switch is off in every gate the program makes, and nothing in the
/// program turns it on. No file, no entry of the store, no setting, no
/// tool and nothing of the window reaches it; it lives in the memory of
/// one gate and is lost with it.
///
/// It exists so that the open design behind [`Gate::held_back`] stays
/// compiled, checked and tested: a test turns it on for its own gate
/// ([`Gate::open_resume_for_tests`]), and `tests/agent_session_tools.rs`
/// holds that no source of the program calls that.
#[derive(Debug, Default)]
pub(super) struct ResumeSwitch(AtomicBool);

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

/// What `resume_agent_session` is told for a session whose line the window
/// cannot show the user: the core has not read where it ran. The session
/// is one the client was told of, so this tells it nothing new.
pub(super) const NO_LINE_TO_SHOW: &str = "Mimir has not read where this session ran and cannot \
     show the user what would run: the user resumes it on Mimir's page of sessions.";

/// The sessions of a list of the window as a client is told them, and
/// whether there are more than those: the list without every session that
/// a pane of `hidden` shows; "more" if the window counted older ones or
/// anything was left out here. Where the core could not tell which
/// sessions ran isolated (`marks_unknown`), none is told, and nothing is
/// said of more.
pub(super) fn told(
    hidden: &BTreeSet<u64>,
    sessions: Vec<AgentSessionInfo>,
    more: u32,
    marks_unknown: bool,
) -> (Vec<AgentSessionInfo>, bool) {
    if marks_unknown {
        return (Vec::new(), false);
    }
    let listed = sessions.len();
    let told: Vec<AgentSessionInfo> = sessions
        .into_iter()
        .filter(|session| !session.pane.is_some_and(|pane| hidden.contains(&pane)))
        .collect();
    let left_out = told.len() < listed;
    (told, more > 0 || left_out)
}

impl Gate {
    /// THE ONE GUARD. Refuses `resume_agent_session`, always, with
    /// [`RESUME_HELD_BACK`]; every other tool passes. Asked in
    /// `Gate::decide` after access, level and server profile and before
    /// everything else (the form of the call, the entry "allowed", the
    /// window, the question), and once more in `Gate::perform` right
    /// before a call is carried out.
    ///
    /// Before it may go: the record of the panes that ran isolated loses
    /// nothing while the vault is locked (R3-H1), does not outgrow what
    /// the vault takes (R3-H2), marks what changed during an isolation and
    /// not only what the core could attribute (R3-H3), all of it reviewed
    /// again, and the owner says yes (`docs/BLOCKED.md`, "w-resume-4,
    /// Pforte"). To open: let this function answer `Ok(())`, take
    /// `Reason::IsolatedSessions` and its point out of the list of
    /// exceptions, and let the texts for clients say again what the tool
    /// does.
    pub(super) fn held_back(&self, tool: &Tool) -> Result<(), Refusal> {
        match tool {
            Tool::ResumeAgentSession { .. } if !self.resume.0.load(Ordering::SeqCst) => {
                Err(fixed(RefusalCode::Barred, RESUME_HELD_BACK))
            }
            _ => Ok(()),
        }
    }

    /// For tests alone: opens `resume_agent_session` in this one gate, so
    /// that what stands behind [`Gate::held_back`] is tested as it will
    /// work. Nothing in the program calls it, and a test holds that
    /// (`tests/agent_session_tools.rs`,
    /// `nothing_in_the_program_opens_the_tool`).
    #[doc(hidden)]
    pub fn open_resume_for_tests(&self) {
        self.resume.0.store(true, Ordering::SeqCst);
    }

    /// The answer to `list_agent_sessions` out of what the window gave
    /// (`Carried::AgentSessions`; anything else, and a list that names a
    /// session in another form than the one, is no answer). The panes kept
    /// from clients are looked up now, after the window has answered.
    pub(super) fn told_sessions(&self, id: u64, listed: Carried) -> Result<ServerMessage, Refusal> {
        let Carried::AgentSessions {
            connected,
            readable,
            sessions,
            more,
            marks_unknown,
        } = listed
        else {
            return Err(fixed(RefusalCode::Busy, WRONG_ANSWER));
        };
        if !sessions_fit(&sessions) {
            return Err(fixed(RefusalCode::Busy, WRONG_ANSWER));
        }
        let (sessions, more) = told(&self.hidden_panes(), sessions, more, marks_unknown);
        Ok(ServerMessage::AgentSessions {
            id,
            connected,
            readable,
            sessions,
            more,
            marks_unknown,
        })
    }

    /// Whether the session a `resume_agent_session` names is one a client
    /// may resume right now: it is in the list of its host as a client is
    /// told it at this moment ([`told`]), and the window can show the user
    /// the line that will run. The line is asked for in every case, also
    /// for a session a pane shows right now (finding R3-M1): that pane may
    /// be gone by the time the call is carried out, and the window would
    /// then open a pane and send a line nobody saw. Every other tool passes. The window is asked for the
    /// list as for `list_agent_sessions`
    /// ([`super::Executor::agent_sessions`]); an answer that is no list of
    /// sessions is no session.
    ///
    /// A session that is not there, one the core left out (it ran
    /// isolated, it cannot be decided yet, the vault is locked) and one a
    /// pane kept from clients shows get the same refusal.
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
        let missing = || fixed(RefusalCode::Invalid, NO_SUCH_SESSION);
        let listing = self.executor.agent_sessions(profile.clone());
        let listed = listing.await.map_err(from_executor)?;
        let Carried::AgentSessions {
            sessions,
            more,
            marks_unknown,
            ..
        } = listed
        else {
            return Err(missing());
        };
        if !sessions_fit(&sessions) {
            return Err(missing());
        }
        let (sessions, _) = told(&self.hidden_panes(), sessions, more, marks_unknown);
        let there = sessions
            .iter()
            .any(|listed| listed.project == *project && listed.session == *session);
        if !there {
            return Err(missing());
        }
        let named = [profile.clone(), project.clone(), session.clone()];
        if self.executor.shows_resume_line(named).await {
            Ok(())
        } else {
            Err(fixed(RefusalCode::Invalid, NO_LINE_TO_SHOW))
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

    // Fails if `told` keeps the entry of a session that a hidden pane shows
    // and only takes its pane away, or drops a session no hidden pane
    // shows (a machine with an isolated pane would lose its whole list
    // again, which the owner rejected).
    #[test]
    fn only_the_session_a_hidden_pane_shows_is_left_out() {
        let listed = vec![
            session("-a", Some(4)),
            session("-b", Some(5)),
            session("-c", None),
        ];

        let (told_now, more) = told(&hidden(&[4, 9]), listed.clone(), 0, false);

        assert_eq!(told_now, [session("-b", Some(5)), session("-c", None)]);
        assert!(more);
        // No pane is hidden: the list as it is, and nothing more.
        assert_eq!(told(&hidden(&[]), listed.clone(), 0, false), (listed, false));
    }

    // Fails if `told` says how many were left out, in `more` or anywhere
    // (finding RS-10): one hidden session and five give the same answer.
    #[test]
    fn one_hidden_session_and_five_give_the_same_answer() {
        let open = session("-open", None);
        let one = vec![open.clone(), session("-x", Some(1))];
        let mut five = vec![open.clone()];
        five.extend((1..=5).map(|pane| session("-x", Some(pane))));

        let of_one = told(&hidden(&[1]), one, 0, false);
        let of_five = told(&hidden(&[1, 2, 3, 4, 5]), five, 0, false);

        assert_eq!(of_one, of_five);
        assert_eq!(of_one, (vec![open.clone()], true));
        // Older sessions beyond the list say the same "more".
        assert_eq!(told(&hidden(&[]), vec![open.clone()], 7, false), of_one);
    }

    // Fails if `told` passes sessions on although the core could not tell
    // which of them ran isolated (drop the `if marks_unknown`).
    #[test]
    fn while_the_marks_cannot_be_told_no_session_is_told() {
        let listed = vec![session("-a", None), session("-b", Some(5))];
        assert_eq!(told(&hidden(&[]), listed, 3, true), (Vec::new(), false));
    }

    // Fails if the words of the one refusal name the vault, a session or a
    // reason a client is not to know: a client reads them.
    #[test]
    fn the_refusal_of_a_tool_held_back_tells_a_client_nothing_of_the_vault() {
        let words = RESUME_HELD_BACK.to_lowercase();
        for not_for_a_client in ["vault", "lock", "isolat", "mark", "key"] {
            assert!(!words.contains(not_for_a_client), "{not_for_a_client}");
        }
        assert!(!NO_SUCH_SESSION.to_lowercase().contains("vault"));
        assert!(!NO_LINE_TO_SHOW.to_lowercase().contains("vault"));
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
