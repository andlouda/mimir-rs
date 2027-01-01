//! Which call of a tool asks the user something: the wait of a pane, kept
//! for each call and not for the pane as a whole (audit finding A1).
//!
//! An agent with subagents, or one message with several calls, has more
//! than one call under way. One of them asks for a permission, and the
//! others go on: their events say nothing about the question. So a wait is
//! bound to the calls that may be the one that asks, and it ends only
//!
//! - by the end of those calls (told with their id, or by the end of their
//!   subagent),
//! - by the end of the turn, a prompt or a new session, where it is not the
//!   question of a subagent that is known by its id,
//! - by the answer of the user: a key that the pane has taken and that ends
//!   the question whatever it shows, as the adapter of the agent says
//!   ([`AnswerKeys`], [`Calls::answered`]),
//!
//! and never by an event of another call. Where a wait cannot be bound to
//! one call, it is bound to every call that was open when it came, and
//! where the events carry no ids at all (an SSH host sends fixed words
//! only) the open calls and the waits are counted: a wait is over once
//! fewer calls are open than waits are kept. Both rules err to the same
//! side: the pane says "waits for you" for longer, never shorter.
//!
//! Nothing here is a text an agent or the user wrote: ids of the fixed
//! form of [`AgentEvent`], counts and times.

use mimir_agents::AnswerKeys;
use mimir_proto::agent_event::AgentEventKind as K;
use mimir_proto::{AgentEvent, WaitsFor};

use super::MAX_OPEN;

/// A call of a tool that began and has not ended.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Open {
    id: String,
    /// The subagent that made the call; `None` for the agent itself.
    agent: Option<String>,
}

/// What a wait is bound to.
#[derive(Debug, Clone, PartialEq, Eq)]
enum By {
    /// One of these calls asks: the wait is over when all of them ended.
    Calls(Vec<String>),
    /// The events carry no ids: over once fewer calls are open than waits
    /// of this kind are kept.
    Counted,
    /// No call was open when the question came (its beginning was lost
    /// or never sent): over at the end of the turn, at a prompt, at the
    /// end of this subagent, or with the answer of the user.
    Bare(Option<String>),
}

/// One question to the user that is open.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Ask {
    what: WaitsFor,
    by: By,
    /// A notice told it, which names no call: the request of the same
    /// question takes its place.
    from_notice: bool,
}

/// The open calls of the agent of a pane and the questions among them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Calls {
    /// The calls with an id, oldest first, at most [`MAX_OPEN`].
    open: Vec<Open>,
    /// The calls without an id that began and did not end, at most
    /// [`MAX_OPEN`].
    counted: u32,
    /// The open questions, oldest first, at most [`MAX_OPEN`].
    asks: Vec<Ask>,
    /// Calls or subagents were under way when a prompt set the counts
    /// back to 0 (review finding AS-2): the counts say too little from
    /// then on, so no counted question ends by them. It ends by the
    /// answer of the user, the next prompt or a new session.
    reset_open: bool,
}

impl Calls {
    /// What the agent waits for from the user, if a question is open: a
    /// permission before an input.
    pub(crate) fn asking(&self) -> Option<WaitsFor> {
        if self.asks.iter().any(|ask| ask.what == WaitsFor::Permission) {
            return Some(WaitsFor::Permission);
        }
        self.asks.first().map(|ask| ask.what)
    }

    /// How many calls began and have not ended, with and without an id.
    pub(crate) fn open_calls(&self) -> usize {
        let counted = usize::try_from(self.counted).unwrap_or(MAX_OPEN);
        self.open.len().saturating_add(counted)
    }

    /// Whether the count says all that is open: not once a prompt came while
    /// something was under way.
    pub(crate) fn are_all_known(&self) -> bool {
        !self.reset_open
    }

    /// How many questions to the user are open.
    pub(crate) fn count_of_asks(&self) -> usize {
        self.asks.len()
    }

    /// Whether no call but this one is open and no question but one about it: then
    /// a dialog that stands is that of this call. Every call is told before its
    /// dialog, for Claude Code waits for the hooks first; a question names no
    /// call (seen with 2.1.358), so that with a second call open it may be the
    /// other's. `asked`: its question was told.
    pub(crate) fn is_alone(&self, id: &str, asked: bool) -> bool {
        let of_it = |ask: &Ask| {
            ask.what == WaitsFor::Permission
                && !ask.from_notice
                && matches!(&ask.by, By::Calls(calls) if matches!(&calls[..], [call] if call == id))
        };
        let questions = match &self.asks[..] {
            [] => !asked,
            [ask] => of_it(ask),
            _ => false,
        };
        // Its beginning may come behind the word of the hook.
        let calls = match &self.open[..] {
            [] => !asked,
            [open] => open.id == id,
            _ => false,
        };
        self.are_all_known() && self.counted == 0 && calls && questions
    }

    /// Takes an event: which calls are open after it and which questions.
    /// `counting` for events that carry no ids (an SSH host).
    /// `subagents_run` says whether subagents of the agent still run, for
    /// the end of its turn.
    pub(super) fn take(&mut self, event: &AgentEvent, counting: bool, subagents_run: bool) {
        match event.kind {
            // A new session: nothing from before is open.
            K::SessionBegan | K::SessionWentOn => self.clear(),
            // A prompt: no question of the agent itself is open. What ran in
            // the background runs on, uncounted; and the dialog of a subagent
            // stands on, for Claude Code sends this event for itself as well,
            // whenever another subagent is done (seen on 1 January 2027).
            K::Prompt => {
                let open = self.counted > 0 || !self.open.is_empty() || subagents_run;
                self.prompted();
                self.reset_open = open;
            }
            K::CallBegan => match &event.call {
                Some(id) => self.opened(id, event.subagent.as_deref()),
                None if counting => {
                    let most = u32::try_from(MAX_OPEN).unwrap_or(u32::MAX);
                    self.counted = self.counted.saturating_add(1).min(most);
                }
                None => {}
            },
            K::CallEnded | K::CallFailed => match &event.call {
                Some(id) => self.closed(id),
                None if counting => self.closed_counted(),
                None => {}
            },
            K::AsksPermission if event.by_notice => {
                self.noticed(WaitsFor::Permission, counting);
            }
            K::AsksInput if event.by_notice => self.noticed(WaitsFor::Input, counting),
            K::AsksPermission | K::AsksInput => self.asked(
                if event.kind == K::AsksInput {
                    WaitsFor::Input
                } else {
                    WaitsFor::Permission
                },
                event.call.as_deref(),
                event.subagent.as_deref(),
                counting,
            ),
            K::TurnEnded => self.turn_ended(subagents_run),
            K::SubagentEnded => {
                if let Some(agent) = &event.subagent {
                    self.agent_ended(agent);
                }
            }
            // Idle at its prompt ends no question (review finding AS-3):
            // everything may be quiet because everything waits for the
            // user.
            K::Idle | K::OtherNotice | K::SubagentBegan | K::SessionEnded | K::HistoryShortens => {}
        }
    }

    /// The user typed this into the pane: the oldest question it can
    /// answer is answered. True if one was.
    pub(crate) fn answered(&mut self, keys: AnswerKeys) -> bool {
        // An agent shows one question at a time, the oldest first.
        match self.asks.first() {
            Some(ask) if keys.answers(ask.what) => {
                self.asks.remove(0);
                true
            }
            _ => false,
        }
    }

    /// Nothing is open: what a prompt, a new session and a reconciliation
    /// that found the agent idle leave.
    pub(crate) fn clear(&mut self) {
        self.open.clear();
        self.counted = 0;
        self.asks.clear();
        self.reset_open = false;
    }

    /// What a prompt leaves: the calls of subagents that are known by their
    /// ids, and the questions that only such a call can ask.
    fn prompted(&mut self) {
        self.counted = 0;
        self.open.retain(|open| open.agent.is_some());
        let open = &self.open;
        self.asks.retain_mut(|ask| match &mut ask.by {
            By::Calls(calls) => {
                let count = calls.len();
                calls.retain(|call| open.iter().any(|open| open.id == *call));
                // One that may have been the agent's own is over.
                calls.len() == count
            }
            By::Bare(agent) => agent.is_some(),
            By::Counted => false,
        });
    }

    fn opened(&mut self, id: &str, agent: Option<&str>) {
        if self.open.len() < MAX_OPEN && !self.open.iter().any(|open| open.id == id) {
            self.open.push(Open {
                id: id.to_owned(),
                agent: agent.map(str::to_owned),
            });
        }
    }

    /// The call with this id ended: it asks nothing any more.
    fn closed(&mut self, id: &str) {
        self.open.retain(|open| open.id != id);
        for ask in &mut self.asks {
            if let By::Calls(calls) = &mut ask.by {
                calls.retain(|call| call != id);
            }
        }
        self.asks
            .retain(|ask| !matches!(&ask.by, By::Calls(calls) if calls.is_empty()));
    }

    /// A call without an id ended. Which one is not told, so a counted
    /// question goes only when fewer calls are open than questions.
    fn closed_counted(&mut self) {
        self.counted = self.counted.saturating_sub(1);
        // The call may be one from before the reset, which was never
        // counted: the count proves nothing then.
        if self.reset_open {
            return;
        }
        let open = usize::try_from(self.counted).unwrap_or(MAX_OPEN);
        let mut counted = self.asks.iter().filter(|ask| ask.by == By::Counted).count();
        // The oldest first.
        self.asks.retain(|ask| {
            if ask.by == By::Counted && counted > open {
                counted -= 1;
                false
            } else {
                true
            }
        });
    }

    /// A request for a permission (or another question that names its
    /// call or its agent).
    fn asked(&mut self, what: WaitsFor, id: Option<&str>, agent: Option<&str>, counting: bool) {
        let by = match id {
            Some(id) => By::Calls(vec![id.to_owned()]),
            None => {
                // No id: one of the open calls of this agent asks.
                let of_agent: Vec<String> = self
                    .open
                    .iter()
                    .filter(|open| open.agent.as_deref() == agent)
                    .map(|open| open.id.clone())
                    .collect();
                // A call without an id is open as well (a host sent its
                // start without one: an input too large to read): it may
                // be the one that asks, and no id of another call can
                // stand for it (review finding AS2-2).
                if counting && self.counted > 0 {
                    By::Counted
                } else if !of_agent.is_empty() {
                    By::Calls(of_agent)
                } else if counting {
                    By::Counted
                } else {
                    By::Bare(agent.map(str::to_owned))
                }
            }
        };
        // The request is the better word for a question a notice told
        // before it.
        self.asks
            .retain(|ask| !(ask.from_notice && ask.what == what));
        // Told twice with the id of its call: one question. A request
        // that names no call is a question of its own every time (review
        // finding AS-4): two calls of one message that both ask are bound
        // to the same open calls, and taken for one, the answer to the
        // first would hide the second.
        let twice = id.is_some() && self.asks.iter().any(|ask| ask.what == what && ask.by == by);
        if !twice {
            self.push(Ask {
                what,
                by,
                from_notice: false,
            });
        }
    }

    /// A notice that asks the user something. It names neither a call nor
    /// an agent, and comes beside the request for the same
    /// question: while a question of this kind is open it adds none.
    fn noticed(&mut self, what: WaitsFor, counting: bool) {
        if self.asks.iter().any(|ask| ask.what == what) {
            return;
        }
        let by = if counting && self.counted > 0 {
            // As for a request: a call without an id may be the one.
            By::Counted
        } else if !self.open.is_empty() {
            By::Calls(self.open.iter().map(|open| open.id.clone()).collect())
        } else if counting {
            By::Counted
        } else {
            By::Bare(None)
        };
        self.push(Ask {
            what,
            by,
            from_notice: true,
        });
    }

    fn push(&mut self, ask: Ask) {
        // Beyond the bound nothing is added: the pane waits already.
        if self.asks.len() < MAX_OPEN {
            self.asks.push(ask);
        }
    }

    /// The turn of the agent itself ended. Its own calls are over. While
    /// subagents run, theirs stay, and so do the questions that may be
    /// theirs; without subagents nothing is open, also what a lost line
    /// left behind.
    fn turn_ended(&mut self, subagents_run: bool) {
        // The agent's own calls are all over at its `Stop`. A call that
        // is still counted is somebody else's (a subagent whose start was
        // lost or reset away), and so may a question be.
        // And a counted question is never the agent's own at its `Stop`
        // (review finding AS2-1): no agent ends its turn with its own
        // dialog open, so the `Stop` is another's (a Claude Code the agent
        // started, whose count was lost) or the question is. It ends by
        // the count of calls, the answer, a prompt or a new session.
        let counted_asks = self.asks.iter().any(|ask| ask.by == By::Counted);
        let others = subagents_run || self.reset_open || self.counted > 0 || counted_asks;
        if !others {
            self.clear();
            return;
        }
        let own: Vec<String> = self
            .open
            .iter()
            .filter(|open| open.agent.is_none())
            .map(|open| open.id.clone())
            .collect();
        for id in own {
            self.closed(&id);
        }
        self.asks.retain(|ask| ask.by != By::Bare(None));
    }

    /// A subagent ended: its calls and its questions are over.
    fn agent_ended(&mut self, agent: &str) {
        let its: Vec<String> = self
            .open
            .iter()
            .filter(|open| open.agent.as_deref() == Some(agent))
            .map(|open| open.id.clone())
            .collect();
        for id in its {
            self.closed(&id);
        }
        self.asks
            .retain(|ask| !matches!(&ask.by, By::Bare(Some(of)) if of == agent));
    }
}

#[cfg(test)]
#[path = "calls_tests.rs"]
mod tests;
