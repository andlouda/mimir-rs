//! Text and Enter for the agent program in a pane (`docs/SPEC.md`, "Text
//! und Enter an einen Agenten"): while the user lets AI clients work
//! ([`super::open`]), they send text and Enter to an agent without a
//! question, so that one AI can instruct another.
//!
//! It has no switch of its own (the owner's word of 31 December 2026: two
//! kinds of panes and one switch). It holds where all of this does:
//!
//! - The user's one switch is on, the pane is in auto mode, on this machine
//!   or on an SSH host, the standing approvals count, and nobody doubts
//!   whether another window has isolated the pane.
//! - The call is one of a list of what may ([`is_talk`]): Enter, a key that
//!   only chooses, and a text that is text ([`mimir_proto::is_text_for_an_agent`])
//!   with at most one carriage return, at its end. A text with an Enter in
//!   the middle asks: one proof must not cover what follows an Enter
//!   (finding H1 of the review of `w-auto6`).
//! - A known agent program is in front there ([`InFront::Agent`]): proven by
//!   the system of this machine, or, weaker and by the owner's choice, by
//!   the word of the SSH host, asked at every call. That the shell does not
//!   wait at its prompt says nothing. The log names which of the two it was
//!   ([`TalkMark`]).
//! - The core proves it once more where it writes, sends the text as pasted
//!   text and the Enter alone, behind a look that the text was read
//!   (`crate::core`, `talk_to`; finding M1).
//!
//! The gate cannot read what the agent does with the text, nor whether it
//! is the answer to a question of the agent's own. The hard list of auto
//! mode does not hold there; the hooks of the agent do, where it has them.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use mimir_proto::control::{NamedKey, Tool};
use mimir_proto::hidden::is_hidden;
use mimir_proto::{is_text_for_an_agent, InFront};
use tokio::sync::{Mutex, OwnedMutexGuard};
use tokio::time::{sleep, sleep_until, timeout, Instant};

use super::super::{Gate, State};
use super::talk_mark::{TalkMark, PANE_TALKING};
use crate::talk_permit::TalkPermit;

/// How long nothing goes in unasked after anything a client typed there. A
/// text can end the agent (`exit`), and the next one would reach the shell
/// behind it: what the last one did has to have happened before the proof
/// is made.
const TALK_PAUSE: Duration = Duration::from_secs(1);
/// How often the host is asked while it cannot say who sits at the
/// terminal, and the pause between: an agent that starts a server of its
/// own is unknown for a moment (finding L1 of the review of `w-auto6`).
/// Never asked again where it names another program.
const PROOF_TRIES: u8 = 3;
const PROOF_STEP: Duration = Duration::from_millis(300);

/// What a client is told whose call went in without a question and does not
/// any more.
pub(in crate::access) const TALKING_GONE: &str =
    "Nothing was sent: before this call was carried out, what let it go in without a question \
    was over, or Mimir could not see any more that an agent reads this terminal. Call again; \
    Mimir asks the user then. A command for a shell is run_command.";

/// What the gate keeps of the typing of clients into one pane.
#[derive(Debug, Clone, Default)]
pub(super) struct Typing {
    /// When something of a client went into the pane last.
    typed: Option<Instant>,
    /// That was, or may have begun, a control sequence: what comes next
    /// would be read together with it.
    steered: bool,
    /// What named the agent there last, for the log and the page "AI".
    agent: Option<TalkMark>,
    /// Whose turn it is to type there.
    turn: Arc<Mutex<()>>,
}

/// The turn of a call that types into a pane.
pub(in crate::access) struct Turn {
    pane: u64,
    _held: OwnedMutexGuard<()>,
}

/// Whether a character of a text steers a terminal or a program instead of
/// being read by it: every control character but the two line breaks, and
/// the two separators Unicode has for lines and paragraphs.
fn steers(character: char) -> bool {
    match character {
        '\n' | '\r' => false,
        '\u{2028}' | '\u{2029}' => true,
        other => other.is_control(),
    }
}

/// The first character of a line that shows: what an agent takes for its
/// beginning, whatever stands before it that shows as nothing (finding L4
/// of the review of `w-auto6`).
fn begins_with(line: &str) -> Option<char> {
    line.chars()
        .find(|character| !character.is_whitespace() && !is_hidden(*character))
}

/// Whether a text is more than words for an agent, by where it begins:
///
/// - a line that begins with `!`: agents run it as a command of a shell,
///   without their own check;
/// - a text that begins with `/`: a command to the agent itself, which
///   ends it, changes its permissions or switches its hooks off;
/// - a text that begins with `[`: behind an Escape the gate did not see
///   (the user's own) it is the rest of a control sequence.
fn commands(text: &str) -> bool {
    text.starts_with('[')
        || begins_with(text) == Some('/')
        || text.split('\n').any(|line| begins_with(line) == Some('!'))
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

/// A text for an agent, taken apart: what is pasted, and whether an Enter
/// follows it. `None` for a text that has to be asked about: one with a
/// carriage return anywhere but at its end, with a character that is no
/// text, too long, empty, or a command ([`commands`]).
pub(in crate::access) fn text_and_enter(text: &str) -> Option<(Option<&str>, bool)> {
    let (body, enter) = match text.strip_suffix('\r') {
        Some(body) => (body, true),
        None => (text, false),
    };
    if body.is_empty() {
        // An Enter and nothing else.
        return enter.then_some((None, true));
    }
    let is_text = is_text_for_an_agent(body) && !commands(body);
    is_text.then_some((Some(body), enter))
}

/// Whether a call can go to an agent without a question at all, in
/// whichever pane.
pub fn is_talk(tool: &Tool) -> bool {
    match tool {
        Tool::SendEnter { .. } => true,
        Tool::SendKey { key, .. } => chooses(*key),
        Tool::WriteText { text, .. } => text_and_enter(text).is_some(),
        _ => false,
    }
}

/// Whether a call writes more than one line.
fn has_lines(tool: &Tool) -> bool {
    matches!(tool, Tool::WriteText { text, .. } if text.contains('\n'))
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
    /// A call is about to type into its pane.
    pub(super) fn is_typed_into(&mut self, tool: &Tool) {
        let Some(pane) = typed_pane(tool).filter(|_| self.auto.open) else {
            return;
        };
        let typing = self.auto.typing.entry(pane).or_default();
        typing.typed = Some(Instant::now());
        typing.steered = match tool {
            Tool::SendKey { key, .. } => *key == NamedKey::Escape,
            Tool::WriteText { text, .. } => text.chars().any(steers),
            _ => false,
        };
    }

    /// What lets a text go to the agent of this pane from here on, until
    /// something ends it; `None` where it may not go by now. One look with
    /// what it rests on: a no comes before it, or finds it.
    pub(in crate::access) fn permit_to_talk(&mut self, pane: u64) -> Option<TalkPermit> {
        // Those of calls that are over go.
        self.auto.permits.retain(|(_, permit)| permit.is_carried());
        let may = self.auto.open
            && self.has_auto(pane)
            && !self.isolated.contains(&pane)
            && !self.is_in_doubt(pane);
        may.then(|| {
            let permit = TalkPermit::new();
            self.auto.permits.push((pane, permit.clone()));
            permit
        })
    }

    /// Texts on their way into these panes get no further (finding M3 of the
    /// review of `w-open`).
    pub(in crate::access) fn end_talks(&mut self, fits: impl Fn(u64) -> bool) {
        self.auto.permits.retain(|(pane, permit)| {
            let ends = fits(*pane);
            if ends {
                permit.end();
            }
            !ends
        });
    }
}

impl Gate {
    /// Whether this call goes into its pane without a question because the
    /// user lets AI clients work and an agent reads the terminal there:
    /// everything the gate knows itself holds ([`Gate::may_talk`]), and the
    /// host names the agent in time.
    pub(in crate::access) async fn talking_lets(&self, tool: &Tool) -> bool {
        let Some(pane) = tool.pane().filter(|_| self.may_talk(tool)) else {
            return false;
        };
        let (patience, step) = {
            let state = self.state();
            let step = state
                .auto
                .talk_pause
                .map_or(PROOF_STEP, |pause| pause.min(PROOF_STEP));
            (state.remotes_patience, step)
        };
        let mut front = InFront::Unknown;
        // One patience for all tries: a host that hangs costs it once.
        let until = Instant::now() + patience;
        for attempt in 0..PROOF_TRIES {
            let left = until.saturating_duration_since(Instant::now());
            front = timeout(left, self.executor.agent_in_front(pane))
                .await
                .unwrap_or(InFront::Unknown);
            if front != InFront::Unknown || attempt + 1 == PROOF_TRIES {
                break;
            }
            sleep(step).await;
        }
        let InFront::Agent(agent) = front else {
            return false;
        };
        // Several lines stay one text only between the paste marks. In a
        // session Mimir came back to, nobody here can say that the agent asks
        // for them: the user is asked, not the call refused by the core
        // (finding M5 of the review of `w-open`).
        if has_lines(tool) {
            let asks_for_marks = timeout(patience, self.executor.bracketed_paste(pane)).await;
            if asks_for_marks.ok().flatten() != Some(true) {
                return false;
            }
        }
        // Looked at once more behind the host: the user may have said no
        // while it was asked.
        if !self.may_talk(tool) {
            return false;
        }
        let mut state = self.state();
        state.auto.typing.entry(pane).or_default().agent = Some(TalkMark::of(&agent));
        true
    }

    /// What the entry of a call says that goes to the agent of this pane.
    pub(in crate::access) fn talk_word(&self, tool: &Tool) -> String {
        let state = self.state();
        let typing = tool.pane().and_then(|pane| state.auto.typing.get(&pane));
        typing
            .and_then(|typing| typing.agent.as_ref())
            .map_or_else(|| PANE_TALKING.to_owned(), TalkMark::word)
    }

    /// The panes in which an agent was named since the user's switch went
    /// on, and what named it last: for the page "AI".
    pub fn agents_talked_to(&self) -> BTreeMap<u64, TalkMark> {
        let state = self.state();
        let typing = state.auto.typing.iter();
        typing
            .filter_map(|(pane, typing)| Some((*pane, typing.agent.clone()?)))
            .collect()
    }

    /// Whether this call may go to an agent as far as the gate can say
    /// itself, with nothing waited for: the call is talk ([`is_talk`]) and no
    /// rest of a control sequence, the user's switch is on and the pane is in
    /// auto mode, the standing approvals count, and nobody doubts whether
    /// another window has isolated the pane. That the agent asks something
    /// is no reason to hold a text back; that Mimir's own hook made it ask is
    /// one, and the core knows it: it names no agent then (`docs/SPEC.md`,
    /// "Der Agent fragt gerade selbst etwas").
    pub(in crate::access) fn may_talk(&self, tool: &Tool) -> bool {
        let Some(pane) = tool.pane().filter(|_| is_talk(tool)) else {
            return false;
        };
        // Auto mode first: that look ends what a locked vault ends.
        if !self.auto_mode(pane) {
            return false;
        }
        if !self.standing_counts() {
            return false;
        }
        let state = self.state();
        let steered = state
            .auto
            .typing
            .get(&pane)
            .is_some_and(|typing| typing.steered);
        state.auto.open && state.has_auto(pane) && !steered && !state.is_in_doubt(pane)
    }

    /// Waits for the turn of a call that types into a pane while the user's
    /// switch is on; `None` for every other call, at once. One that goes in
    /// without a question (`unasked`) also waits until [`TALK_PAUSE`] is over
    /// since the last one. The turn is held until the call was carried out
    /// ([`Gate::has_typed`]).
    pub(in crate::access) async fn turn_to_type(&self, tool: &Tool, unasked: bool) -> Option<Turn> {
        let pane = typed_pane(tool)?;
        let turn = {
            let mut state = self.state();
            if !state.auto.open {
                return None;
            }
            Arc::clone(&state.auto.typing.entry(pane).or_default().turn)
        };
        let held = turn.lock_owned().await;
        if unasked {
            let ready = {
                let state = self.state();
                let pause = state.auto.talk_pause.unwrap_or(TALK_PAUSE);
                let typed = state.auto.typing.get(&pane).and_then(|typing| typing.typed);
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
        if let Some(typing) = state.auto.typing.get_mut(&turn.pane) {
            typing.typed = Some(Instant::now());
        }
    }

    /// How long nothing goes in unasked after the last thing; tests set it
    /// so that they need not wait.
    pub fn set_talk_pause(&self, pause: Duration) {
        self.state().auto.talk_pause = Some(pause);
    }
}
