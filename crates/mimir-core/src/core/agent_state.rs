//! What the core keeps so that the state of an agent stays true: the
//! wiring of the audit `agents-data` (A1, A2, A3, A5) and of finding M4 of
//! the hooks into the core. The rules are in [`crate::hooks::calls`],
//! [`crate::hooks::bound`], [`crate::hooks::reconcile`],
//! [`crate::agent::rounds`] and [`crate::agent::appended`]; here is only
//! where the core calls them.

use mimir_proto::{AgentEvent, AgentEventKind, PaneChecks, PaneId, Response};
use tokio::sync::oneshot;

use super::{Envelope, State};
use crate::agent;
use crate::hook_server::now_ms;
use crate::hooks;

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
    /// For how many calls of a pane that may still be open the core counted
    /// "no decision": a dialog about one of those is the agent's own
    /// ([`State::dialog_unheard_of`]).
    let_be: std::collections::HashMap<PaneId, u32>,
    /// The panes whose agent has told of a dialog itself in this turn: the
    /// notice of one that comes after it is no second dialog.
    dialogs_told: std::collections::HashSet<PaneId>,
    /// The panes in which a question may stand that the core heard nothing
    /// of ([`super::question_doubt`]).
    pub(super) doubt: std::collections::HashMap<PaneId, super::question_doubt::Doubt>,
    /// When a call of a checked tool began last in a pane on a host
    /// ([`super::question_doubt`]).
    pub(super) begun: std::collections::HashMap<PaneId, std::time::Instant>,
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
    }

    /// An event of a pane, already taken into its hook state: whether what
    /// the checking hook made the agent ask is over by it.
    ///
    /// The hook does not say which call it judged, so the mark is bound to
    /// none, and it errs to the longer side. Never while a question is open,
    /// nor by an event of an agent that this one started. Over with the next
    /// prompt, a new session and an agent that sits idle; with the end of the
    /// turn, unless calls of subagents go on; and with the end of a call only
    /// if the question was seen and no other call is open that may still ask
    /// it. A verdict on another call never ends it.
    pub(super) fn own_question_heard(&mut self, pane: PaneId, event: &AgentEvent) {
        // First whether this very event is a question the core was told of
        // by nobody: it stands from here on. Also where the event is of
        // another session than the one the pane is known for: an agent that
        // was started again in the pane is another one for minutes (finding
        // M1 of the review of `w-sec2`). This look only makes it stricter.
        self.dialog_unheard_of(pane, event);
        self.call_on_a_host_heard(pane, event);
        let is_of_another = self
            .hook_states
            .get(&pane)
            .is_some_and(|kept| kept.is_of_another(event));
        if is_of_another {
            return;
        }
        self.doubt_heard(pane, event);
        if !self.own_question_stands(pane) {
            return;
        }
        let kept = self.hook_states.get(&pane);
        if event.kind.asks_the_user() {
            if event.kind == AgentEventKind::AsksPermission {
                self.agent_more.own_seen.insert(pane);
            }
            return;
        }
        let seen = self.agent_more.own_seen.contains(&pane);
        let is_over = kept.is_none_or(|kept| {
            let none_open = kept.calls_that_may_ask() == 0;
            !kept.asks_the_user()
                && match event.kind {
                    AgentEventKind::Prompt
                    | AgentEventKind::SessionBegan
                    | AgentEventKind::SessionWentOn
                    | AgentEventKind::SessionEnded
                    | AgentEventKind::Idle => true,
                    AgentEventKind::TurnEnded => none_open,
                    AgentEventKind::CallEnded
                    | AgentEventKind::CallFailed
                    | AgentEventKind::SubagentEnded => seen && none_open,
                    AgentEventKind::CallBegan
                    | AgentEventKind::AsksPermission
                    | AgentEventKind::AsksInput
                    | AgentEventKind::OtherNotice
                    | AgentEventKind::SubagentBegan
                    | AgentEventKind::HistoryShortens => false,
                }
        });
        if is_over {
            self.own_question_is_over(pane);
        }
    }

    /// The checking hook judged a call of the agent of this pane, and the
    /// core counted the verdict; `let_be`: it was "no decision".
    pub(super) fn check_counted(&mut self, pane: PaneId, let_be: bool) {
        self.agent_more.checked.insert(pane);
        if let_be {
            let calls = self.agent_more.let_be.entry(pane).or_default();
            *calls = calls.saturating_add(1);
        }
    }

    /// The checking hook says that its last word on a call is a question,
    /// by whichever way it came to it: the question is Mimir's own from here
    /// on, as if the core had judged so itself (finding M1 of the review of
    /// `d5067bfd..52146341`). The rule of a question that stands already
    /// stays. Whether the question is news to the core.
    pub(super) fn hook_asked(&mut self, pane: PaneId, rule: &str) -> bool {
        if !self.panes.contains_key(&pane) {
            return true;
        }
        self.agent_more.checked.insert(pane);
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
    /// agent's own only if the core counted "no decision" for a call that
    /// may still be open. Otherwise the hook asked and the core did not hear
    /// of it (it died, was ended, or never reached the core), and only the
    /// user answers. On an SSH host the scripts of the hook do not say their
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
        match event.kind {
            AgentEventKind::AsksPermission
                if !event.by_notice || !self.agent_more.dialogs_told.contains(&pane) =>
            {
                self.agent_more.dialogs_told.insert(pane);
                // Used up, whichever call the dialog is about.
                let let_be = self.agent_more.let_be.remove(&pane).unwrap_or(0);
                let is_checked_tool = is_checked_tool(event);
                let was_checked = self.agent_more.checked.contains(&pane);
                let may_be_mimirs = match self.pane_hosts.get(&pane) {
                    Some(host) => was_checked || host.may_check(),
                    None => was_checked && let_be == 0,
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
                }
            }
            // A call that was let be is over.
            AgentEventKind::CallEnded | AgentEventKind::CallFailed => {
                if let Some(calls) = self.agent_more.let_be.get_mut(&pane) {
                    *calls = calls.saturating_sub(1);
                }
            }
            // No call of before is open any more.
            AgentEventKind::Prompt
            | AgentEventKind::SessionBegan
            | AgentEventKind::SessionWentOn
            | AgentEventKind::SessionEnded
            | AgentEventKind::Idle
            | AgentEventKind::TurnEnded => {
                self.agent_more.let_be.remove(&pane);
                self.agent_more.dialogs_told.remove(&pane);
            }
            AgentEventKind::AsksPermission
            | AgentEventKind::CallBegan
            | AgentEventKind::AsksInput
            | AgentEventKind::OtherNotice
            | AgentEventKind::SubagentBegan
            | AgentEventKind::SubagentEnded
            | AgentEventKind::HistoryShortens => {}
        }
    }

    fn own_question_is_over(&mut self, pane: PaneId) {
        self.agent_more.own_seen.remove(&pane);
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
        self.agent_more.let_be.remove(&pane);
        self.agent_more.dialogs_told.remove(&pane);
        self.agent_more.doubt.remove(&pane);
        self.agent_more.begun.remove(&pane);
    }

    /// Input is on its way to a pane. If it holds what answers a question
    /// of Claude Code and the pane waits for one, the answer of the pane is
    /// watched: only once the pane has taken the bytes does the core hear
    /// of the answer ([`Envelope::AnswerDelivered`]; review finding AS-5:
    /// a pane whose queue has no room or whose connection hangs has
    /// answered nothing). Gives back where the pane is to send its answer.
    pub(super) fn answer_watched(
        &self,
        pane: PaneId,
        bytes: &[u8],
        reply: oneshot::Sender<Response>,
    ) -> oneshot::Sender<Response> {
        let keys = self
            .hook_states
            .get(&pane)
            .filter(|kept| kept.calls.asking().is_some())
            .map(|kept| kept.keys_of(bytes))
            .unwrap_or_default();
        let ends_doubt = self.enter_ends_doubt(pane, bytes);
        if !keys.any() && !ends_doubt {
            return reply;
        }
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
                if let Some(back) = back.upgrade() {
                    let told = Envelope::AnswerDelivered {
                        pane,
                        keys,
                        ends_doubt,
                    };
                    let _ = back.send(told).await;
                }
            }
        });
        taken
    }

    /// A pane has taken input that answers a question of Claude Code: the
    /// wait of that pane for it is over ([`hooks::calls`]).
    pub(super) fn answer_seen(&mut self, pane: PaneId, keys: mimir_agents::AnswerKeys) {
        let Some(kept) = self.hook_states.get_mut(&pane) else {
            return;
        };
        let answered = kept.answer_seen(keys);
        // The one call that is open was the one that asked: it runs now, and
        // may run for long. With a second one open nobody can tell.
        let was_it = answered && !kept.asks_the_user() && kept.calls_that_may_ask() <= 1;
        if was_it && self.agent_more.own_seen.contains(&pane) {
            self.own_question_is_over(pane);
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
