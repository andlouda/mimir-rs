//! Which call of a tool asks the user something: the wait of a pane, kept
//! for each call and not for the pane as a whole (audit finding A1).
//!
//! An agent with subagents, or one message with several calls, has more
//! than one call under way. One of them asks for a permission, and the
//! others go on: their events say nothing about the question. So a wait is
//! bound to the calls that may be the one that asks, and it ends only
//!
//! - by the end of those calls (`PostToolUse`, `PostToolUseFailure` with
//!   their id, the end of their subagent),
//! - by the end of the turn, a prompt of the user or a new session,
//! - by the answer of the user: Enter or Escape that the pane has taken,
//!   for a question about a permission ([`AnswerKeys`],
//!   [`Calls::answered`]),
//!
//! and never by an event of another call. Where a wait cannot be bound to
//! one call, it is bound to every call that was open when it came, and
//! where the events carry no ids at all (an SSH host sends fixed words
//! only) the open calls and the waits are counted: a wait is over once
//! fewer calls are open than waits are kept. Both rules err to the same
//! side: the pane says "waits for you" for longer, never shorter.
//!
//! Nothing here is a text an agent or the user wrote: ids of the fixed
//! form of [`super::HookEvent`], counts and times.

use mimir_proto::WaitsFor;

use super::{HookEvent, HookEventName, MAX_OPEN};

/// The notice of Claude Code that asks the user for a permission.
const ASKING_PERMISSION: &str = "permission_prompt";
/// The notices of Claude Code that ask the user for an input.
const ASKING_INPUT: [&str; 2] = ["elicitation_dialog", "agent_needs_input"];
/// The notice of Claude Code that says it sits idle at its prompt.
pub(super) const IDLE: &str = "idle_prompt";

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
    /// No call was open when the question came (its `PreToolUse` was lost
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

/// What of the input of a user answers a question of Claude Code. Only
/// that there was such a key is kept, never a byte of the input.
///
/// Narrow on purpose (review finding AS-5): a key counts only if it ends
/// the dialog whatever the dialog shows.
///
/// - A dialog that asks for a **permission** is ended by Enter (the choice
///   that is marked) and by Escape alone (no). A digit is not taken: one
///   that is no choice of the dialog would hide the wait.
/// - A dialog that asks for an **input** is ended by no key Mimir could
///   know: it may have several steps, and Enter ends only the first. Its
///   wait ends with its call, the turn or a prompt.
///
/// Arrow keys, Tab and text answer nothing. Not seen at all: Escape in
/// the form of the kitty keyboard protocol, and a paste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct AnswerKeys {
    /// Enter, or Escape alone.
    ends_a_permission: bool,
}

impl AnswerKeys {
    /// What these bytes, typed into a pane at once, hold of it.
    pub(crate) fn of(bytes: &[u8]) -> Self {
        Self {
            ends_a_permission: bytes.iter().any(|byte| matches!(byte, b'\r' | b'\n'))
                || matches!(bytes, [0x1b]),
        }
    }

    /// Whether there is anything in them that could answer a question.
    pub(crate) fn any(self) -> bool {
        self.ends_a_permission
    }

    fn answers(self, what: WaitsFor) -> bool {
        match what {
            WaitsFor::Permission => self.ends_a_permission,
            _ => false,
        }
    }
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
        if self
            .asks
            .iter()
            .any(|ask| ask.what == WaitsFor::Permission)
        {
            return Some(WaitsFor::Permission);
        }
        self.asks.first().map(|ask| ask.what)
    }

    /// Whether this event asks the user something.
    pub(super) fn is_asking(event: &HookEvent) -> bool {
        match event.name {
            HookEventName::PermissionRequest => true,
            HookEventName::Notification => event
                .notification_type
                .as_deref()
                .is_some_and(|kind| kind == ASKING_PERMISSION || ASKING_INPUT.contains(&kind)),
            _ => false,
        }
    }

    /// Takes an event: which calls are open after it and which questions.
    /// `counting` for events that carry no ids (an SSH host).
    /// `subagents_run` says whether subagents of the agent still run, for
    /// the end of its turn.
    pub(super) fn take(&mut self, event: &HookEvent, counting: bool, subagents_run: bool) {
        match event.name {
            // A new session: nothing from before is open.
            HookEventName::SessionStart => self.clear(),
            // A prompt of the user: no question from before is open. What
            // ran in the background runs on, uncounted.
            HookEventName::UserPromptSubmit => {
                let open = self.counted > 0 || !self.open.is_empty() || subagents_run;
                self.clear();
                self.reset_open = open;
            }
            HookEventName::PreToolUse => match &event.tool_use_id {
                Some(id) => self.opened(id, event.agent_id.as_deref()),
                None if counting => {
                    let most = u32::try_from(MAX_OPEN).unwrap_or(u32::MAX);
                    self.counted = self.counted.saturating_add(1).min(most);
                }
                None => {}
            },
            HookEventName::PostToolUse | HookEventName::PostToolUseFailure => {
                match &event.tool_use_id {
                    Some(id) => self.closed(id),
                    None if counting => self.closed_counted(),
                    None => {}
                }
            }
            HookEventName::PermissionRequest => self.asked(
                WaitsFor::Permission,
                event.tool_use_id.as_deref(),
                event.agent_id.as_deref(),
                counting,
            ),
            HookEventName::Notification => match event.notification_type.as_deref() {
                Some(ASKING_PERMISSION) => self.noticed(WaitsFor::Permission, counting),
                Some(kind) if ASKING_INPUT.contains(&kind) => {
                    self.noticed(WaitsFor::Input, counting);
                }
                // Idle at its prompt ends no question (review finding
                // AS-3): everything may be quiet because everything waits
                // for the user.
                _ => {}
            },
            HookEventName::Stop => self.turn_ended(subagents_run),
            HookEventName::SubagentStop => {
                if let Some(agent) = &event.agent_id {
                    self.agent_ended(agent);
                }
            }
            HookEventName::SubagentStart
            | HookEventName::SessionEnd
            | HookEventName::PreCompact => {}
        }
    }

    /// The user typed this into the pane: the oldest question it can
    /// answer is answered. True if one was.
    pub(crate) fn answered(&mut self, keys: AnswerKeys) -> bool {
        // Claude Code shows one question at a time, the oldest first.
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
        let mut counted = self
            .asks
            .iter()
            .filter(|ask| ask.by == By::Counted)
            .count();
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
    fn asked(
        &mut self,
        what: WaitsFor,
        id: Option<&str>,
        agent: Option<&str>,
        counting: bool,
    ) {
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
        let twice = id.is_some()
            && self
                .asks
                .iter()
                .any(|ask| ask.what == what && ask.by == by);
        if !twice {
            self.push(Ask {
                what,
                by,
                from_notice: false,
            });
        }
    }

    /// A notice that asks the user something. It names neither a call nor
    /// an agent, and Claude Code sends it beside the request for the same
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
