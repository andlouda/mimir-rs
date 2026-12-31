//! Talking to the agent program in a pane in auto mode (`docs/SPEC.md`,
//! "Mit dem Programm im Pane sprechen"): the user lets AI clients send text
//! and Enter to one agent without a question, so that one AI can instruct
//! another.
//!
//! It is a second switch on top of auto mode, and never comes with it:
//!
//! - Only the window switches it on, as the user, with a ticket of its own
//!   the user confirmed ([`Widening::Talking`]), in a pane of this machine
//!   that is in auto mode, and after its entry in the log ([`TALKING_ON`]).
//!   There is no tool for it and there must never be one.
//! - It is for one process, which the ticket names: the agent the user had
//!   before them. When another program is seen there it ends
//!   ([`AGENT_LEFT`]).
//! - It lives in the entry of auto mode of its pane, in memory: whatever
//!   ends auto mode there ends it, and nothing brings it back. A pane that
//!   takes auto mode over does not take this over.
//! - What it covers is a list of what may ([`is_talk`]), and only while the
//!   host of the pane **proves** that this very process sits at the terminal
//!   alone and reads keys ([`InFront::Agent`]). That the shell does not wait
//!   at its prompt is no proof (findings H1 to H3 of the review of
//!   `w-auto5`): everything but the proof asks.
//! - What it let through is proven once more right before the bytes, after a
//!   pause since the last thing that went into the pane, one call after the
//!   other; then access and levels are looked at, and the switch last.
//!
//! The gate cannot read what the agent does with the text, nor whether it
//! is the answer to a question of the agent's own. The hard list of auto
//! mode does not hold there.
//!
//! [`Widening::Talking`]: super::super::Widening::Talking

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use mimir_proto::control::{NamedKey, Tool};
use mimir_proto::{AgentInFront, AgentState, InFront};
use tokio::sync::{Mutex, OwnedMutexGuard};
use tokio::time::{sleep_until, timeout, Instant};

use super::super::at_click::Seen;
use super::super::why_void::VoidReason;
use super::super::{Gate, State, UserChange};
use crate::audit::AuditEntry;

/// What the audit entry says of text, a key or Enter that went into a pane
/// without a question because the user lets clients talk to its agent.
pub const PANE_TALKING: &str = "pane_talking";
/// The words of the entries for talking switched on and off. An end that
/// came with the end of auto mode is said by the entry of that end.
pub const TALKING_ON: &str = "auto_talking_on";
pub const TALKING_OFF: &str = "auto_talking_off";
/// What `allowed_by` of [`TALKING_OFF`] says where the agent it was for is
/// not in front any more. Nothing: the user switched it off.
pub const AGENT_LEFT: &str = "agent_left";

/// How long nothing goes in unasked after anything a client typed there. A
/// text can end the agent (`exit`), and the next one would reach the shell
/// behind it: what the last one did has to have happened before the proof
/// is made.
const TALK_PAUSE: Duration = Duration::from_secs(1);

/// What a client is told whose call talking let through and does not any
/// more.
pub(in crate::access) const TALKING_GONE: &str =
    "Nothing was sent: before this call was carried out, what let it go in without a question \
    was over, or Mimir could not see any more that the agent reads this terminal. Call again; \
    Mimir asks the user then. A command for a shell is run_command.";

/// Talking in one pane.
#[derive(Debug, Clone)]
pub(super) struct Talking {
    /// The agent the user said yes to.
    with: AgentInFront,
    /// When something of a client went into the pane last.
    typed: Option<Instant>,
    /// That was, or may have begun, a control sequence: what comes next
    /// would be read together with it.
    steered: bool,
    /// Whose turn it is to type there.
    turn: Arc<Mutex<()>>,
}

/// Talking that ended while auto mode stayed, which the log has to hear of.
#[derive(Debug, Clone, Copy)]
pub(super) struct TalkingEnd {
    pane: u64,
    agent_left: bool,
}

/// The turn of a call that types into a pane in which clients may talk.
pub(in crate::access) struct Turn {
    pane: u64,
    _held: OwnedMutexGuard<()>,
}

/// Whether a character of a text steers a terminal or a program instead of
/// being read by it: every control character but the two line breaks a
/// program takes as Enter or as a new line, and the two separators Unicode
/// has for lines and paragraphs.
fn steers(character: char) -> bool {
    match character {
        '\n' | '\r' => false,
        '\u{2028}' | '\u{2029}' => true,
        other => other.is_control(),
    }
}

/// Whether a text is more than words for an agent, by where it begins:
///
/// - a line that begins with `!`: agents run it as a command of a shell,
///   without their own check;
/// - an input that begins with `/`: a command to the agent itself, which
///   ends it, changes its permissions or switches its hooks off. An input
///   begins with the text and behind every Enter in it;
/// - a text that begins with `[`: behind an Escape the gate did not see
///   (the user's own) it is the rest of a control sequence.
fn commands(text: &str) -> bool {
    let begins = |line: &str, with: char| line.trim_start().starts_with(with);
    text.starts_with('[')
        || text.split(['\r', '\n']).any(|line| begins(line, '!'))
        || text.split('\r').any(|input| begins(input, '/'))
}

/// The keys that choose in a dialog and do nothing else. A list of what may:
/// not Escape, Ctrl+C and Ctrl+D, which end the agent or its dialog, not
/// Shift+Tab, which changes what it may do, not Up, which brings an earlier
/// input back, not Backspace and Delete, which can make a command
/// ([`commands`]) of a text that was none.
fn chooses(key: NamedKey) -> bool {
    matches!(
        key,
        NamedKey::Down
            | NamedKey::Left
            | NamedKey::Right
            | NamedKey::Home
            | NamedKey::End
            | NamedKey::PageUp
            | NamedKey::PageDown
    )
}

/// Whether talking can cover this call at all, in whichever pane.
pub fn is_talk(tool: &Tool) -> bool {
    match tool {
        Tool::SendEnter { .. } => true,
        Tool::SendKey { key, .. } => chooses(*key),
        Tool::WriteText { text, .. } => !text.chars().any(steers) && !commands(text),
        _ => false,
    }
}

/// The pane a call types into.
fn typed_pane(tool: &Tool) -> Option<u64> {
    match tool {
        Tool::RunCommand { pane, .. }
        | Tool::WriteText { pane, .. }
        | Tool::SendEnter { pane, .. }
        | Tool::SendKey { pane, .. } => Some(*pane),
        _ => None,
    }
}

impl State {
    /// The agent the user lets clients talk to in this pane, if nothing
    /// ended that or the auto mode it rests on.
    pub(in crate::access) fn talks_with(&self, pane: u64) -> Option<AgentInFront> {
        let talking = self.auto.on.get(&pane)?.talking.as_ref()?;
        Some(talking.with)
    }

    /// The user ends talking in a pane and leaves its auto mode: in memory,
    /// at once, with the entry owed to the log.
    pub(in crate::access) fn end_talking(&mut self, pane: u64) {
        self.end_talking_for(pane, false);
    }

    fn end_talking_for(&mut self, pane: u64, agent_left: bool) {
        let was = self
            .auto
            .on
            .get_mut(&pane)
            .and_then(|auto| auto.talking.take());
        if was.is_some() {
            self.auto
                .talking_unlogged
                .push(TalkingEnd { pane, agent_left });
        }
    }

    /// A call is about to type into its pane.
    pub(super) fn is_typed_into(&mut self, tool: &Tool) {
        let Some(talking) = typed_pane(tool)
            .and_then(|pane| self.auto.on.get_mut(&pane))
            .and_then(|auto| auto.talking.as_mut())
        else {
            return;
        };
        talking.typed = Some(Instant::now());
        talking.steered = match tool {
            Tool::SendKey { key, .. } => *key == NamedKey::Escape,
            Tool::WriteText { text, .. } => text.chars().any(steers),
            _ => false,
        };
    }
}

impl Gate {
    /// Lets clients talk to this agent in a pane, or with `None` to no one,
    /// as the user did in the window. Returns whether they may afterwards.
    ///
    /// On only with the user's confirmation ([`Gate::begin_ticketed`]; this
    /// plain way in refuses it), in a pane of this machine that is in auto
    /// mode, and only after its entry in the log. Off always holds, at once.
    pub fn set_talking(&self, pane: u64, with: Option<AgentInFront>) -> bool {
        self.finish(self.begin(UserChange::Talking { pane, with }))
    }

    /// Switches talking on, for a change that was begun when `seen` takings
    /// had been.
    pub(in crate::access) fn switch_talking_on(
        &self,
        pane: u64,
        with: AgentInFront,
        seen: Seen,
    ) -> bool {
        let _turn = self.switching();
        if self.yes_waits_for_vault() {
            return false;
        }
        if self.talking(pane) == Some(with) {
            return true;
        }
        // Never without auto mode, never where that does not count, and
        // never on another machine: nothing there proves who reads.
        if !self.auto_mode(pane) || !self.state().has_auto_here(pane) {
            self.yes_is_void(VoidReason::PaneNotOpen);
            return false;
        }
        // Not without its entry in the log; the state is not locked while
        // the log is waited for.
        if !self.is_logged(self.audit.record(&self.pane_entry(pane, TALKING_ON))) {
            return false;
        }
        // Looked at again and set in the same look: auto mode may have ended
        // in between, and nothing goes on if the user took anything away
        // since.
        let set = self.gives(seen, |_| {
            let counts = self.auto_mode(pane);
            let mut state = self.state();
            let may = counts && !state.isolated.contains(&pane) && state.has_auto_here(pane);
            match state.auto.on.get_mut(&pane) {
                Some(auto) if may => {
                    auto.talking = Some(Talking {
                        with,
                        typed: None,
                        steered: false,
                        turn: Arc::default(),
                    });
                    true
                }
                _ => false,
            }
        });
        if set != Some(true) {
            self.yes_is_void(VoidReason::PaneNotOpen);
            self.audit
                .record_or_count(&self.pane_entry(pane, TALKING_OFF));
            return false;
        }
        self.talking(pane) == Some(with)
    }

    /// The agent clients may talk to in this pane right now: the user
    /// switched it on, and auto mode of the pane counts.
    pub fn talking(&self, pane: u64) -> Option<AgentInFront> {
        // Auto mode first: that look ends what a locked vault or a switch
        // that went off ends.
        if !self.auto_mode(pane) {
            return None;
        }
        self.state().talks_with(pane)
    }

    /// Every pane talking is switched on in, with its agent, for the marks
    /// of the window.
    pub fn talking_switched(&self) -> BTreeMap<u64, AgentInFront> {
        let state = self.state();
        let panes = state.auto.on.iter();
        panes
            .filter_map(|(pane, auto)| Some((*pane, auto.talking.as_ref()?.with)))
            .collect()
    }

    /// Somebody looked who sits at the terminal of this pane, in which
    /// clients could talk to `with`. Where that is certainly not this agent
    /// any more, talking ends. "Unknown" ends nothing. Never waits; the
    /// entry is written by [`Gate::log_auto_ends`].
    pub fn saw_in_front(&self, pane: u64, with: AgentInFront, front: InFront) {
        let has_left = match front {
            InFront::Agent(agent) => agent != with,
            InFront::Other => true,
            InFront::Unknown => false,
        };
        // The user may have said yes to another one since the look began.
        let ends = has_left && {
            let mut state = self.state();
            let is_this = state.talks_with(pane) == Some(with);
            if is_this {
                state.end_talking_for(pane, true);
            }
            is_this
        };
        if ends {
            self.ring();
        }
    }

    /// Whether this call goes into its pane without a question because the
    /// user lets clients talk to the agent there: everything the gate knows
    /// itself holds ([`Gate::may_talk`]), and the host proves in time that
    /// this agent reads the terminal.
    pub(in crate::access) async fn talking_lets(&self, tool: &Tool) -> bool {
        let (Some(pane), Some(with)) = (tool.pane(), self.may_talk(tool)) else {
            return false;
        };
        let patience = self.state().remotes_patience;
        let front = timeout(patience, self.executor.agent_in_front(pane))
            .await
            .unwrap_or(InFront::Unknown);
        self.saw_in_front(pane, with, front);
        self.note_auto_ends().await;
        // Looked at once more behind the host: the user may have said no
        // while it was asked.
        front == InFront::Agent(with) && self.may_talk(tool) == Some(with)
    }

    /// The agent this call may go to as far as the gate can say itself, with
    /// nothing waited for: the call is talk ([`is_talk`]) and no rest of a
    /// control sequence, the switch of the pane is on, the standing
    /// approvals count, nobody doubts whether another window has isolated
    /// the pane, and the agent is not known to wait for an answer of the
    /// user's.
    pub(in crate::access) fn may_talk(&self, tool: &Tool) -> Option<AgentInFront> {
        let pane = tool.pane().filter(|_| is_talk(tool))?;
        let with = self.talking(pane)?;
        if !self.standing_counts() || self.agent_asks_the_user(pane) {
            return None;
        }
        let state = self.state();
        let steered = state.auto.on.get(&pane)?.talking.as_ref()?.steered;
        (!steered && !state.is_in_doubt(pane)).then_some(with)
    }

    /// Whether the agent of a pane is known to wait for the user: a
    /// permission or a question. Known from its hooks or its session file;
    /// of an agent without either nothing is.
    fn agent_asks_the_user(&self, pane: u64) -> bool {
        self.agents
            .borrow()
            .agents
            .iter()
            .any(|agent| agent.pane.0 == pane && agent.state == AgentState::Waiting)
    }

    /// Waits for the turn of a call that types into a pane in which clients
    /// may talk; `None` for every other call, at once. One that goes in
    /// without a question (`unasked`) also waits until [`TALK_PAUSE`] is over
    /// since the last one. The turn is held until the call was carried out
    /// ([`Gate::has_typed`]).
    pub(in crate::access) async fn turn_to_type(&self, tool: &Tool, unasked: bool) -> Option<Turn> {
        let pane = typed_pane(tool)?;
        let turn = {
            let state = self.state();
            let talking = state.auto.on.get(&pane)?.talking.as_ref()?;
            Arc::clone(&talking.turn)
        };
        let held = turn.lock_owned().await;
        if unasked {
            let ready = {
                let state = self.state();
                let pause = state.auto.talk_pause.unwrap_or(TALK_PAUSE);
                let auto = state.auto.on.get(&pane);
                let typed = auto.and_then(|auto| auto.talking.as_ref()?.typed);
                typed.map(|typed| typed + pause)
            };
            if let Some(ready) = ready {
                sleep_until(ready).await;
            }
        }
        Some(Turn { pane, _held: held })
    }

    /// The call was carried out, or not: the pause counts from now, and the
    /// next one has its turn.
    pub(in crate::access) fn has_typed(&self, turn: Option<Turn>) {
        let Some(turn) = turn else {
            return;
        };
        let mut state = self.state();
        let auto = state.auto.on.get_mut(&turn.pane);
        if let Some(talking) = auto.and_then(|auto| auto.talking.as_mut()) {
            talking.typed = Some(Instant::now());
        }
    }

    /// How long nothing goes in unasked after the last thing; tests set it
    /// so that they need not wait.
    pub fn set_talk_pause(&self, pause: Duration) {
        self.state().auto.talk_pause = Some(pause);
    }

    /// The entries for talking that ended and left auto mode standing.
    pub(super) fn talking_ends(&self) -> Vec<AuditEntry> {
        let ends = std::mem::take(&mut self.state().auto.talking_unlogged);
        ends.into_iter()
            .map(|end| AuditEntry {
                allowed_by: end.agent_left.then(|| AGENT_LEFT.to_owned()),
                ..self.pane_entry(end.pane, TALKING_OFF)
            })
            .collect()
    }
}
