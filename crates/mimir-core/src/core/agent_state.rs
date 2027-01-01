//! What the core keeps so that the state of an agent stays true: the
//! wiring of the audit `agents-data` (A1, A2, A3, A5) and of finding M4 of
//! the hooks into the core. The rules are in [`crate::hooks::calls`],
//! [`crate::hooks::bound`], [`crate::hooks::reconcile`],
//! [`crate::agent::rounds`] and [`crate::agent::appended`]; here is only
//! where the core calls them.

use std::time::Instant;

use mimir_proto::{AgentEvent, AgentEventKind, PaneChecks, PaneId, Response};
use tokio::sync::oneshot;

use super::{Envelope, State};
use crate::agent;
use crate::hook_server::now_ms;
use crate::hooks;
use crate::input_latch::Stamp;

/// For how long what a round over all panes found serves the questions
/// about one pane: five seconds, a little more than two rounds of the
/// window. After that the host is asked itself again.
const ROUND_SERVES_MS: u64 = 5_000;

/// What the core keeps beside the agents of the panes.
#[derive(Debug, Default)]
pub(super) struct AgentMore {
    /// The questions to the hosts that are under way between rounds.
    turns: agent::rounds::Turns,
    /// The ends of the session files that the panels read, in memory
    /// only; they go with their pane.
    ends: agent::appended::Ends,
    /// When the last round was taken in; 0 before the first.
    round_ended_ms: u64,
    /// The panes the window said are isolated: nothing of their sessions
    /// is kept from one reading to the next (review finding AS-11).
    isolated: std::collections::HashSet<PaneId>,
    /// The panes in which the agent has asked the user something since the
    /// checking hook last said "ask" ([`State::own_question_heard`]).
    own_seen: std::collections::HashSet<PaneId>,
    /// The panes whose agent the checking hook has judged a call of, or
    /// said that it asked about one: Mimir's hook checks there.
    pub(super) checked: std::collections::HashSet<PaneId>,
    /// The calls of checked tools that are open in a pane, and what the hook
    /// of this machine said last of each ([`super::checked_calls`]).
    pub(super) calls: std::collections::HashMap<PaneId, super::checked_calls::CheckedCalls>,
    /// The panes whose agent has told of a dialog itself in this turn: the
    /// notice of one that comes after it is no second dialog.
    dialogs_told: std::collections::HashSet<PaneId>,
    /// When the question of Mimir's hook came that stands in a pane.
    pub(super) asked_at: std::collections::HashMap<PaneId, Instant>,
    /// The panes in which a question may stand that the core heard nothing
    /// of ([`super::question_doubt`]).
    pub(super) doubt: std::collections::HashMap<PaneId, super::question_doubt::Doubt>,
    /// When a pane last took an Enter that the user pressed or said yes to,
    /// until a prompt answers it ([`super::question_doubt`]).
    pub(super) entered: std::collections::HashMap<PaneId, Instant>,
    /// The same, and no prompt takes it away.
    pub(super) last_enter: std::collections::HashMap<PaneId, Instant>,
    /// When the last Enter was pressed of which a prompt came, and the process
    /// that took it, as far as the line says.
    pub(super) prompted: std::collections::HashMap<PaneId, (Instant, Option<u32>)>,
    /// Whose hooks were heard in this run, of each pane here.
    pub(super) heard: std::collections::HashMap<PaneId, super::hooks_here::Heard>,
    /// The panes in which the user pressed a key that may have answered the
    /// one dialog the core knows of, and may not.
    maybe_answered: std::collections::HashSet<PaneId>,
}

/// The rule of a question the core heard of from nobody: a dialog about a
/// checked tool where Mimir's hook checks and no verdict stands for it. The
/// word the shell around the hook asks with when the checker failed.
const UNHEARD: &str = "checker_failed";

impl State {
    /// A round begins: the questions to the hosts it goes on with.
    pub(super) fn round_begins(&self) -> agent::rounds::Turns {
        self.agent_more.turns.clone()
    }

    /// A round found these agents: the hook state of each pane is bound
    /// to the agent process found there, and the state of another process
    /// goes ([`hooks::bound::at_round`]).
    ///
    /// And what the answer says of each agent is set right by what its
    /// hooks say now ([`hooks::reconcile::tell_now`]; review finding
    /// AS-1): the answer may be older than a question the pane shows.
    pub(super) fn round_found(&mut self, found: &mut [agent::InPane]) {
        self.agent_more.round_ended_ms = now_ms();
        self.keep_what_hosts_check();
        for one in found.iter() {
            let began = one.asked_ms;
            let pane = one.agent.pane;
            // The state of another agent's hooks goes with the round
            // ([`hooks::keep_while_told`]).
            let stays = self
                .hook_states
                .get_mut(&pane)
                .filter(|kept| kept.agent == one.agent.kind)
                .is_none_or(|kept| hooks::bound::at_round(kept, one.seen, began));
            if !stays {
                self.hook_states.remove(&pane);
                // Nor will an end of its calls be told. Whether the process
                // that made them is gone is not known: two may run in two
                // windows of one session of tmux.
                if self.has_open_call(pane) {
                    self.unproven(pane, Instant::now());
                }
                self.agent_more.calls.remove(&pane);
            }
        }
        for one in found.iter_mut() {
            let hooked = self.hooked_now(one.agent.pane);
            hooks::reconcile::tell_now(&mut one.agent, hooked, one.remembered.as_ref());
        }
    }

    /// The panes of an answer in which it found no agent although their
    /// hook state began after the question was asked
    /// ([`hooks::bound::born_after`]).
    pub(super) fn answered_too_early(
        &self,
        found: &[agent::InPane],
        answered: &[(PaneId, u64)],
    ) -> Vec<PaneId> {
        hooks::bound::born_after(&self.hook_states, answered)
            .into_iter()
            .filter(|pane| self.panes.contains_key(pane))
            .filter(|pane| found.iter().all(|one| one.agent.pane != *pane))
            .collect()
    }

    /// The agent of a pane nobody answered about, by what its hooks say
    /// now: as the answer before listed it, or, where none did (the agent
    /// is new), as the agent whose hooks they are.
    pub(super) fn listed_from_hooks(&self, pane: PaneId) -> Option<mimir_proto::PaneAgent> {
        let kept = self.hook_states.get(&pane)?;
        match self.last_agents.get(&pane) {
            Some(before) => hooks::told_agent(before, kept),
            None => hooks::told_agent(
                &mimir_proto::PaneAgent {
                    pane,
                    kind: kept.agent,
                    directory: None,
                    state: mimir_proto::AgentState::Unknown,
                    running: None,
                    from_hooks: true,
                    subagents: 0,
                    waits_for: None,
                },
                kept,
            ),
        }
    }

    /// Whether a question stands in this pane, or is about to, that Mimir's
    /// own checking hook made the agent ask (`docs/SPEC.md`, "Der Agent fragt
    /// gerade selbst etwas"): only the user answers that one, in Mimir's
    /// window. What the agent asks of its own is none, and `false` for one
    /// without that hook.
    pub(super) fn own_question_stands(&self, pane: PaneId) -> bool {
        self.check_counts
            .get(&pane)
            .is_some_and(|counts| counts.asking.is_some())
    }

    /// The checking hook has just said "ask": the question comes, and has not
    /// been seen yet.
    pub(super) fn own_question_comes(&mut self, pane: PaneId) {
        self.agent_more.own_seen.remove(&pane);
        self.agent_more.asked_at.insert(pane, Instant::now());
    }

    /// An event of a pane, already taken into its hook state: whether what
    /// the checking hook made the agent ask is over by it.
    ///
    /// The hook does not say which call it judged, so the mark is bound to
    /// none, and it errs to the longer side. Never while a question is open,
    /// and only by an event of the session that was kept before it came, one
    /// that names it where its lines do
    /// ([`hooks::HookState::is_of_the_kept`]; `was_kept`). Over
    ///
    /// - with the agent at rest after the user's next prompt
    ///   ([`State::agent_rests`]);
    /// - with the end of the turn and an agent that sits idle, unless calls go
    ///   on or may;
    /// - with the end of a call, if the question was seen and no other call is
    ///   open that may still ask it.
    ///
    /// "No other call" is said by both books: the one a prompt empties and
    /// that takes no word of a hook for an end ([`crate::hooks::calls`]), and
    /// the one that no prompt empties ([`super::checked_calls`]). Where the
    /// question named no call and was not seen, a doubt takes its place:
    /// its call may not have been told yet. (Finding M1 of the review of
    /// `9d07e04f..0f95595d`: with one book less, a second hook that asks
    /// nothing took the question of the first away.)
    ///
    /// A verdict on another call never ends it, nor does a prompt. A session
    /// that begins or ends leaves a doubt in its place: a subagent goes on
    /// into the next one with its dialog, and a client can write `/clear`
    /// (finding M3 of the review of `c481c9e0..9d07e04f`).
    ///
    /// `sender`: the process whose hook it was, where that is known.
    pub(super) fn own_question_heard(
        &mut self,
        pane: PaneId,
        event: &AgentEvent,
        was_kept: bool,
        sender: Option<u32>,
    ) {
        self.keep_what_checks(pane);
        if !self.pane_hosts.contains_key(&pane) {
            self.agent_more.heard.entry(pane).or_default().note(sender);
        }
        // First whether this very event is a question the core was told of
        // by nobody: it stands from here on. Also where the event is of
        // another session than the one the pane is known for: an agent that
        // was started again in the pane is another one for minutes (finding
        // M1 of the review of `w-sec2`). This look only makes it stricter.
        self.dialog_unheard_of(pane, event);
        self.call_began(pane, event);
        if self.session_changed(pane, event) {
            if self.own_question_stands(pane) {
                self.own_question_in_doubt(pane);
            }
            return;
        }
        if !was_kept {
            return;
        }
        if event.kind == AgentEventKind::Prompt {
            self.users_prompt(pane, event, sender);
        }
        self.calls_heard(pane, event);
        if event.at_rest {
            self.agent_rests(pane, sender);
        }
        if !self.own_question_stands(pane) {
            return;
        }
        if event.kind.asks_the_user() {
            if event.kind == AgentEventKind::AsksPermission {
                self.agent_more.own_seen.insert(pane);
            }
            return;
        }
        let seen = self.agent_more.own_seen.contains(&pane);
        let may_end = match event.kind {
            AgentEventKind::TurnEnded | AgentEventKind::Idle => true,
            AgentEventKind::CallEnded
            | AgentEventKind::CallFailed
            | AgentEventKind::SubagentEnded => seen,
            AgentEventKind::Prompt
            | AgentEventKind::SessionBegan
            | AgentEventKind::SessionWentOn
            | AgentEventKind::SessionEnded
            | AgentEventKind::CallBegan
            | AgentEventKind::AsksPermission
            | AgentEventKind::AsksInput
            | AgentEventKind::OtherNotice
            | AgentEventKind::SubagentBegan
            | AgentEventKind::HistoryShortens => false,
        };
        // By both books of calls.
        let none_open = !self.has_open_call(pane)
            && self.hook_states.get(&pane).is_some_and(|kept| {
                !kept.asks_the_user()
                    && kept.calls_that_may_ask() == 0
                    && kept.calls.are_all_known()
            });
        if !(may_end && none_open) {
            return;
        }
        let calls = self.agent_more.calls.get(&pane);
        if !seen && calls.is_some_and(super::checked_calls::CheckedCalls::has_unnamed) {
            self.own_question_in_doubt(pane);
        } else {
            self.question_has_ended(pane);
        }
    }

    /// The question that was known is over, and there is evidence for it.
    pub(super) fn question_has_ended(&mut self, pane: PaneId) {
        self.own_question_is_over(pane);
        if let Some(calls) = self.agent_more.calls.get_mut(&pane) {
            calls.question_is_over();
        }
    }

    /// Whether the session kept of a pane began or ended with this event. Not
    /// for one that a program of the agent's started itself.
    fn session_changed(&self, pane: PaneId, event: &AgentEvent) -> bool {
        let kept = self.hook_states.get(&pane);
        match event.kind {
            AgentEventKind::SessionEnded => kept.is_none(),
            AgentEventKind::SessionBegan => kept.is_none_or(|kept| kept.is_of_the_kept(event)),
            _ => false,
        }
    }

    /// The mark of a question goes, and what it stood for does not: the Enter
    /// is the user's until the agent is at rest.
    fn own_question_in_doubt(&mut self, pane: PaneId) {
        let asked = self.agent_more.asked_at.get(&pane).copied();
        self.own_question_is_over(pane);
        // Its call holds the Enter as well, and ends sooner. Nothing else does
        // in its place: a doubt from before is over by a prompt that is older
        // than this question, and what holds a whole host ends by itself
        // (finding L3 of the review of `9d07e04f..0f95595d`).
        if !self.has_open_call(pane) || self.agent_more.doubt.contains_key(&pane) {
            self.unproven(pane, asked.unwrap_or_else(Instant::now));
        }
    }

    /// The checking hook judged a call of the agent of this pane. What the
    /// core said to that is not what Claude Code gets: a question may still
    /// come of it, until the hook says its last word
    /// ([`State::hook_settled`]).
    pub(super) fn check_heard(&mut self, pane: PaneId) {
        self.agent_more.checked.insert(pane);
    }

    /// The core judged a call, and the last word of that hook has not come yet.
    /// On a host it never does, and nothing there says the opposite either.
    pub(super) fn last_word_is_awaited(&mut self, pane: PaneId, asks: bool) {
        if self.pane_hosts.contains_key(&pane) {
            return;
        }
        let calls = self.agent_more.calls.entry(pane).or_default();
        match asks {
            true => calls.judged_ask(),
            false => calls.judged_no_ask(),
        }
    }

    /// The checking hook of this machine says that its last word on this call
    /// of the agent of a pane is no question: a dialog about it is the
    /// agent's own, unless another hook asked about it.
    pub(super) fn hook_settled(&mut self, pane: PaneId, call: &str) {
        if !self.panes.contains_key(&pane) || self.pane_hosts.contains_key(&pane) {
            return;
        }
        self.agent_more.checked.insert(pane);
        self.agent_more.calls.entry(pane).or_default().settled(call);
    }

    /// The checking hook says that its last word on a call is a question,
    /// by whichever way it came to it: the question is Mimir's own from here
    /// on, as if the core had judged so itself (finding M1 of the review of
    /// `d5067bfd..52146341`). The rule of a question that stands already
    /// stays. Whether the question is news to the core. `call`: which call it
    /// asked about, where it said so.
    pub(super) fn hook_asked(&mut self, pane: PaneId, rule: &str, call: Option<&str>) -> bool {
        if !self.panes.contains_key(&pane) {
            return true;
        }
        self.agent_more.checked.insert(pane);
        if call.is_some() || !self.pane_hosts.contains_key(&pane) {
            self.agent_more.calls.entry(pane).or_default().asked(call);
        }
        let counts = self
            .check_counts
            .entry(pane)
            .or_insert_with(|| no_checks(pane));
        let is_news = counts.asking.is_none();
        if is_news {
            counts.asked = counts.asked.saturating_add(1);
            counts.asking = Some(rule.to_owned());
        }
        self.own_question_comes(pane);
        is_news
    }

    /// An event of the agent of a pane, for the question nobody told the
    /// core of (`docs/SPEC.md`, "Der Agent fragt gerade selbst etwas",
    /// "Woher der Kern von der Frage weiß"; finding M1 of the review of
    /// `d5067bfd..52146341`).
    ///
    /// Where Mimir's hook checks, a dialog about a checked tool is the
    /// agent's own only if the hook said last, of every open call it may be
    /// about, that it asks nothing ([`State::hook_settled`]). Otherwise the
    /// hook may have asked and the core did not hear of it (it died, was
    /// ended, or never reached the core), and only the user answers. On an
    /// SSH host the scripts of the hook do not say their
    /// last word, and their own rules may ask where the core said nothing,
    /// also before they ask the core for the first time: there every such
    /// dialog is Mimir's, whether or not a check was heard of, unless the
    /// core knows that no hook of Mimir's checks there
    /// ([`crate::ssh::SshHost::may_check`]; finding M1 of the review of
    /// `w-sec2`).
    ///
    /// A notice of a dialog the agent told of itself is no second one; a
    /// notice that is the first word of a dialog counts like it. A dialog
    /// about a tool the hook is not asked about is the agent's own.
    fn dialog_unheard_of(&mut self, pane: PaneId, event: &AgentEvent) {
        // A dialog is told, or what stood is over: what the user pressed
        // before says nothing of it.
        let answers_nothing_new = matches!(
            event.kind,
            AgentEventKind::CallBegan
                | AgentEventKind::CallEnded
                | AgentEventKind::CallFailed
                | AgentEventKind::OtherNotice
                | AgentEventKind::SubagentBegan
                | AgentEventKind::SubagentEnded
                | AgentEventKind::HistoryShortens
        );
        if !answers_nothing_new {
            self.agent_more.maybe_answered.remove(&pane);
        }
        match event.kind {
            AgentEventKind::AsksPermission
                if !event.by_notice || !self.agent_more.dialogs_told.contains(&pane) =>
            {
                self.agent_more.dialogs_told.insert(pane);
                let whose = (!event.by_notice).then_some(event.subagent.as_deref());
                let is_checked_tool = is_checked_tool(event);
                let was_checked = self.agent_more.checked.contains(&pane);
                let may_be_mimirs = match self.pane_hosts.get(&pane) {
                    Some(host) => was_checked || host.may_check(),
                    None => {
                        let calls = self.agent_more.calls.get_mut(&pane);
                        let is_own = is_checked_tool
                            && calls.is_some_and(|calls| calls.dialog_is_the_agents_own(whose));
                        was_checked && !is_own
                    }
                };
                let is_unheard =
                    is_checked_tool && may_be_mimirs && !self.own_question_stands(pane);
                if is_unheard {
                    let counts = self
                        .check_counts
                        .entry(pane)
                        .or_insert_with(|| no_checks(pane));
                    counts.asked = counts.asked.saturating_add(1);
                    counts.asking = Some(UNHEARD.to_owned());
                    self.own_question_comes(pane);
                }
            }
            // What a notice says from here on may be a dialog of its own.
            AgentEventKind::Prompt
            | AgentEventKind::SessionBegan
            | AgentEventKind::SessionWentOn
            | AgentEventKind::SessionEnded
            | AgentEventKind::Idle
            | AgentEventKind::TurnEnded => {
                self.agent_more.dialogs_told.remove(&pane);
            }
            AgentEventKind::AsksPermission
            | AgentEventKind::CallBegan
            | AgentEventKind::CallEnded
            | AgentEventKind::CallFailed
            | AgentEventKind::AsksInput
            | AgentEventKind::OtherNotice
            | AgentEventKind::SubagentBegan
            | AgentEventKind::SubagentEnded
            | AgentEventKind::HistoryShortens => {}
        }
    }

    pub(super) fn own_question_is_over(&mut self, pane: PaneId) {
        self.agent_more.own_seen.remove(&pane);
        self.agent_more.asked_at.remove(&pane);
        if let Some(counts) = self.check_counts.get_mut(&pane) {
            counts.asking = None;
        }
    }

    /// What the hooks of a pane say now, for a round
    /// ([`hooks::reconcile::seen_at`]).
    pub(super) fn hooked_now(&self, pane: PaneId) -> Option<agent::Hooked> {
        let kept = self.hook_states.get(&pane)?;
        hooks::reconcile::seen_at(kept, now_ms())
    }

    /// What the core knows beside the question about one pane: where the
    /// end of its session is kept, and what the last round found in it
    /// while that is fresh.
    pub(super) fn agent_about(&self, pane: PaneId) -> agent::About {
        let fresh = self.agent_more.round_ended_ms > 0
            && now_ms().saturating_sub(self.agent_more.round_ended_ms) <= ROUND_SERVES_MS;
        let saw = self
            .last_agents
            .get(&pane)
            .filter(|_| fresh)
            .map(|agent| agent::RoundSaw {
                kind: agent.kind,
                directory: agent.directory.clone(),
                remembered: self.agent_states.get(&pane).cloned(),
            });
        // Of an isolated pane no end of a session is kept: its panel reads
        // the whole end every time.
        let kept = !self.agent_more.isolated.contains(&pane);
        agent::About {
            ends: kept.then(|| (pane, self.agent_more.ends.clone())),
            saw,
        }
    }

    /// The window isolated a pane or lifted its isolation. What was kept
    /// of the session of a pane that is isolated now is wiped at once.
    pub(super) fn pane_isolated(&mut self, pane: PaneId, isolated: bool) {
        if isolated {
            self.agent_more.isolated.insert(pane);
            self.forget_agent_more(pane);
            // What its agent had held stays, for the user alone: no AI
            // client answers for an isolated pane (`held_calls`; the owner's
            // decision of 1 January 2027).
            self.keep_held_for_the_user(pane);
        } else {
            self.agent_more.isolated.remove(&pane);
        }
    }

    /// A prompt of the user came for a pane: the count of its lost lines
    /// starts anew, with the doubt about its state (review finding AS-14:
    /// a tag that never goes is one nobody reads).
    pub(super) fn lost_lines_healed(&mut self, pane: PaneId, event: &mimir_proto::AgentEvent) {
        if event.kind != mimir_proto::AgentEventKind::Prompt {
            return;
        }
        if let Some(counts) = self.check_counts.get_mut(&pane) {
            counts.lost_lines = 0;
        }
    }

    /// Nothing of the session of a pane stays kept.
    pub(super) fn forget_agent_more(&mut self, pane: PaneId) {
        if let Ok(mut ends) = self.agent_more.ends.lock() {
            ends.forget(pane);
        }
    }

    /// A pane is gone: nothing about it stays.
    pub(super) fn pane_gone(&mut self, pane: PaneId) {
        self.forget_agent_more(pane);
        self.agent_more.isolated.remove(&pane);
        self.agent_more.own_seen.remove(&pane);
        self.agent_more.checked.remove(&pane);
        self.agent_more.calls.remove(&pane);
        self.agent_more.dialogs_told.remove(&pane);
        self.agent_more.doubt.remove(&pane);
        self.agent_more.entered.remove(&pane);
        self.agent_more.prompted.remove(&pane);
        self.agent_more.last_enter.remove(&pane);
        self.agent_more.asked_at.remove(&pane);
        self.agent_more.heard.remove(&pane);
        self.agent_more.maybe_answered.remove(&pane);
    }

    /// Input is on its way to a pane. If it holds what answers a question
    /// of Claude Code and the pane waits for one, the answer of the pane is
    /// watched: only once the pane has taken the bytes does the core hear
    /// of the answer ([`Envelope::AnswerDelivered`]; review finding AS-5:
    /// a pane whose queue has no room or whose connection hangs has
    /// answered nothing). Gives back where the pane is to send its answer.
    /// The same for an Enter that has the user's word, where a question of
    /// Mimir's hook may stand ([`super::question_doubt`]).
    pub(super) fn answer_watched(
        &self,
        pane: PaneId,
        bytes: &[u8],
        stamp: Stamp,
        reply: oneshot::Sender<Response>,
    ) -> oneshot::Sender<Response> {
        // While a question is the user's alone, what a client puts in on its
        // own answers nothing: it went to another program of that terminal.
        let is_the_users = stamp.has_the_users_word();
        let is_kept = self.enter_is_the_users(pane);
        let keys = self
            .hook_states
            .get(&pane)
            .filter(|_| is_the_users || !is_kept)
            .filter(|kept| kept.calls.asking().is_some())
            .map(|kept| kept.keys_of(bytes))
            .unwrap_or_default();
        // One that answers a dialog the core knows of sends off no prompt,
        // unless a key before it may have answered that one.
        let answers =
            self.permission_is_open(pane) && !self.agent_more.maybe_answered.contains(&pane);
        let enter = is_the_users && is_kept && is_enter(bytes) && !answers;
        if !keys.any() && !keys.may_end_a_permission && !enter {
            return reply;
        }
        // Where no hook is heard: whether one could be.
        let heard = self
            .agent_more
            .heard
            .get(&pane)
            .cloned()
            .unwrap_or_default();
        let look = (enter && self.may_never_hear(pane))
            .then(|| {
                super::hooks_here::Look::at(&self.options, self.agent_root(pane)?, heard.clone())
            })
            .flatten();
        let (taken, answer) = oneshot::channel();
        let back = self.back.clone();
        tokio::spawn(async move {
            // A pane that is gone answers nothing, and nobody is told.
            let Ok(response) = answer.await else {
                return;
            };
            // The asker has its answer first: the queue of the core must
            // not hold it up (review finding AS2-9). "Taken" means written
            // to the terminal of the pane, not arrived on a host.
            let taken = !matches!(response, Response::Error { .. });
            let _ = reply.send(response);
            if taken {
                let at = Instant::now();
                let answer = Envelope::AnswerDelivered {
                    pane,
                    keys,
                    is_the_users,
                    enter,
                };
                let unheard = Envelope::NoHookTells { pane, at, heard };
                let look = async {
                    match look {
                        Some(look) => look.finds_none().await,
                        None => false,
                    }
                };
                tell_of_an_enter(&back, answer, look, unheard).await;
            }
        });
        taken
    }

    /// A pane has taken input that answers a question of Claude Code: the
    /// wait of that pane for it is over ([`hooks::calls`]). A question of
    /// Mimir's hook only with the user's word: what a client puts in on its
    /// own may go to another program of the same terminal (a command in
    /// another window of tmux). And even then the window only stops saying
    /// that Mimir asks: the key may have sent off a line typed beside the
    /// dialog, so the Enter of a client stays with the user until the call is
    /// over, or the agent at rest.
    pub(super) fn answer_seen(
        &mut self,
        pane: PaneId,
        keys: mimir_agents::AnswerKeys,
        is_the_users: bool,
    ) {
        let Some(kept) = self.hook_states.get_mut(&pane) else {
            return;
        };
        // With a second question behind it, the next Enter may answer that one.
        if is_the_users && keys.may_end_a_permission && kept.calls.count_of_asks() == 1 {
            self.agent_more.maybe_answered.insert(pane);
        }
        let answered = kept.answer_seen(keys);
        // The one call that is open was the one that asked: it runs now, and
        // may run for long. With a second one open nobody can tell.
        let was_it = answered && !kept.asks_the_user() && kept.calls_that_may_ask() <= 1;
        if is_the_users && was_it && self.agent_more.own_seen.contains(&pane) {
            self.own_question_in_doubt(pane);
        }
    }

    /// Lines of hooks on the host of this profile were lost to a limit:
    /// one of this pane, or (`None`) lines that were not read, which any
    /// pane of that host may miss. The state of those panes is in doubt
    /// ([`hooks::reconcile::line_lost`]), and a pane that is named counts
    /// its loss for the window.
    pub(super) fn hook_lines_lost(&mut self, profile: &str, pane: Option<PaneId>, lines: u32) {
        let on_host = |state: &State, pane: PaneId| {
            state.panes.contains_key(&pane)
                && state
                    .pane_hosts
                    .get(&pane)
                    .is_some_and(|host| host.profile_id() == profile)
        };
        let panes: Vec<PaneId> = match pane {
            Some(pane) => vec![pane],
            None => self.pane_hosts.keys().copied().collect(),
        };
        for one in panes {
            if !on_host(self, one) {
                continue;
            }
            // Nor does anybody know what the hook asked by them.
            self.lines_put_in_doubt([one]);
            if let Some(kept) = self.hook_states.get_mut(&one) {
                hooks::reconcile::line_lost(kept);
            }
            if pane.is_some() {
                let counts = self
                    .check_counts
                    .entry(one)
                    .or_insert_with(|| no_checks(one));
                counts.lost_lines = counts.lost_lines.saturating_add(lines.max(1));
            }
        }
    }
}

/// Tells the core what a pane took, and then, if the look at the places of the
/// hooks found none, that nobody will tell more. In this order: the prompt that
/// the Enter sent off may be told while the look still goes on, and has to find
/// the Enter there (finding L6 of the review of `9d07e04f..0f95595d`).
async fn tell_of_an_enter(
    back: &tokio::sync::mpsc::WeakSender<Envelope>,
    answer: Envelope,
    finds_none: impl std::future::Future<Output = bool>,
    unheard: Envelope,
) {
    let tell = async |told| {
        if let Some(back) = back.upgrade() {
            let _ = back.send(told).await;
        }
    };
    tell(answer).await;
    if finds_none.await {
        tell(unheard).await;
    }
}

/// Whether these bytes, put in at once, end with a press of Enter: not one
/// with Alt, which makes a new line in the input of Claude Code (finding L7 of
/// the review of `c481c9e0..9d07e04f`).
fn is_enter(bytes: &[u8]) -> bool {
    bytes.ends_with(b"\r") && !bytes.ends_with(b"\x1b\r")
}

/// Whether the checking hook is asked about the tool an event names, or it
/// names none.
pub(super) fn is_checked_tool(event: &AgentEvent) -> bool {
    let tool = event.tool.as_deref();
    tool.is_none_or(|tool| crate::guard::TOOLS.contains(&tool))
}

/// The counts of a pane for which nothing was decided or lost yet.
pub(super) fn no_checks(pane: PaneId) -> PaneChecks {
    PaneChecks {
        pane,
        denied: 0,
        asked: 0,
        rule: None,
        asking: None,
        permission_mode: None,
        lost_lines: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The production change this fails for: the files being read before the
    /// core hears of the Enter.
    #[tokio::test]
    async fn the_core_hears_of_an_enter_before_the_files_are_read() {
        let pane = PaneId(7);
        let (sender, mut told) = tokio::sync::mpsc::channel(4);
        let (release, released) = oneshot::channel();
        let back = sender.downgrade();
        let answer = Envelope::AnswerDelivered {
            pane,
            keys: mimir_agents::AnswerKeys::default(),
            is_the_users: true,
            enter: true,
        };
        let unheard = Envelope::NoHookTells {
            pane,
            at: Instant::now(),
            heard: crate::core::hooks_here::Heard::default(),
        };
        let look = async { released.await.unwrap_or(false) };
        let telling = tell_of_an_enter(&back, answer, look, unheard);
        let hearing = async {
            let first = told.recv().await;
            assert!(matches!(first, Some(Envelope::AnswerDelivered { .. })));
            assert!(told.try_recv().is_err(), "the look still goes on");
            assert!(release.send(true).is_ok());
            let second = told.recv().await;
            assert!(matches!(second, Some(Envelope::NoHookTells { .. })));
        };
        let both = async { tokio::join!(telling, hearing) };
        let both = tokio::time::timeout(std::time::Duration::from_secs(20), both);
        assert!(both.await.is_ok(), "the Enter waited for the look");
    }
}
