//! Panes in which a question of Mimir's own checking hook may stand that the
//! core does not know of, and what ends that and a question it does know of
//! (`docs/SPEC.md`, "Der Agent fragt gerade selbst etwas"; findings M1 to M4
//! of the review of `c481c9e0..9d07e04f`, and those of the three before it).
//!
//! **The rule.** After anything that makes the core unsure whether a question
//! of Mimir's hook stands in a pane, a client's Enter to the agent of that
//! pane is asked of the user. Only positive evidence from the kept session
//! ends that; nothing a client does, and no passing of time.
//!
//! What makes it unsure:
//!
//! - **A line of a hook was lost** ([`Why::Lost`]): turned away at a limit,
//!   not read or not readable, from a sender nobody can place, or dropped
//!   because the log could not be written; or the socket of the hooks is not
//!   where the hooks look for it ([`crate::hook_server::SocketWatch`]).
//! - **The pane came back to a session that ran before it**
//!   ([`Why::CameBack`]): what stood there then is known to nobody.
//! - **What was known of a question is known no more** ([`Why::Unproven`]):
//!   its session began or ended, another agent was found in the pane, or the
//!   user pressed a key that may have answered it.
//! - **A call of a checked tool is open** ([`super::checked_calls`]).
//! - **The program of a checking hook of this machine was not there**
//!   ([`State::checker_was_silent`]): the shell around it asked, and nobody
//!   told. Its return ends no dialog.
//! - **Checking hooks may ask and cannot tell Mimir anything**: on a host
//!   ([`SshHost::checks_unheard`]), or here in a run without their socket. That
//!   they are heard again, or are gone, says nothing of what they asked before.
//!
//! # What ends it
//!
//! **The agent at rest** ([`AgentEvent::at_rest`]): its turn ended and it says
//! itself that no subagent is left, or that it sits idle. Seen with Claude Code
//! 2.1.358 on 1 January 2027 (`docs/PROBE-RESULTS.md`): neither comes while
//! any dialog stands. It counts for what is older than the last prompt of the
//! user's ([`State::users_prompt`]): a program in the pane can forge the
//! event, and not the Enter of the user. On this machine the process that says
//! it must be the one that took that prompt, and the one that was in front of
//! the pane when it took that Enter ([`State::agent_got_the_enter`]): a second
//! one that goes on with the same session in another window names the same
//! session (`claude -p --resume <id>`, seen on 1 January 2027), and one that is
//! started again and again says "prompt" within any five seconds (finding L2 of
//! the review of `0f95595d..bd596304`). A process is its number and its start;
//! one nobody can name is not that one. And it ends nothing while a question
//! for a permission was known to be open when it came.
//!
//! **The Claude Code of a call is gone.** Its dialog went with it
//! ([`super::checked_calls`]).
//!
//! **No prompt and no Enter ends anything.** What is typed while a dialog
//! stands goes into the input line of the agent, its Enter sends it, and the
//! dialog stands on. Three versions of this rule took the prompt for the
//! evidence.
//!
//! One exception, without evidence: where the settings of this machine hold no
//! hook that reports ([`super::hooks_here`]) nobody will ever tell. There the
//! Enter with the user's word ends the doubt by itself.
//!
//! All of it only ever has Mimir ask once more, and says nothing about who
//! is in front: a shell at its prompt has no dialog. An agent that runs no hook
//! of Mimir's has none either, and is held only until the user's next Enter
//! ([`State::holds_back`]).
//!
//! [`SshHost::checks_unheard`]: crate::ssh::SshHost::checks_unheard

use std::time::{Duration, Instant};

use mimir_proto::{AgentEvent, AgentEventKind, AgentProgram, PaneId, WaitsFor};

use super::agent_state::is_checked_tool;
use super::State;
use crate::lineage::ProcessId;

/// The core hears of lost lines at most once a second
/// (`hook_server::Losses`, `remote_hooks::limits`): after a loss it was told
/// of, more may be lost for so long without a word.
pub(crate) const UNTOLD: Duration = Duration::from_secs(1);

/// How long after the pane took the user's Enter the event of their prompt
/// may come: the hook has to start, and over SSH its line has to travel. One
/// that comes later is taken for one the agent sent for itself, and Mimir
/// asks once more. (One typed while the agent works comes at once as well.)
const PROMPT_FOLLOWS: Duration = Duration::from_secs(5);

/// Why a pane is in doubt.
#[derive(Debug, Clone, Copy)]
pub(super) enum Why {
    /// Lines that may be its own were lost.
    Lost,
    /// Its session ran before the pane did. `checks`: Mimir's hook was seen to
    /// check on its host since, and to report: then the doubt stays whatever
    /// the settings there say later, for they end no dialog that stands.
    CameBack { checks: bool },
    /// A question stood, and nobody can say whether it still does.
    Unproven,
}

/// A pane in doubt.
#[derive(Debug, Clone, Copy)]
pub(super) struct Doubt {
    why: Why,
    /// What a prompt has to be younger than to count against it. After a loss
    /// more may be lost for a while, untold.
    since: Instant,
}

/// The last prompt of the user's, as far as it is known to be theirs.
#[derive(Debug, Clone, Copy)]
pub(super) struct Prompted {
    /// When the pane took the Enter that sent it off.
    at: Instant,
    /// The number of that Enter.
    enter: u64,
    /// The Claude Code that said it took a prompt.
    took_it: Option<ProcessId>,
}

/// Whether Mimir's checking hook can run in this agent at all.
pub(super) fn runs_checks(program: AgentProgram) -> bool {
    mimir_agents::adapters()
        .iter()
        .any(|adapter| adapter.program() == program && adapter.abilities().checks)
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
        let host = self.pane_hosts.get(&pane);
        if self.open_call_holds(pane) || host.is_some_and(|host| host.checks_unheard()) {
            return true;
        }
        // The hooks of this machine ask by their own rules where they find no
        // socket, and nobody hears of it.
        (host.is_none() && self.hook_socket.is_none()) || self.doubted_since(pane).is_some()
    }

    /// Since when this pane is in doubt, if it is.
    pub(super) fn doubted_since(&self, pane: PaneId) -> Option<Instant> {
        let host = self.pane_hosts.get(&pane);
        let doubt = self.agent_more.doubt.get(&pane)?;
        let holds = match doubt.why {
            Why::Lost | Why::Unproven => true,
            Why::CameBack { checks: true } => true,
            Why::CameBack { checks: false } => {
                host.is_none_or(|host| host.hooks_wanted() && host.may_check())
            }
        };
        holds.then_some(doubt.since)
    }

    /// Keeps what is known now of the checking hook on the host of a pane
    /// (finding L4 of the review of `9d07e04f..0f95595d`): it may be taken out
    /// of the settings, or be heard again, while a dialog stands of which
    /// nobody told. Asked with every event of the pane, every round and before
    /// every look at who is in front. Here it is the calls of a Claude
    /// Code that is gone that are looked at.
    pub(super) fn keep_what_checks(&mut self, pane: PaneId) {
        let Some(host) = self.pane_hosts.get(&pane).map(std::sync::Arc::clone) else {
            if let Some(calls) = self.agent_more.calls.get_mut(&pane) {
                calls.makers_are_gone(ProcessId::still_runs);
            }
            return;
        };
        if host.checks_unheard() {
            self.unproven(pane, Instant::now());
        }
        if let Some(doubt) = self.agent_more.doubt.get_mut(&pane) {
            if let Why::CameBack { checks } = &mut doubt.why {
                *checks |= host.hooks_wanted() && host.is_known_to_check();
            }
        }
    }

    /// The same for every pane on a host.
    pub(super) fn keep_what_hosts_check(&mut self) {
        let there: Vec<PaneId> = self.pane_hosts.keys().copied().collect();
        for pane in there {
            self.keep_what_checks(pane);
        }
    }

    /// Whether Mimir's hook may check in this pane, as far as is known now.
    fn may_check(&self, pane: PaneId) -> bool {
        match self.pane_hosts.get(&pane) {
            Some(host) => host.may_check(),
            None => self.agent_more.checked.contains(&pane),
        }
    }

    /// Whether a call is open in this pane that holds the Enter: one of which a
    /// question of the hook may come, where it checks or did when the call
    /// began.
    fn open_call_holds(&self, pane: PaneId) -> bool {
        let calls = self.agent_more.calls.get(&pane);
        calls.is_some_and(|calls| calls.may_ask(self.may_check(pane)))
    }

    /// Whether what may stand in this pane holds an Enter for this program.
    ///
    /// One that runs no hook of Mimir's ([`runs_checks`]) has no dialog of it,
    /// and nobody will ever tell that it is at rest. It is held all the same
    /// until the user pressed Enter in the pane: another agent may have sat
    /// there, and the user has looked since. The doubt itself stands on.
    pub(super) fn holds_back(&self, pane: PaneId, program: AgentProgram) -> bool {
        if runs_checks(program) {
            return self.question_in_doubt(pane);
        }
        let host = self.pane_hosts.get(&pane);
        let may_ask = self.open_call_holds(pane) || host.is_some_and(|host| host.checks_unheard());
        let entered = self.agent_more.last_enter.get(&pane);
        let unseen = |since| entered.is_none_or(|entered| *entered <= since);
        may_ask || self.doubted_since(pane).is_some_and(unseen)
    }

    /// An event of an agent in a pane, whoever's it is: a call of a checked
    /// tool that began leaves the pane in doubt.
    pub(super) fn call_began(
        &mut self,
        pane: PaneId,
        event: &AgentEvent,
        maker: Option<ProcessId>,
    ) {
        if event.kind == AgentEventKind::CallBegan && is_checked_tool(event) {
            let checked = self.may_check(pane);
            let calls = self.agent_more.calls.entry(pane).or_default();
            let subagent = event.subagent.as_deref();
            calls.began(event.call.as_deref(), subagent, checked, maker);
        }
    }

    /// An event of the kept session, for its open calls.
    pub(super) fn calls_heard(&mut self, pane: PaneId, event: &AgentEvent) {
        let is_marked = self.own_question_stands(pane);
        if event.kind == AgentEventKind::AsksPermission && is_marked && !event.by_notice {
            let calls = self.agent_more.calls.entry(pane).or_default();
            calls.dialog_told(event.subagent.as_deref());
        }
        let key = self.typed_into.last_key(pane);
        let Some(calls) = self.agent_more.calls.get_mut(&pane) else {
            return;
        };
        match event.kind {
            AgentEventKind::AsksPermission if !event.by_notice => {
                calls.dialog_stands(event.subagent.as_deref());
            }
            AgentEventKind::CallEnded | AgentEventKind::CallFailed => {
                calls.end_is_told(event.call.as_deref(), None, key);
                calls.ended(event.call.as_deref());
            }
            AgentEventKind::SubagentEnded => {
                calls.end_is_told(None, event.subagent.as_deref(), key);
                calls.agent_ended(event.subagent.as_deref());
            }
            _ => {}
        }
    }

    /// Whether a call is open of which a question of the hook may come, if it
    /// checks there at all.
    pub(super) fn has_open_call(&self, pane: PaneId) -> bool {
        let calls = self.agent_more.calls.get(&pane);
        calls.is_some_and(|calls| calls.may_ask(true))
    }

    /// Lines of hooks were lost that may have been about these panes.
    pub(super) fn lines_put_in_doubt(&mut self, panes: impl IntoIterator<Item = PaneId>) {
        let doubt = Doubt {
            why: Why::Lost,
            since: Instant::now() + UNTOLD,
        };
        for pane in panes {
            if self.panes.contains_key(&pane) {
                self.agent_more.doubt.insert(pane, doubt);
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
        self.keep_what_hosts_check();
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
            let doubt = Doubt {
                why: Why::CameBack { checks: false },
                since: Instant::now(),
            };
            self.agent_more.doubt.insert(pane, doubt);
            self.keep_what_checks(pane);
        }
    }

    /// What was known of a question in this pane is known no more: from here on
    /// it is in doubt. `since`: when the question came. What is in doubt
    /// already stays so for its own reason, which is the younger one.
    pub(super) fn unproven(&mut self, pane: PaneId, since: Instant) {
        let doubt = Doubt {
            why: Why::Unproven,
            since: self
                .agent_more
                .doubt
                .get(&pane)
                .map_or(since, |before| before.since.max(since)),
        };
        self.agent_more.doubt.insert(pane, doubt);
    }

    /// The pane took an Enter that the user pressed or said yes to. `enter`:
    /// its number.
    pub(super) fn user_entered(&mut self, pane: PaneId, enter: u64) {
        let now = Instant::now();
        self.agent_more.entered.insert(pane, (now, enter));
        self.agent_more.last_enter.insert(pane, now);
    }

    /// This Claude Code was in front of the pane when it took the user's Enter
    /// of this number. Heard once the system has said it, which may be after
    /// the prompt.
    pub(super) fn agent_got_the_enter(
        &mut self,
        pane: PaneId,
        enter: u64,
        agent: Option<ProcessId>,
    ) {
        if !self.panes.contains_key(&pane) {
            return;
        }
        let more = &mut self.agent_more;
        // The Enter of the last prompt is kept beside those after it: a key that
        // answers a dialog of that prompt says nothing about who took it, and
        // without this no turn with such a key ever came to rest.
        let of_a_prompt = more.prompted.get(&pane).map(|prompt| prompt.enter);
        let sent_last = more.entered.get(&pane).map(|(_, enter)| *enter);
        let known = more.front_at_enter.entry(pane).or_default();
        known.retain(|(known, _)| *known != enter);
        known.push((enter, agent));
        let newest = known.iter().map(|(known, _)| *known).max();
        known.retain(|(known, _)| [of_a_prompt, sent_last, newest].contains(&Some(*known)));
    }

    /// No hook of this machine will ever tell of the Enter of the user's that
    /// the pane took at this moment. `heard`: whose hooks were heard of the
    /// pane when that was looked up.
    pub(super) fn user_entered_unheard(
        &mut self,
        pane: PaneId,
        at: Instant,
        heard: &super::hooks_here::Heard,
    ) {
        // A hook was heard meanwhile, whatever the files say.
        let is_kept = self.hook_states.contains_key(&pane);
        let now = self.agent_more.heard.get(&pane);
        if !is_kept && now.cloned().unwrap_or_default() == *heard {
            self.end_doubt(pane, at);
        }
    }

    /// Whether the pane is in doubt, and nothing is kept of its hooks, so that
    /// perhaps nobody will tell when that is over: then the places are looked
    /// at where a hook could stand ([`super::hooks_here`]). That nothing is
    /// kept is not enough: the end of a session takes it away.
    pub(super) fn may_never_hear(&self, pane: PaneId) -> bool {
        self.agent_more.doubt.contains_key(&pane)
            && !self.pane_hosts.contains_key(&pane)
            && !self.hook_states.contains_key(&pane)
    }

    /// The kept session took a prompt. If it is the one the user's last Enter
    /// sent off, what is older than that Enter may end when the agent is at
    /// rest. One Enter is one prompt. `sender`: the process that took it.
    pub(super) fn users_prompt(
        &mut self,
        pane: PaneId,
        event: &AgentEvent,
        sender: Option<ProcessId>,
    ) {
        if event.self_made {
            return;
        }
        let entered = self.agent_more.entered.remove(&pane);
        if let Some((at, enter)) = entered.filter(|(at, _)| at.elapsed() <= PROMPT_FOLLOWS) {
            let prompted = Prompted {
                at,
                enter,
                took_it: sender,
            };
            self.agent_more.prompted.insert(pane, prompted);
        }
    }

    /// Whether this process is the one the user's prompt went to: it said that
    /// it took one, and it was in front of the pane at that Enter. On a host
    /// nobody names a process.
    fn took_the_prompt(&self, pane: PaneId, prompt: &Prompted, sender: Option<ProcessId>) -> bool {
        if self.pane_hosts.contains_key(&pane) {
            return true;
        }
        let front = self.agent_more.front_at_enter.get(&pane);
        sender.is_some()
            && prompt.took_it == sender
            && front.is_some_and(|known| known.contains(&(prompt.enter, sender)))
    }

    /// The kept session says that nothing of it runs that could ask. Only the
    /// process counts that took the prompt of the user's, and only where no
    /// question for a permission was known to be open when it said so: the
    /// caller has looked, before the event was taken in and cleared it
    /// (findings L5 and L2 of the review of `9d07e04f..0f95595d`, L6 of that of
    /// `0f95595d..bd596304`).
    pub(super) fn agent_rests(&mut self, pane: PaneId, sender: Option<ProcessId>) {
        let Some(prompted) = self.agent_more.prompted.get(&pane).copied() else {
            return;
        };
        if !self.took_the_prompt(pane, &prompted, sender) {
            return;
        }
        let prompt = prompted.at;
        if let Some(calls) = self.agent_more.calls.get_mut(&pane) {
            calls.at_rest(prompt);
        }
        self.end_doubt(pane, prompt);
        let asked = self.agent_more.asked_at.get(&pane);
        if asked.is_some_and(|asked| *asked < prompt) {
            self.question_has_ended(pane);
        }
    }

    /// Whether the hooks told of a question for a permission that is open.
    pub(super) fn permission_is_open(&self, pane: PaneId) -> bool {
        let kept = self.hook_states.get(&pane);
        kept.is_some_and(|kept| kept.calls.asking() == Some(WaitsFor::Permission))
    }

    /// A checking hook may have had the agent of this pane ask so long ago,
    /// without a word to anybody. Whether a question may stand since then.
    pub(super) fn checker_was_silent(&mut self, pane: PaneId, ago: Duration) -> bool {
        let Some(then) = Instant::now().checked_sub(ago) else {
            return true;
        };
        let over = self.agent_more.cleared.get(&pane);
        if !ago.is_zero() && over.is_some_and(|over| *over > then) {
            return false;
        }
        if self.panes.contains_key(&pane) {
            self.unproven(pane, then);
        }
        true
    }

    /// What is older than this moment is over: the agent was at rest after a
    /// prompt of the user's from then, or nobody will ever tell.
    fn end_doubt(&mut self, pane: PaneId, prompt: Instant) {
        self.agent_more.cleared.insert(pane, prompt);
        let doubt = self.agent_more.doubt.get(&pane);
        if doubt.is_some_and(|doubt| doubt.since < prompt) {
            self.agent_more.doubt.remove(&pane);
        }
    }
}
