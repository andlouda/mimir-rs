//! Panes in which a question of Mimir's own checking hook may stand that the
//! core heard nothing of, because lines of the hooks never reached it
//! (`docs/SPEC.md`, "Der Agent fragt gerade selbst etwas"; findings M1 and M2
//! of the review of `w-sec2`).
//!
//! What the core knows of such a question it knows from lines: the check, the
//! last word of the hook, the event of the dialog. Two things take all three
//! at once:
//!
//! - Lines were turned away unread at a limit. The hook then asks (`rate`),
//!   and its other lines meet the same full socket. The core knows only that
//!   lines were lost: of one pane, or of any on that socket.
//! - A pane came back to a tmux session on a host that ran before this pane.
//!   What stood there then is known to nobody.
//!
//! Such a pane is in doubt: no Enter of a client goes to an agent there
//! without the user. It ends where no question of before can stand any more
//! ([`State::doubt_heard`]), and in a pane whose agent reports nothing with
//! the Enter the pane took ([`State::doubt_is_answered`]): while the doubt
//! holds that Enter has the user's yes or is the user's own.
//!
//! And on a host there is a third moment. Claude Code shows its dialog while
//! the hook that tells of it still runs (seen with 2.1.358 on 1 January
//! 2027), and the scripts there do not say their last word: between the
//! dialog and the line about it the core knows of nothing. What it does know
//! by then is that the call began, for Claude Code waits for every hook of
//! that event before it asks. So for as long as the hooks may take
//! ([`HOOKS_TAKE`]) a call of a checked tool that began leaves the pane in
//! doubt ([`State::call_on_a_host_heard`]).
//!
//! It only ever has Mimir ask once more, and says nothing about who is in
//! front: a shell at its prompt has no dialog.

use std::time::{Duration, Instant};

use mimir_proto::{AgentEvent, AgentEventKind, PaneId};

use super::agent_state::is_checked_tool;
use super::State;

/// The core hears of lost lines at most once a second
/// (`hook_server::Losses`, `remote_hooks::limits`): after a loss it was told
/// of, more may be lost for so long without a word.
pub(crate) const UNTOLD: Duration = Duration::from_secs(1);

/// How long after the beginning of a call the line about its dialog may come:
/// the checking hook has five seconds and two to end (`guard::CHECK_SHELL`),
/// and the line has to come over the connection.
const HOOKS_TAKE: Duration = Duration::from_secs(10);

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
        let begun = self.agent_more.begun.get(&pane);
        if begun.is_some_and(|begun| begun.elapsed() <= HOOKS_TAKE) {
            return true;
        }
        match self.agent_more.doubt.get(&pane) {
            None => false,
            Some(Doubt::Lost(_)) => true,
            // Asked now and not when the pane came: what stands in the
            // settings of the host is read once it is connected.
            Some(Doubt::CameBack) => self
                .pane_hosts
                .get(&pane)
                .is_some_and(|host| host.hooks_wanted() && host.may_check()),
        }
    }

    /// An event of an agent in a pane, for the dialog that may stand before
    /// the core hears of it: a call of a checked tool began on a host where a
    /// hook of Mimir's may check, or no call is open any more.
    pub(super) fn call_on_a_host_heard(&mut self, pane: PaneId, event: &AgentEvent) {
        let may_check = |state: &Self| {
            let host = state.pane_hosts.get(&pane);
            host.is_some_and(|host| host.may_check())
        };
        match event.kind {
            AgentEventKind::CallBegan if is_checked_tool(event) && may_check(self) => {
                self.agent_more.begun.insert(pane, Instant::now());
            }
            AgentEventKind::CallEnded | AgentEventKind::CallFailed => {
                let kept = self.hook_states.get(&pane);
                if kept.is_none_or(|kept| kept.calls_that_may_ask() == 0) {
                    self.agent_more.begun.remove(&pane);
                }
            }
            AgentEventKind::Prompt | AgentEventKind::TurnEnded | AgentEventKind::Idle => {
                self.agent_more.begun.remove(&pane);
            }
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

    /// Connections of hooks of this machine were turned away unread: whose
    /// they were is not known, so any pane here may miss a line.
    pub(super) fn local_lines_lost(&mut self) {
        let here = self.panes.keys().copied();
        let here: Vec<PaneId> = here
            .filter(|pane| !self.pane_hosts.contains_key(pane))
            .collect();
        self.lines_put_in_doubt(here);
    }

    /// A pane on a host is about to enter a session; `ran`: it was there
    /// before.
    pub(super) fn came_back(&mut self, pane: PaneId, ran: bool) {
        if ran {
            self.agent_more.doubt.insert(pane, Doubt::CameBack);
        }
    }

    /// An event of the agent the pane is known for: with its next prompt, the
    /// end of its turn or its idling no question of before stands.
    pub(super) fn doubt_heard(&mut self, pane: PaneId, event: &AgentEvent) {
        let ends = matches!(
            event.kind,
            AgentEventKind::Prompt | AgentEventKind::TurnEnded | AgentEventKind::Idle
        );
        if ends {
            self.end_doubt(pane);
        }
    }

    /// Whether input with an Enter ends the doubt: only where no event will.
    pub(super) fn enter_ends_doubt(&self, pane: PaneId, bytes: &[u8]) -> bool {
        self.agent_more.doubt.contains_key(&pane)
            && !self.hook_states.contains_key(&pane)
            && !self.agent_more.checked.contains(&pane)
            && bytes.contains(&b'\r')
    }

    /// The pane took the Enter of [`State::enter_ends_doubt`].
    pub(super) fn doubt_is_answered(&mut self, pane: PaneId) {
        self.end_doubt(pane);
    }

    /// Not right after a loss: more may be lost by then, untold.
    fn end_doubt(&mut self, pane: PaneId) {
        let is_fresh = matches!(
            self.agent_more.doubt.get(&pane),
            Some(Doubt::Lost(last)) if last.elapsed() <= UNTOLD
        );
        if !is_fresh {
            self.agent_more.doubt.remove(&pane);
        }
    }
}
