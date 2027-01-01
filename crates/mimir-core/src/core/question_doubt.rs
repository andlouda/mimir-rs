//! Panes in which a question of Mimir's own checking hook may stand that the
//! core does not know of (`docs/SPEC.md`, "Der Agent fragt gerade selbst
//! etwas"; findings M1 to M3 of the review of `43d38de9..c481c9e0`, and M1
//! and M2 of the review of `w-sec2` before them).
//!
//! **The rule.** After anything that makes the core unsure whether a question
//! of Mimir's hook stands in a pane, a client's Enter to the agent of that
//! pane is asked of the user. Only positive evidence from the kept session
//! ends that; nothing a client does, and no passing of time.
//!
//! What makes it unsure:
//!
//! - **A line of a hook was lost** ([`Doubt::Lost`]): turned away at a limit,
//!   not read or not readable, from a sender nobody can place, or dropped
//!   because the log could not be written; or the socket of the hooks is not
//!   where the hooks look for it ([`crate::hook_server::SocketWatch`]).
//! - **The pane came back to a session that ran before it**
//!   ([`Doubt::CameBack`]): what stood there then is known to nobody.
//! - **A call of a checked tool is open** ([`super::checked_calls`]). Claude
//!   Code shows its dialog before it tells of it (seen with 2.1.358 on 1
//!   January 2027).
//! - **A checking hook stands on a host that cannot tell Mimir anything**
//!   ([`SshHost::checks_unheard`]).
//!
//! What ends the first two is the prompt of the user's: `UserPromptSubmit` of
//! the kept session, right after the pane took an Enter that the user pressed
//! or said yes to ([`State::takes_a_prompt_of_the_users`]). An Enter that the
//! agent takes for a prompt is none that a dialog took, so none stood. That
//! event alone is no evidence: Claude Code sends it for itself whenever a
//! subagent in the background is done, while the dialog of another one stands
//! (seen on the same day). The end of a turn and the notice of an idle agent
//! say nothing of subagents either.
//!
//! In a pane of which no hook was ever heard no such event will come. There
//! the Enter with the user's word ends the doubt by itself.
//!
//! All of it only ever has Mimir ask once more, and says nothing about who
//! is in front: a shell at its prompt has no dialog.
//!
//! [`SshHost::checks_unheard`]: crate::ssh::SshHost::checks_unheard

use std::time::{Duration, Instant};

use mimir_proto::{AgentEvent, AgentEventKind, PaneId};

use super::agent_state::is_checked_tool;
use super::State;

/// The core hears of lost lines at most once a second
/// (`hook_server::Losses`, `remote_hooks::limits`): after a loss it was told
/// of, more may be lost for so long without a word.
pub(crate) const UNTOLD: Duration = Duration::from_secs(1);

/// How long after the pane took the user's Enter the event of their prompt
/// may come: the hook has to start, and over SSH its line has to travel. One
/// that comes later is taken for one the agent sent for itself, and Mimir
/// asks once more.
const PROMPT_FOLLOWS: Duration = Duration::from_secs(5);

/// Why a pane is in doubt.
#[derive(Debug, Clone, Copy)]
pub(super) enum Doubt {
    /// Lines that may be its own were lost, last at this moment.
    Lost(Instant),
    /// Its session ran before the pane did.
    CameBack,
}

impl State {
    /// Whether only the user answers what may stand in this pane: a question
    /// of Mimir's hook that the core knows of, or one it may have missed.
    pub(super) fn enter_is_the_users(&self, pane: PaneId) -> bool {
        self.own_question_stands(pane) || self.question_in_doubt(pane)
    }

    /// Whether a question of Mimir's hook may stand in this pane that the
    /// core heard nothing of.
    pub(super) fn question_in_doubt(&self, pane: PaneId) -> bool {
        let more = &self.agent_more;
        let host = self.pane_hosts.get(&pane);
        // All of it asked now and not when it began: what stands in the
        // settings of a host is read once it is connected.
        let may_check = match host {
            Some(host) => host.may_check(),
            None => more.checked.contains(&pane),
        };
        let has_open_call = more.calls.get(&pane).is_some_and(|calls| calls.may_ask());
        if (may_check && has_open_call) || host.is_some_and(|host| host.checks_unheard()) {
            return true;
        }
        match more.doubt.get(&pane) {
            None => false,
            Some(Doubt::Lost(_)) => true,
            Some(Doubt::CameBack) => match host {
                Some(host) => host.hooks_wanted() && host.may_check(),
                // Without that socket no hook of this machine asks for
                // Mimir.
                None => self.hook_socket.is_some(),
            },
        }
    }

    /// An event of an agent in a pane, whoever's it is: a call of a checked
    /// tool that began leaves the pane in doubt.
    pub(super) fn call_began(&mut self, pane: PaneId, event: &AgentEvent) {
        if event.kind == AgentEventKind::CallBegan && is_checked_tool(event) {
            let calls = self.agent_more.calls.entry(pane).or_default();
            calls.began(event.call.as_deref(), event.subagent.as_deref());
        }
    }

    /// An event of the kept session, for its open calls. `users_prompt`: it
    /// is a prompt of the user's.
    pub(super) fn calls_heard(&mut self, pane: PaneId, event: &AgentEvent, users_prompt: bool) {
        let is_marked = self.own_question_stands(pane);
        let Some(calls) = self.agent_more.calls.get_mut(&pane) else {
            return;
        };
        match event.kind {
            AgentEventKind::CallEnded | AgentEventKind::CallFailed => {
                calls.ended(event.call.as_deref());
            }
            AgentEventKind::SubagentEnded => calls.agent_ended(event.subagent.as_deref()),
            // The mark takes over, where it stands.
            AgentEventKind::AsksPermission if is_marked && !event.by_notice => {
                calls.dialog_told(event.subagent.as_deref());
            }
            // Its subagents may go on into the next session (`/clear`).
            AgentEventKind::SessionBegan | AgentEventKind::SessionEnded => calls.prompted(),
            AgentEventKind::Prompt if users_prompt => calls.prompted(),
            _ => {}
        }
    }

    /// Lines of hooks were lost that may have been about these panes.
    pub(super) fn lines_put_in_doubt(&mut self, panes: impl IntoIterator<Item = PaneId>) {
        let now = Instant::now();
        for pane in panes {
            if self.panes.contains_key(&pane) {
                self.agent_more.doubt.insert(pane, Doubt::Lost(now));
            }
        }
    }

    /// A line of a hook of this machine was lost: one of this pane, or one
    /// nobody can say whose it was (`None`): any pane here may miss it.
    pub(super) fn local_lines_lost(&mut self, pane: Option<PaneId>) {
        let here = self.panes.keys().copied();
        let here: Vec<PaneId> = here
            .filter(|one| pane.is_none_or(|pane| pane == *one))
            .filter(|one| !self.pane_hosts.contains_key(one))
            .collect();
        self.lines_put_in_doubt(here);
    }

    /// Looks whether the hooks of this machine still find the socket of the
    /// core. Where they do not, or did not for a while, they asked by their
    /// own rules and the core heard nothing.
    pub(super) fn look_at_the_hook_socket(&mut self) {
        let was_elsewhere = self
            .hook_watch
            .as_mut()
            .is_some_and(crate::hook_server::SocketWatch::was_elsewhere);
        if was_elsewhere {
            self.local_lines_lost(None);
        }
    }

    /// A pane is about to enter a session; `ran`: it was there before.
    pub(super) fn came_back(&mut self, pane: PaneId, ran: bool) {
        if ran {
            self.agent_more.doubt.insert(pane, Doubt::CameBack);
        }
    }

    /// The pane took an Enter that the user pressed or said yes to.
    pub(super) fn user_entered(&mut self, pane: PaneId) {
        let more = &mut self.agent_more;
        more.entered.insert(pane, Instant::now());
        // Nobody will tell of a prompt where no hook was ever heard.
        if !self.hook_states.contains_key(&pane) && !self.agent_more.checked.contains(&pane) {
            self.end_doubt(pane);
        }
    }

    /// The kept session took a prompt: whether it is the one the user's last
    /// Enter sent off. One Enter is one prompt.
    pub(super) fn takes_a_prompt_of_the_users(&mut self, pane: PaneId) -> bool {
        let entered = self.agent_more.entered.remove(&pane);
        entered.is_some_and(|at| at.elapsed() <= PROMPT_FOLLOWS)
    }

    /// Not right after a loss: more may be lost by then, untold.
    pub(super) fn end_doubt(&mut self, pane: PaneId) {
        let is_fresh = matches!(
            self.agent_more.doubt.get(&pane),
            Some(Doubt::Lost(last)) if last.elapsed() <= UNTOLD
        );
        if !is_fresh {
            self.agent_more.doubt.remove(&pane);
        }
    }
}
