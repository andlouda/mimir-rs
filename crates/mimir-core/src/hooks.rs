//! What the hooks of Claude Code tell about the agent of a pane, and how
//! the core takes it: the line a hook sends, the proof of the pane it
//! comes from, and what the core keeps of it for each pane.
//!
//! Claude Code runs `mimir-hook` for the events of a session. The hook
//! sends one line to the socket of the running Mimir (`crate::hook_server`)
//! with the mark of its pane and a few plain fields of the event. The core
//! takes none of it at its word:
//!
//! - **The line** is read again by the rules of the hook program, strictly:
//!   a key that does not belong there, a field of another form or a version
//!   other than 1 and the whole line is dropped ([`parse_line`]).
//! - **The pane** is the core's to decide, by the processes: a pane on this
//!   machine is proven if its first process is the process that sent the
//!   line or one of its ancestors ([`prove`]). The mark is only a claim. If
//!   it is the mark of a pane of this run, only that pane can be proven; if
//!   no pane of this run has it (a session of tmux that an earlier run of
//!   Mimir opened), exactly one pane must be proven. A pane on an SSH host
//!   is never proven: its programs run on another machine.
//! - **What is kept** is the state of the agent, the tool that runs, the id
//!   of the session and its file ([`HookState`]), nothing an agent or the
//!   user said. The file is taken only where Claude Code keeps the
//!   sessions, below the home of the user, for exactly this session.
//!
//! What a hook said is the first source of what an agent does; reading its
//! session file stays the way for every pane that has no hook state.

use std::path::{Component, Path};
use std::sync::Arc;

use mimir_agents::claude::is_session_id;
use mimir_agents::{adapter, AnswerKeys, AGENT_OF_UNNAMED_LINES};
use mimir_proto::{
    AgentEvent, AgentEventKind, AgentKind, AgentState, PaneAgent, PaneId, RunningTool, WaitsFor,
};
use serde_json::Value;

use crate::agent::{Hooked, Root};
use crate::host::{HomePath, Host};
use crate::pane_mark::PaneMark;

pub(crate) mod bound;
pub(crate) mod calls;
pub(crate) mod reconcile;

/// The variable that holds the path of the socket in the environment of a
/// pane on this machine.
pub const SOCKET_VARIABLE: &str = "MIMIR_HOOK_SOCKET";
/// The version of the line, as it stands in its key `v`.
pub const LINE_VERSION: u64 = 1;
/// The most bytes of a line, its line break included.
pub const MAX_LINE: usize = 4096;
/// The most open calls of subagents and the most subagents that are kept
/// for a pane.
pub(crate) const MAX_OPEN: usize = 64;

/// The word of an event in the audit log: one of
/// [`crate::audit::HOOK_EVENTS`]. The words are in logs that were written
/// already, so they stay as they are.
pub(crate) fn audit_word(event: &AgentEvent) -> &'static str {
    if event.by_notice {
        return "hook_notification";
    }
    match event.kind {
        AgentEventKind::SessionBegan | AgentEventKind::SessionWentOn => "hook_session_start",
        AgentEventKind::SessionEnded => "hook_session_end",
        AgentEventKind::Prompt => "hook_user_prompt_submit",
        AgentEventKind::CallBegan => "hook_pre_tool_use",
        AgentEventKind::CallEnded => "hook_post_tool_use",
        AgentEventKind::CallFailed => "hook_post_tool_use_failure",
        AgentEventKind::AsksPermission => "hook_permission_request",
        AgentEventKind::AsksInput | AgentEventKind::Idle | AgentEventKind::OtherNotice => {
            "hook_notification"
        }
        AgentEventKind::TurnEnded => "hook_stop",
        AgentEventKind::SubagentBegan => "hook_subagent_start",
        AgentEventKind::SubagentEnded => "hook_subagent_stop",
        AgentEventKind::HistoryShortens => "hook_pre_compact",
    }
}

/// The word in the audit log for a line that is no message of a hook.
pub const INVALID_WORD: &str = "hook_invalid";

/// Reads a line of a hook: `{"v":1,"mark":"<mark>","event":{...}}` and
/// nothing else, at most [`MAX_LINE`] bytes (without its line break), with
/// `"agent":"<id>"` beside it where the hook is not one of
/// [`AGENT_OF_UNNAMED_LINES`]. The event is in the words of its agent and
/// read by its adapter ([`mimir_agents::Adapter::event`]). `None` for
/// anything else: a key too many, a field of another form, a value that is
/// no text, another version, an agent Mimir does not know or takes no
/// hooks of.
pub fn parse_line(line: &[u8]) -> Option<(PaneMark, AgentEvent)> {
    if line.len() > MAX_LINE {
        return None;
    }
    let Ok(Value::Object(mut fields)) = serde_json::from_slice::<Value>(line) else {
        return None;
    };
    if fields.remove("v")?.as_u64()? != LINE_VERSION {
        return None;
    }
    let mark = match fields.remove("mark")? {
        Value::String(mark) => PaneMark::parse(&mark)?,
        _ => return None,
    };
    let agent = match fields.remove("agent") {
        None => AGENT_OF_UNNAMED_LINES,
        Some(Value::String(id)) => AgentKind::from_id(&id)?,
        Some(_) => return None,
    };
    let Value::Object(event) = fields.remove("event")? else {
        return None;
    };
    if !fields.is_empty() {
        return None;
    }
    Some((mark, adapter(agent).event(event)?))
}

/// The panes a line may be for, as the core sees them when it comes: the
/// pane whose mark the line claims, if it is one of this run, and the panes
/// on this machine with where their first process is found. Only the
/// claimed one if there is a claim.
pub(crate) struct Candidates {
    /// The host the first process of a session is asked of.
    pub(crate) host: Arc<dyn Host>,
    pub(crate) claimed: Option<PaneId>,
    /// The claimed pane is one on this machine.
    pub(crate) claimed_here: bool,
    pub(crate) panes: Vec<(PaneId, Root)>,
}

/// [`crate::lineage::ancestry`] by the numbers alone, for the tests of what
/// an ancestry proves: every process of theirs started at the same moment.
#[cfg(test)]
fn ancestry(peer: u32, mut parent_of: impl FnMut(u32) -> Option<u32>) -> Option<Vec<u32>> {
    let mut look =
        |process| parent_of(process).map(|parent| crate::lineage::Seen { parent, started: 0 });
    let chain = crate::lineage::ancestry(crate::lineage::ProcessId::made(peer, 0), &mut look)?;
    Some(chain.into_iter().map(|process| process.number).collect())
}

/// The pane a line is taken for, of the candidates with the number of their
/// first process: the claimed pane if its first process is in the
/// ancestry; without a claim the one pane whose first process is, if there
/// is exactly one.
pub(crate) fn proven_among(
    chain: &[u32],
    claimed: Option<PaneId>,
    roots: &[(PaneId, u32)],
) -> Option<PaneId> {
    let mut proven = roots
        .iter()
        .filter(|(_, first)| chain.contains(first))
        .map(|(pane, _)| *pane);
    match claimed {
        Some(claimed) => proven.any(|pane| pane == claimed).then_some(claimed),
        None => {
            let one = proven.next()?;
            proven.next().is_none().then_some(one)
        }
    }
}

/// [`ancestry`] and [`proven_among`] in one: the pane a line of the process
/// `peer` is for, or `None` if none is proven. (The server reads the
/// ancestry first, while the sender waits, and asks the core afterwards.)
#[cfg(test)]
pub(crate) fn prove(
    peer: u32,
    claimed: Option<PaneId>,
    roots: &[(PaneId, u32)],
    parent_of: impl FnMut(u32) -> Option<u32>,
) -> Option<PaneId> {
    proven_among(&ancestry(peer, parent_of)?, claimed, roots)
}

/// The parent of a process of this machine, from `/proc/<pid>/stat`.
#[cfg(test)]
fn parent_in_proc(process: u32) -> Option<u32> {
    crate::lineage::seen_in_proc(process).map(|seen| seen.parent)
}

impl HookState {
    /// Whether the agent waits for the user: a permission or a question.
    /// Sitting idle at its own prompt is no such wait, nor is one for its
    /// own subagents.
    pub(crate) fn asks_the_user(&self) -> bool {
        self.state == Some(AgentState::Waiting) && self.waits_for != Some(WaitsFor::Subagents)
    }

    /// How many calls are open that may still ask the user something. A call
    /// that only waits for its subagent is none, where its tool is known.
    pub(crate) fn calls_that_may_ask(&self) -> usize {
        self.calls
            .open_calls()
            .saturating_sub(self.open_tasks.len())
    }

    /// Whether an event is of another session than the one kept: of an agent
    /// this one started itself. Where events name none, any may be while
    /// such a session runs.
    pub(crate) fn is_of_another(&self, event: &AgentEvent) -> bool {
        match &event.session {
            None => self.inner > 0,
            Some(session) if self.is_remote() => {
                self.host_session.as_ref().is_some_and(|own| own != session)
            }
            Some(session) => self.session_id != *session,
        }
    }

    /// Whether an event is the kept session's, and says so where its lines
    /// do: one without a session is not, once another line named it. For what
    /// an event takes away ([`crate::core`], `own_question_heard`).
    ///
    /// Asked of what was kept **before** the event: one that names a session
    /// nobody knew takes the place of the one that is kept, and would speak
    /// for its question ([`HookState::was_kept`]).
    pub(crate) fn is_of_the_kept(&self, event: &AgentEvent) -> bool {
        let names_what_others_name =
            event.session.is_some() || (self.is_remote() && self.host_session.is_none());
        names_what_others_name && !self.is_of_another(event)
    }

    /// [`HookState::is_of_the_kept`] of the state from before an event. Where
    /// none was kept any session may be the one of the pane.
    pub(crate) fn was_kept(before: Option<&Self>, event: &AgentEvent) -> bool {
        before.is_none_or(|kept| kept.is_of_the_kept(event))
    }
}

/// What the core keeps of the hooks of the agent of a pane. Nothing an
/// agent or the user said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HookState {
    /// Whose hooks they are.
    pub(crate) agent: AgentKind,
    /// The session the hooks are about.
    pub(crate) session_id: String,
    /// Its file below the home of the user, as a hook named it and only if
    /// it is where Claude Code keeps the sessions.
    pub(crate) transcript: Option<HomePath>,
    /// What the agent does; `None` while no event has said it.
    pub(crate) state: Option<AgentState>,
    /// The tool call that runs: from its `PreToolUse` until its end or the
    /// end of the turn.
    pub(crate) running: Option<RunningTool>,
    /// When the last event came, in milliseconds since the Unix epoch. For
    /// the inbox, which is to say since when an agent waits.
    #[allow(dead_code)]
    pub(crate) last_ms: u64,
    /// The ids of the calls of the tools `Agent` and `Task` that have not
    /// ended, at most [`MAX_OPEN`].
    pub(crate) open_tasks: Vec<String>,
    /// The ids of the subagents that have started and not stopped, at most
    /// [`MAX_OPEN`].
    pub(crate) subagents: Vec<String>,
    /// Subagents that have started and not stopped, counted without ids:
    /// over SSH the events carry none ([`apply_remote`]). At most
    /// [`MAX_OPEN`], never below 0.
    pub(crate) counted: u32,
    /// What the agent waits for, if anything: a permission, an input, or
    /// its subagents.
    pub(crate) waits_for: Option<WaitsFor>,
    /// The turn of the agent ended (`Stop`) while subagents ran: it works
    /// on through them until the last one is over, and is then done.
    pub(crate) turn_ended: bool,
    /// The calls that are open and the questions to the user among them
    /// ([`calls`]): while one is open the agent waits for the user,
    /// whatever its other calls do.
    pub(crate) calls: calls::Calls,
    /// What `state` and `waits_for` said beneath an open question, to come
    /// back to when it is over.
    under: Option<(Option<AgentState>, Option<WaitsFor>)>,
    /// The number of the agent's process this state is of, once a round
    /// found it ([`bound`]): a round that finds another one there drops
    /// the state.
    pub(crate) bound: Option<u32>,
    /// Sessions that started inside the kept one and have not ended, as
    /// far as an SSH host tells ([`bound`]): a program of its own the
    /// agent started. Its end is not the agent's.
    pub(crate) inner: u32,
    /// When the last of them started, in milliseconds since the Unix
    /// epoch.
    pub(crate) inner_since_ms: u64,
    /// Lines of this pane that were lost to a limit since the counts were
    /// last known to be right ([`reconcile`]): what is kept may be wrong.
    pub(crate) lost: u32,
    /// The session the lines of an SSH host name, once one named one
    /// ([`bound::named_session`]). Never shown or logged.
    pub(crate) host_session: Option<String>,
    /// When the first event of this state came: an answer of a host to a
    /// question older than that says nothing of it ([`bound::at_round`]).
    pub(crate) born_ms: u64,
    /// The Claude Code process whose hooks told the kept session, on this
    /// machine, once the hook server named one ([`bound::is_inner`]).
    pub(crate) sender: Option<u32>,
    /// When the last line of that session came, in milliseconds since the
    /// Unix epoch.
    pub(crate) own_ms: u64,
}

impl HookState {
    fn new(agent: AgentKind, session_id: &str) -> Self {
        Self {
            agent,
            session_id: session_id.to_owned(),
            transcript: None,
            state: None,
            running: None,
            last_ms: 0,
            open_tasks: Vec::new(),
            subagents: Vec::new(),
            counted: 0,
            waits_for: None,
            turn_ended: false,
            calls: calls::Calls::default(),
            under: None,
            bound: None,
            inner: 0,
            inner_since_ms: 0,
            lost: 0,
            born_ms: 0,
            host_session: None,
            sender: None,
            own_ms: 0,
        }
    }

    /// Takes the question off the state: what stood beneath it is there
    /// again.
    fn uncover(&mut self) {
        if let Some((state, waits_for)) = self.under.take() {
            self.state = state;
            self.waits_for = waits_for;
        }
    }

    /// Puts the open question over the state, if there is one: the agent
    /// waits for the user.
    fn cover(&mut self) {
        if let Some(what) = self.calls.asking() {
            self.under = Some((self.state, self.waits_for));
            self.state = Some(AgentState::Waiting);
            self.waits_for = Some(what);
        }
    }

    /// The user typed into the pane: what of it answers a question of
    /// Claude Code ends the oldest one it can answer ([`calls`]). True if
    /// a question ended.
    pub(crate) fn answer_seen(&mut self, keys: AnswerKeys) -> bool {
        self.uncover();
        let answered = self.calls.answered(keys);
        self.cover();
        answered
    }

    /// The keys of the user the pane has taken, as the agent of this state
    /// reads them ([`mimir_agents::Adapter::answer_keys`]).
    pub(crate) fn keys_of(&self, bytes: &[u8]) -> AnswerKeys {
        adapter(self.agent).answer_keys(bytes)
    }

    /// Whether this is what the hooks of an agent on an SSH host said
    /// ([`apply_remote`]): no session, no tool names, subagents counted.
    pub(crate) fn is_remote(&self) -> bool {
        self.session_id == REMOTE_SESSION
    }

    /// How many subagents run: the larger of the open calls of `Agent` or
    /// `Task` and the subagents that have started and not stopped, so that
    /// one subagent is not counted twice. At most [`MAX_OPEN`].
    pub(crate) fn subagent_count(&self) -> u32 {
        let counted = usize::try_from(self.counted).unwrap_or(MAX_OPEN);
        let count = self
            .open_tasks
            .len()
            .max(self.subagents.len().saturating_add(counted))
            .min(MAX_OPEN);
        u32::try_from(count).unwrap_or(0)
    }

    /// What a round shows of it: the state and, while the agent works, the
    /// tool that runs. `None` while no event has said what the agent does.
    pub(crate) fn seen(&self) -> Option<Hooked> {
        let state = self.state?;
        Some(Hooked {
            agent: self.agent,
            state,
            running: self
                .running
                .clone()
                .filter(|_| state == AgentState::Working),
            subagents: self.subagent_count(),
            waits_for: self.waits_for,
            tool_from_file: self.is_remote(),
            doubt: self.lost > 0,
        })
    }
}

/// Adds a text to a set of at most [`MAX_OPEN`].
fn add(set: &mut Vec<String>, text: &str) {
    if set.len() < MAX_OPEN && !set.iter().any(|known| known == text) {
        set.push(text.to_owned());
    }
}

/// What the core keeps of a pane after an event, from what it kept before.
/// `None` if nothing is kept: after `SessionEnd`, and for an event without
/// a session when nothing was kept.
///
/// - `SessionStart`: the agent waits for its first prompt (done), no tool
///   runs. A session other than the one kept replaces everything.
/// - `UserPromptSubmit`: it works. `PreToolUse`: it works and the tool
///   runs. `PostToolUse`, `PostToolUseFailure`: it works, no tool runs.
/// - `PermissionRequest`, the notice `permission_prompt`: it waits for a
///   permission. The notices `elicitation_dialog`, `agent_needs_input`: it
///   waits for an input.
/// - `Stop`, the notice `idle_prompt`: it is done, no tool runs; but while
///   subagents run (open calls of `Agent` or `Task`, `SubagentStart` without
///   its `SubagentStop`) it works and waits for them, and is done when the
///   last of them is over. Tool events of a subagent (with an `agent_id`)
///   in that time leave it waiting for them. Other notices change nothing.
/// - A prompt, a tool event of the agent itself and `SessionStart` end
///   every wait.
/// - `SessionEnd`: nothing is kept.
///
/// An event of another session than the one kept starts anew with it.
///
/// For an event of which the hook server knows whose hook sent
/// it: `sender` is the Claude Code process nearest above the sender of the
/// line ([`bound::nearest`]). An event of another session from another
/// process than the kept session's is a Claude Code the agent started
/// itself ([`bound::is_inner`]): it changes nothing of the pane, except
/// that a question to the user is never hidden, whoever asks.
pub(crate) fn apply_from(
    before: Option<HookState>,
    event: &AgentEvent,
    now_ms: u64,
    home: Option<&Path>,
    sender: Option<u32>,
) -> Option<HookState> {
    let before = match bound::of_this_agent(before, event, now_ms, false) {
        bound::Taken::Kept(kept) => return Some(kept),
        bound::Taken::Open(before) => before,
    };
    if bound::is_inner(before.as_ref(), event, sender) {
        return match before {
            Some(kept) if event.kind.asks_the_user() => Some(change(kept, event, now_ms, false)),
            other => other,
        };
    }
    if bound::is_compaction(before.as_ref(), event) {
        // The session goes on after it was made shorter: nothing of what
        // the agent does has changed.
        return before.map(|mut kept| {
            kept.last_ms = now_ms;
            kept
        });
    }
    let Some(session) = event.session.as_deref() else {
        // Without a session: the end of the one kept, or for it.
        return match event.kind {
            AgentEventKind::SessionEnded => None,
            _ => before.map(|kept| change(kept, event, now_ms, false)),
        };
    };
    if event.kind == AgentEventKind::SessionEnded {
        // Another session that ends (a program of its own the agent
        // started) is not the one of the pane.
        return before.filter(|kept| kept.session_id != session);
    }
    let mut kept = match before {
        Some(kept) if kept.session_id == session => kept,
        _ => HookState::new(event.agent, session),
    };
    kept.sender = sender.or(kept.sender);
    if let Some(file) = event
        .session_file
        .as_deref()
        .zip(home)
        .and_then(|(path, home)| transcript_file(path, home, session))
    {
        kept.transcript = Some(file);
    }
    Some(change(kept, event, now_ms, false))
}

/// The session a [`HookState`] of a pane on an SSH host is kept under: the
/// hooks there send no session id. No id of Claude Code has this form.
pub(crate) const REMOTE_SESSION: &str = "~ssh";

/// What the core keeps of a pane on an SSH host after an event of its
/// hooks, from what it kept before. The events there carry no tool name,
/// and ids only if the command on the host passes them on
/// ([`AgentEvent::fits_host_command`]). With ids the calls are told apart as on this
/// machine ([`calls`]) and another session is known by its name
/// ([`bound::named_session`]); without them:
///
/// - `SessionStart` starts anew, `SessionEnd` keeps nothing.
/// - Subagents are counted from `SubagentStart` and `SubagentStop`, at
///   most [`MAX_OPEN`] and never below 0; not paired by id.
/// - After the turn of the agent ended while subagents ran, every tool
///   event is one of a subagent (the agent itself calls no tool until the
///   next prompt): it leaves the agent waiting for its subagents.
/// - Everything else as [`apply`] says.
pub(crate) fn apply_remote(
    before: Option<HookState>,
    event: &AgentEvent,
    now_ms: u64,
) -> Option<HookState> {
    let before = match bound::of_this_agent(before, event, now_ms, true) {
        bound::Taken::Kept(kept) => return Some(kept),
        bound::Taken::Open(before) => before,
    };
    if bound::spares_the_question(before.as_ref(), event)
        || bound::is_remote_compaction(before.as_ref(), event)
    {
        return before.map(|mut kept| {
            kept.last_ms = now_ms;
            kept
        });
    }
    // A session that starts or ends inside the one kept is not the
    // agent's: nothing of it restarts or ends what is kept ([`bound`]).
    // Where the line names its session, the name says it; else the
    // sessions are counted.
    let taken = if event.session.is_some() {
        bound::named_session(before, event, now_ms)
    } else {
        bound::inner_event(before, event, now_ms)
    };
    let before = match taken {
        bound::Taken::Kept(kept) => return Some(kept),
        bound::Taken::Open(before) => before,
    };
    let mut kept = match (event.kind, before) {
        (AgentEventKind::SessionEnded, _) => return None,
        (AgentEventKind::SessionBegan | AgentEventKind::SessionWentOn, _) | (_, None) => {
            HookState::new(event.agent, REMOTE_SESSION)
        }
        (_, Some(kept)) => kept,
    };
    if let Some(session) = &event.session {
        if kept.host_session.is_none() {
            kept.host_session = Some(session.clone());
        }
        if kept.host_session.as_ref() == Some(session) {
            kept.own_ms = now_ms;
        }
    }
    Some(change(kept, event, now_ms, true))
}

/// The change an event makes to what is kept of its session: which calls
/// are open and which of them ask the user ([`calls`]), what the agent
/// does beneath that ([`change_beneath`]), and the question over it.
fn change(mut kept: HookState, event: &AgentEvent, now_ms: u64, remote: bool) -> HookState {
    if kept.born_ms == 0 {
        kept.born_ms = now_ms;
    }
    kept.uncover();
    // Before the counts are healed: whether subagents ran is what a prompt
    // has to know to tell that its reset may be wrong (finding AS-2).
    let subagents_run = kept.subagent_count() > 0;
    reconcile::heal(&mut kept, event, now_ms);
    kept.last_ms = now_ms;
    kept.calls.take(event, remote, subagents_run);
    change_beneath(&mut kept, event, now_ms, remote);
    // A question that is still open stands over whatever the agent does
    // beneath it, "done" included: a pane whose dialog is open is never
    // shown as working or done (review finding AS-3).
    kept.cover();
    kept
}

/// What the agent does after an event, without the questions to the user.
fn change_beneath(kept: &mut HookState, event: &AgentEvent, now_ms: u64, remote: bool) {
    // An event of a tool that a subagent calls, after the turn of the agent
    // ended: the agent itself does nothing new, it still waits for its
    // subagents (a permission the subagent asked for has been answered).
    // Over SSH there is no id to tell: after the end of the turn every tool
    // event is a subagent's.
    // A line that names its call but no subagent is the agent's own.
    let of_a_subagent = ((remote && event.call.is_none()) || event.subagent.is_some())
        && matches!(
            event.kind,
            AgentEventKind::CallBegan | AgentEventKind::CallEnded | AgentEventKind::CallFailed
        );
    if kept.turn_ended && of_a_subagent {
        kept.state = Some(AgentState::Working);
        kept.running = None;
        kept.waits_for = Some(WaitsFor::Subagents);
        return;
    }
    // A question to the user comes from an agent in its turn: it works
    // beneath the question, unless it waits for its subagents already.
    if event.kind.asks_the_user() {
        if !kept.turn_ended {
            kept.state = Some(AgentState::Working);
            kept.waits_for = None;
        }
        return;
    }
    match event.kind {
        AgentEventKind::SessionBegan | AgentEventKind::SessionWentOn => {
            kept.state = Some(AgentState::Done);
            kept.running = None;
            kept.waits_for = None;
            kept.turn_ended = false;
        }
        // Idle at its prompt: as at the end of its turn.
        AgentEventKind::TurnEnded | AgentEventKind::Idle => end_turn(kept),
        AgentEventKind::Prompt => {
            kept.state = Some(AgentState::Working);
            kept.running = None;
            kept.waits_for = None;
            kept.turn_ended = false;
        }
        AgentEventKind::CallBegan => {
            kept.state = Some(AgentState::Working);
            kept.running = event.tool.as_ref().map(|name| RunningTool {
                name: name.clone(),
                since_ms: Some(now_ms),
            });
            kept.waits_for = None;
            kept.turn_ended = false;
            if let (true, Some(id)) = (event.starts_subagent, &event.call) {
                add(&mut kept.open_tasks, id);
            }
        }
        AgentEventKind::CallEnded | AgentEventKind::CallFailed => {
            if let Some(id) = &event.call {
                kept.open_tasks.retain(|open| open != id);
            }
            if kept.turn_ended && event.starts_subagent {
                // A subagent of the ended turn is over.
                end_turn(kept);
            } else {
                kept.state = Some(AgentState::Working);
                kept.running = None;
                kept.waits_for = None;
                kept.turn_ended = false;
            }
        }
        // Asked above.
        AgentEventKind::AsksPermission | AgentEventKind::AsksInput => {}
        AgentEventKind::SubagentBegan => match &event.subagent {
            Some(id) => add(&mut kept.subagents, id),
            None if remote => {
                let most = u32::try_from(MAX_OPEN).unwrap_or(u32::MAX);
                kept.counted = kept.counted.saturating_add(1).min(most);
            }
            None => {}
        },
        AgentEventKind::SubagentEnded => {
            match &event.subagent {
                Some(id) => kept.subagents.retain(|open| open != id),
                None if remote => kept.counted = kept.counted.saturating_sub(1),
                None => {}
            }
            if kept.turn_ended {
                end_turn(kept);
            }
        }
        AgentEventKind::SessionEnded
        | AgentEventKind::HistoryShortens
        | AgentEventKind::OtherNotice => {}
    }
}

/// The turn of the agent is over, or it waits idle at its prompt: it is
/// done, unless subagents still run. Then it is neither done nor does it
/// wait for the user: it works, waiting for its subagents, until the last
/// one is over.
fn end_turn(kept: &mut HookState) {
    kept.running = None;
    if kept.subagent_count() > 0 {
        kept.state = Some(AgentState::Working);
        kept.waits_for = Some(WaitsFor::Subagents);
        kept.turn_ended = true;
    } else {
        kept.state = Some(AgentState::Done);
        kept.waits_for = None;
        kept.turn_ended = false;
    }
}

/// The session file a hook named, as a place below the home of the user:
/// only `<home>/.claude/projects/<one plain name>/<session>.jsonl`.
/// `None` for every other path.
pub(crate) fn transcript_file(path: &str, home: &Path, session: &str) -> Option<HomePath> {
    if !is_session_id(session) || !home.is_absolute() {
        return None;
    }
    let below = Path::new(path).strip_prefix(home).ok()?;
    let names: Vec<String> = below
        .components()
        .map(|part| match part {
            Component::Normal(name) => name.to_str().map(str::to_owned),
            _ => None,
        })
        .collect::<Option<_>>()?;
    let file = format!("{session}{}", mimir_agents::SESSION_ENDING);
    match names.as_slice() {
        [claude, projects, _, name]
            if claude == crate::agent::CLAUDE_DIRECTORY
                && projects == mimir_agents::PROJECTS_DIRECTORY
                && *name == file =>
        {
            HomePath::new(names)
        }
        _ => None,
    }
}

/// Keeps the hook state of the panes in which a round found Claude Code,
/// and forgets the rest: an agent that is gone takes what its hooks said
/// with it. As [`keep_while_told`] for a round in which every host
/// answered.
#[cfg(test)]
pub(crate) fn keep_where_claude_runs(
    states: &mut std::collections::HashMap<PaneId, HookState>,
    agents: &[PaneAgent],
) {
    keep_while_told(states, agents, &std::collections::HashSet::new());
}

/// What a round leaves of the hook states: a state once told by a hook
/// stays until something says that it is over. That is a newer event or
/// the end of the session (both [`apply`] and [`apply_remote`] take care
/// of), or a round in which the host of the pane answered and did not find
/// Claude Code there: the agent has ended, the program of the pane has
/// ended, or the host said that the connection has ended. A pane the round
/// did not ask about has no program Mimir could ask for (it has ended) or
/// is on a host that is not looked at; its state goes, too.
///
/// A host that did not answer (`unanswered`: too slow, or failed) says
/// nothing of its panes, so their states stay: only an answer may take
/// them, never the lack of one.
pub(crate) fn keep_while_told(
    states: &mut std::collections::HashMap<PaneId, HookState>,
    agents: &[PaneAgent],
    unanswered: &std::collections::HashSet<PaneId>,
) {
    states.retain(|pane, kept| {
        unanswered.contains(pane)
            || agents
                .iter()
                .any(|agent| agent.pane == *pane && agent.kind == kept.agent)
    });
}

/// The agent of a pane whose host did not answer a round, as the round
/// before listed it (`before`) with what its hooks tell now (`kept`):
/// listed on, so that the window does not show it as gone while the host
/// is slow. Only the agent whose hooks they are, and only while the
/// hooks have told what it does; `None` otherwise, and the pane is then
/// left out as before. The tool that runs is the one the hooks name and
/// none where they name none (over SSH): what the session file said is
/// not read again here.
pub(crate) fn told_agent(before: &PaneAgent, kept: &HookState) -> Option<PaneAgent> {
    if before.kind != kept.agent {
        return None;
    }
    let Hooked {
        agent: _,
        state,
        running,
        subagents,
        waits_for,
        tool_from_file: _,
        doubt: _,
    } = kept.seen()?;
    Some(PaneAgent {
        pane: before.pane,
        kind: before.kind,
        directory: before.directory.clone(),
        state,
        running,
        from_hooks: true,
        subagents,
        waits_for,
    })
}

/// The rules of this module for events as the hooks of Claude Code tell
/// them: the tests write the events of a real agent, and so hold its
/// adapter and the rules together.
#[cfg(test)]
pub(crate) mod told_by_claude {
    use std::path::Path;

    pub(crate) use mimir_agents::claude::{HookEvent, HookEventName};

    use super::HookState;

    pub(crate) fn apply(
        before: Option<HookState>,
        event: &HookEvent,
        now_ms: u64,
        home: Option<&Path>,
    ) -> Option<HookState> {
        apply_from(before, event, now_ms, home, None)
    }

    pub(crate) fn apply_from(
        before: Option<HookState>,
        event: &HookEvent,
        now_ms: u64,
        home: Option<&Path>,
        sender: Option<u32>,
    ) -> Option<HookState> {
        super::apply_from(before, &event.clone().neutral(), now_ms, home, sender)
    }

    pub(crate) fn apply_remote(
        before: Option<HookState>,
        event: &HookEvent,
        now_ms: u64,
    ) -> Option<HookState> {
        super::apply_remote(before, &event.clone().neutral(), now_ms)
    }

    /// The word of an event of this name in the audit log.
    pub(crate) fn audit_word_of(name: HookEventName) -> &'static str {
        super::audit_word(&HookEvent::named(name).neutral())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::told_by_claude::{
        apply, apply_from, apply_remote, audit_word_of, HookEvent, HookEventName,
    };
    use super::*;
    use crate::lineage::MAX_ANCESTRY;

    const MARK: &str = "0123456789abcdef0123456789abcdef";
    const SESSION: &str = "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10";

    fn line(event: Value) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({"v": 1, "mark": MARK, "event": event})).unwrap()
    }

    fn event(name: HookEventName) -> HookEvent {
        HookEvent {
            name,
            session_id: Some(SESSION.to_owned()),
            transcript_path: None,
            tool_name: None,
            tool_use_id: None,
            agent_id: None,
            notification_type: None,
            source: None,
            reason: None,
        }
    }

    #[test]
    fn every_event_has_its_own_word_in_the_audit_log() {
        let words: Vec<&str> = HookEventName::ALL
            .into_iter()
            .map(audit_word_of)
            // A line of the record of the agents has its own word, and so
            // have entries of the record that a size pushed out.
            .chain([
                crate::record::AUDIT_WORD,
                crate::record::DROPPED_WORD,
                INVALID_WORD,
            ])
            .collect();
        assert_eq!(words, crate::audit::HOOK_EVENTS);
        // A notice is logged as one, whatever it asks: the request of the
        // call has the other word.
        for kind in ["permission_prompt", "elicitation_dialog", "idle_prompt"] {
            assert_eq!(audit_word(&notice(kind).neutral()), "hook_notification");
        }
        for event in HookEventName::ALL {
            assert_eq!(HookEventName::from_name(event.name()), Some(event));
        }
        assert_eq!(HookEventName::from_name("stop"), None);
        assert_eq!(HookEventName::from_name("Stop "), None);
    }

    #[test]
    fn a_line_with_every_field_in_its_form_is_read() {
        let read = parse_line(&line(serde_json::json!({
            "hook_event_name": "PreToolUse",
            "session_id": SESSION,
            "transcript_path": "/home/u/.claude/projects/-home-u-proj/x.jsonl",
            "tool_name": "mcp__mimir__read_pane",
            "tool_use_id": "toolu_01AB-c",
            "agent_id": "a_1-B",
            "notification_type": "permission_prompt",
            "source": "startup",
            "reason": "other",
        })));
        let (mark, event) = read.expect("the line is read");
        assert_eq!(mark.as_str(), MARK);
        assert_eq!(
            event,
            HookEvent {
                name: HookEventName::PreToolUse,
                session_id: Some(SESSION.to_owned()),
                transcript_path: Some("/home/u/.claude/projects/-home-u-proj/x.jsonl".to_owned()),
                tool_name: Some("mcp__mimir__read_pane".to_owned()),
                tool_use_id: Some("toolu_01AB-c".to_owned()),
                agent_id: Some("a_1-B".to_owned()),
                notification_type: Some("permission_prompt".to_owned()),
                source: Some("startup".to_owned()),
                reason: Some("other".to_owned()),
            }
            .neutral()
        );
        // The name alone is an event.
        let (_, event) = parse_line(&line(serde_json::json!({"hook_event_name": "Stop"}))).unwrap();
        assert_eq!(event, HookEvent::named(HookEventName::Stop).neutral());
    }

    #[test]
    fn a_line_that_is_not_exactly_a_message_of_a_hook_is_dropped_whole() {
        let stop = serde_json::json!({"hook_event_name": "Stop", "session_id": SESSION});
        let wrong: Vec<Vec<u8>> = vec![
            Vec::new(),
            b"garbage".to_vec(),
            b"[1,2]".to_vec(),
            // Another version, no version, a version that is no number.
            serde_json::to_vec(&serde_json::json!({"v": 2, "mark": MARK, "event": stop})).unwrap(),
            serde_json::to_vec(&serde_json::json!({"mark": MARK, "event": stop})).unwrap(),
            serde_json::to_vec(&serde_json::json!({"v": "1", "mark": MARK, "event": stop}))
                .unwrap(),
            // A mark that is none, no mark.
            serde_json::to_vec(&serde_json::json!({"v": 1, "mark": "ABC", "event": stop})).unwrap(),
            serde_json::to_vec(&serde_json::json!({"v": 1, "event": stop})).unwrap(),
            // A key too many at the top and in the event.
            serde_json::to_vec(
                &serde_json::json!({"v": 1, "mark": MARK, "event": stop, "prompt": "x"}),
            )
            .unwrap(),
            line(serde_json::json!({"hook_event_name": "Stop", "prompt": "rm -rf /"})),
            line(serde_json::json!({"hook_event_name": "Stop", "message": "hi"})),
            line(serde_json::json!({"hook_event_name": "Stop", "cwd": "/home/u"})),
            // No event, an event that is no object, no name, an unknown name.
            serde_json::to_vec(&serde_json::json!({"v": 1, "mark": MARK, "event": "Stop"}))
                .unwrap(),
            line(serde_json::json!({"session_id": SESSION})),
            line(serde_json::json!({"hook_event_name": "Bogus"})),
            line(serde_json::json!({"hook_event_name": 7})),
            // A field of another form, or no text.
            line(serde_json::json!({"hook_event_name": "Stop", "session_id": "a b"})),
            line(serde_json::json!({"hook_event_name": "Stop", "session_id": "x".repeat(65)})),
            line(serde_json::json!({"hook_event_name": "Stop", "session_id": ""})),
            line(serde_json::json!({"hook_event_name": "Stop", "session_id": 5})),
            line(serde_json::json!({"hook_event_name": "Stop", "session_id": null})),
            line(serde_json::json!({"hook_event_name": "Stop", "transcript_path": "a/b"})),
            line(serde_json::json!({"hook_event_name": "Stop", "transcript_path": "/a\nb"})),
            line(serde_json::json!({
                "hook_event_name": "Stop",
                "transcript_path": format!("/{}", "x".repeat(1024)),
            })),
            line(serde_json::json!({"hook_event_name": "Stop", "tool_name": "x".repeat(49)})),
            line(serde_json::json!({"hook_event_name": "Stop", "tool_name": "Ba sh"})),
            line(serde_json::json!({"hook_event_name": "Stop", "tool_use_id": "a.b"})),
            line(serde_json::json!({"hook_event_name": "Stop", "agent_id": "a/b"})),
            line(serde_json::json!({"hook_event_name": "Stop", "source": "Startup"})),
            line(serde_json::json!({"hook_event_name": "Stop", "reason": "x".repeat(33)})),
            line(serde_json::json!({"hook_event_name": "Stop", "notification_type": "a-b"})),
        ];
        for line in wrong {
            assert_eq!(
                parse_line(&line),
                None,
                "{}",
                String::from_utf8_lossy(&line)
            );
        }
        // Longer than a line may be.
        let mut long = line(stop);
        assert!(parse_line(&long).is_some());
        long.resize(MAX_LINE + 1, b' ');
        assert_eq!(parse_line(&long), None);
    }

    // Fails if a line that names another agent is read as one of the hooks
    // that are set up already, or if an agent without hooks is taken at
    // its word.
    #[test]
    fn a_line_is_read_in_the_words_of_the_agent_it_names() {
        let of = |agent: Value| {
            serde_json::to_vec(&serde_json::json!({
                "v": 1, "mark": MARK, "agent": agent, "event": {"hook_event_name": "Stop"},
            }))
            .unwrap()
        };
        let (_, named) = parse_line(&of("claude".into())).expect("named");
        let (_, unnamed) = parse_line(&line(serde_json::json!({"hook_event_name": "Stop"})))
            .expect("as the hooks that are set up already send it");
        assert_eq!(named, unnamed);
        assert_eq!(unnamed.agent, AgentKind::ClaudeCode);
        for refused in ["opencode".into(), "Claude".into(), "".into(), 1.into()] {
            assert_eq!(parse_line(&of(refused)), None);
        }
    }

    // Fails without `bound::of_this_agent`: the end of another agent's turn
    // or session would be told as this one's.
    #[test]
    fn the_hooks_of_another_agent_never_speak_for_the_one_that_is_kept() {
        use mimir_proto::AgentEventKind as K;
        let other = |kind| AgentEvent {
            agent: AgentKind::OpenCode,
            kind,
            ..HookEvent::named(HookEventName::Stop).neutral()
        };
        for remote in [false, true] {
            let take = |kept: Option<HookState>, event: &AgentEvent| {
                if remote {
                    super::apply_remote(kept, event, 2_000)
                } else {
                    super::apply_from(kept, event, 2_000, None, None)
                }
            };
            let works = take(None, &event(HookEventName::UserPromptSubmit).neutral());
            for kind in [K::TurnEnded, K::SessionEnded, K::Prompt, K::SessionBegan] {
                assert_eq!(take(works.clone(), &other(kind)), works, "{kind:?}");
            }
            // A question is never hidden, whoever asks.
            let asked = take(works.clone(), &other(K::AsksPermission)).unwrap();
            assert_eq!(asked.state, Some(AgentState::Waiting));
            assert_eq!(asked.agent, AgentKind::ClaudeCode);
            // Out of its turn it gives its place, but not to an end.
            let done = take(works, &event(HookEventName::Stop).neutral());
            assert_eq!(take(done.clone(), &other(K::SessionEnded)), done);
            let next = HookEvent::named(HookEventName::UserPromptSubmit);
            let next = AgentEvent {
                agent: AgentKind::OpenCode,
                session: Some("s1".to_owned()),
                ..next.neutral()
            };
            assert_eq!(take(done, &next).unwrap().agent, AgentKind::OpenCode);
        }
    }

    /// The parents of a tree of processes: 1 is the first of the system.
    fn tree(pairs: &[(u32, u32)]) -> impl FnMut(u32) -> Option<u32> + '_ {
        move |process| {
            pairs
                .iter()
                .find(|(child, _)| *child == process)
                .map(|(_, parent)| *parent)
        }
    }

    #[test]
    fn a_pane_is_proven_by_its_first_process_above_the_sender() {
        // 1 <- 500 (tmux server) <- 600 (shell of pane 2) <- 700 (claude)
        // <- 800 (hook); 1 <- 900 (shell of pane 3).
        let parents = [
            (1, 0),
            (500, 1),
            (600, 500),
            (700, 600),
            (800, 700),
            (900, 1),
        ];
        let roots = [(PaneId(2), 600), (PaneId(3), 900)];
        // Claimed by its mark and proven.
        assert_eq!(
            prove(800, Some(PaneId(2)), &roots, tree(&parents)),
            Some(PaneId(2))
        );
        // The first process itself may send.
        assert_eq!(
            prove(600, Some(PaneId(2)), &roots, tree(&parents)),
            Some(PaneId(2))
        );
        // A mark of another pane of this run: that pane is not above.
        assert_eq!(prove(800, Some(PaneId(3)), &roots, tree(&parents)), None);
        // A claim of a pane that is no candidate (on an SSH host).
        assert_eq!(prove(800, Some(PaneId(9)), &roots, tree(&parents)), None);
        // A mark no pane of this run has: the one pane above.
        assert_eq!(prove(800, None, &roots, tree(&parents)), Some(PaneId(2)));
        // A sender below no pane.
        let outside = [(1, 0), (500, 1), (600, 500), (950, 1), (951, 950)];
        assert_eq!(prove(951, None, &roots, tree(&outside)), None);
        assert_eq!(prove(951, Some(PaneId(2)), &roots, tree(&outside)), None);
    }

    #[test]
    fn without_a_claim_two_panes_above_the_sender_prove_neither() {
        let parents = [(1, 0), (600, 1), (700, 600), (800, 700)];
        let roots = [(PaneId(2), 600), (PaneId(3), 700)];
        assert_eq!(prove(800, None, &roots, tree(&parents)), None);
        // With a claim, the claimed one.
        assert_eq!(
            prove(800, Some(PaneId(3)), &roots, tree(&parents)),
            Some(PaneId(3))
        );
        // No candidates at all.
        assert_eq!(prove(800, None, &[], tree(&parents)), None);
    }

    #[test]
    fn an_ancestry_that_is_a_ring_too_deep_or_unreadable_proves_nothing() {
        let roots = [(PaneId(2), 600)];
        // A ring.
        let ring = [(800, 700), (700, 600), (600, 800)];
        assert_eq!(ancestry(800, tree(&ring)), None);
        assert_eq!(prove(800, Some(PaneId(2)), &roots, tree(&ring)), None);
        // A process that is its own parent.
        assert_eq!(ancestry(800, tree(&[(800, 800)])), None);
        // Deeper than may be looked at, with the pane at the very top.
        let deep: Vec<(u32, u32)> = (0..100_u32)
            .map(|step| (1000 + step, 1001 + step))
            .chain([(1100, 600), (600, 1), (1, 0)])
            .collect();
        assert_eq!(ancestry(1000, tree(&deep)), None);
        assert_eq!(prove(1000, Some(PaneId(2)), &roots, tree(&deep)), None);
        // Exactly as deep as may be: proven.
        let just: Vec<(u32, u32)> = (0..61_u32)
            .map(|step| (1000 + step, 1001 + step))
            .chain([(1061, 600), (600, 1), (1, 0)])
            .collect();
        let chain = ancestry(1000, tree(&just)).unwrap();
        assert_eq!(chain.len(), MAX_ANCESTRY);
        assert_eq!(
            proven_among(&chain, Some(PaneId(2)), &roots),
            Some(PaneId(2))
        );
        // The sender cannot be read; the sender 0.
        assert_eq!(ancestry(800, tree(&[])), None);
        assert_eq!(ancestry(0, tree(&[(0, 0)])), None);
        // A process further up that cannot be read ends the ancestry.
        assert_eq!(
            ancestry(800, tree(&[(800, 700), (700, 600)])),
            Some(vec![800, 700, 600])
        );
    }

    #[test]
    fn the_parent_of_this_process_is_read_from_proc() {
        let me = std::process::id();
        let parent = parent_in_proc(me).expect("this process can be read");
        assert_ne!(parent, me);
        let chain = ancestry(me, parent_in_proc).expect("an ancestry up to the first process");
        assert_eq!(chain[0], me);
        assert!(chain.len() < MAX_ANCESTRY);
        // A process that is not there.
        assert_eq!(parent_in_proc(u32::MAX), None);
    }

    fn after(events: &[HookEvent]) -> Option<HookState> {
        let home = Path::new("/home/u");
        events.iter().enumerate().fold(None, |kept, (at, event)| {
            apply(kept, event, 1000 + at as u64, Some(home))
        })
    }

    fn state_after(events: &[HookEvent]) -> Option<AgentState> {
        after(events).and_then(|kept| kept.state)
    }

    fn tool(name: HookEventName, tool: &str, id: &str) -> HookEvent {
        HookEvent {
            tool_name: Some(tool.to_owned()),
            tool_use_id: Some(id.to_owned()),
            ..event(name)
        }
    }

    fn notice(kind: &str) -> HookEvent {
        HookEvent {
            notification_type: Some(kind.to_owned()),
            ..event(HookEventName::Notification)
        }
    }

    #[test]
    fn every_event_says_what_the_agent_does() {
        use HookEventName as E;
        let start = event(E::SessionStart);
        assert_eq!(
            state_after(std::slice::from_ref(&start)),
            Some(AgentState::Done)
        );
        assert_eq!(
            state_after(&[start.clone(), event(E::UserPromptSubmit)]),
            Some(AgentState::Working)
        );
        let bash = tool(E::PreToolUse, "Bash", "t1");
        let kept = after(&[start.clone(), event(E::UserPromptSubmit), bash.clone()]).unwrap();
        assert_eq!(kept.state, Some(AgentState::Working));
        assert_eq!(
            kept.running,
            Some(RunningTool {
                name: "Bash".to_owned(),
                since_ms: Some(1002),
            })
        );
        assert_eq!(kept.seen().unwrap().running.unwrap().name, "Bash");
        for ended in [E::PostToolUse, E::PostToolUseFailure] {
            let kept = after(&[start.clone(), bash.clone(), tool(ended, "Bash", "t1")]).unwrap();
            assert_eq!(kept.state, Some(AgentState::Working), "{ended:?}");
            assert_eq!(kept.running, None, "{ended:?}");
        }
        // Asked for a permission: it waits, and shows no tool while it does.
        let kept = after(&[start.clone(), bash.clone(), event(E::PermissionRequest)]).unwrap();
        assert_eq!(kept.state, Some(AgentState::Waiting));
        assert_eq!(kept.seen().unwrap().running, None);
        for asking in [
            "permission_prompt",
            "elicitation_dialog",
            "agent_needs_input",
        ] {
            assert_eq!(
                state_after(&[start.clone(), bash.clone(), notice(asking)]),
                Some(AgentState::Waiting),
                "{asking}"
            );
        }
        assert_eq!(
            state_after(&[start.clone(), bash.clone(), notice("idle_prompt")]),
            Some(AgentState::Done)
        );
        // Other notices, and the compaction, change nothing.
        for unchanged in [
            notice("auth_success"),
            event(E::Notification),
            event(E::PreCompact),
        ] {
            assert_eq!(
                after(&[start.clone(), bash.clone(), unchanged.clone()]).map(|kept| kept.state),
                after(&[start.clone(), bash.clone()]).map(|kept| kept.state),
                "{unchanged:?}"
            );
        }
        let kept = after(&[start.clone(), bash.clone(), event(E::Stop)]).unwrap();
        assert_eq!(kept.state, Some(AgentState::Done));
        assert_eq!(kept.running, None);
        // The end of the session: nothing is kept.
        assert_eq!(
            after(&[start.clone(), bash.clone(), event(E::SessionEnd)]),
            None
        );
        // A new start ends the tool that ran.
        let kept = after(&[start.clone(), bash, start]).unwrap();
        assert_eq!((kept.state, kept.running), (Some(AgentState::Done), None));
        assert_eq!(kept.last_ms, 1002);
    }

    #[test]
    fn another_session_replaces_everything_and_its_end_does_not_end_the_pane() {
        use HookEventName as E;
        let other = |name: E| HookEvent {
            session_id: Some("11111111-2222-4333-8444-555555555555".to_owned()),
            ..event(name)
        };
        // Told by the same process: the agent itself, after `/clear` or
        // `/resume`. (Until 25 December 2026 any other session replaced the
        // one kept, also that of a program the agent had started; finding A2,
        // `docs/BLOCKED.md`, "Schreiber w-agent-state".)
        let told_by = |last_sender: Option<u32>| {
            let begun = [event(E::SessionStart), tool(E::PreToolUse, "Task", "t9")];
            let kept = begun.iter().fold(None, |kept, event| {
                apply_from(kept, event, 1000, None, Some(20))
            });
            let last = other(E::UserPromptSubmit);
            apply_from(kept, &last, 1001, None, last_sender).unwrap()
        };
        let kept = told_by(Some(20));
        assert_eq!(kept.session_id, "11111111-2222-4333-8444-555555555555");
        assert_eq!(kept.state, Some(AgentState::Working));
        assert!(kept.open_tasks.is_empty());
        // By another one, or by nobody known: a program of its own.
        for of_another in [Some(40), None] {
            let kept = told_by(of_another);
            assert_eq!(kept.session_id, SESSION, "{of_another:?}");
            assert_eq!(kept.open_tasks, ["t9"], "{of_another:?}");
        }
        // The end of another session leaves the pane's as it is.
        let kept = after(&[event(E::UserPromptSubmit), other(E::SessionEnd)]).unwrap();
        assert_eq!(kept.state, Some(AgentState::Working));
        // An event without a session: for the one kept, and nothing without.
        let unnamed = HookEvent {
            session_id: None,
            ..event(E::Stop)
        };
        assert_eq!(after(std::slice::from_ref(&unnamed)), None);
        assert_eq!(
            state_after(&[event(E::UserPromptSubmit), unnamed]),
            Some(AgentState::Done)
        );
        // An event that says nothing of the state keeps the session, with
        // no state to show.
        let kept = after(&[event(E::PreCompact)]).unwrap();
        assert_eq!(kept.state, None);
        assert_eq!(kept.seen(), None);
    }

    #[test]
    fn calls_of_subagents_and_subagents_are_counted_and_bounded() {
        use HookEventName as E;
        let mut events = vec![event(E::SessionStart)];
        for number in 0..100 {
            events.push(tool(E::PreToolUse, "Agent", &format!("a{number}")));
            events.push(HookEvent {
                agent_id: Some(format!("s{number}")),
                ..event(E::SubagentStart)
            });
        }
        events.push(tool(E::PreToolUse, "Bash", "b1"));
        let kept = after(&events).unwrap();
        assert_eq!(kept.open_tasks.len(), MAX_OPEN);
        assert_eq!(kept.subagents.len(), MAX_OPEN);
        assert!(!kept.open_tasks.contains(&"b1".to_owned()));
        events.push(tool(E::PostToolUse, "Agent", "a0"));
        events.push(HookEvent {
            agent_id: Some("s0".to_owned()),
            ..event(E::SubagentStop)
        });
        let kept = after(&events).unwrap();
        assert_eq!(kept.open_tasks.len(), MAX_OPEN - 1);
        assert_eq!(kept.subagents.len(), MAX_OPEN - 1);
        assert!(!kept.open_tasks.contains(&"a0".to_owned()));
    }

    fn subagent(name: HookEventName, id: &str) -> HookEvent {
        HookEvent {
            agent_id: Some(id.to_owned()),
            ..event(name)
        }
    }

    /// A tool event that a subagent sent.
    fn tool_of_subagent(name: HookEventName, tool_name: &str, id: &str) -> HookEvent {
        HookEvent {
            agent_id: Some("s1".to_owned()),
            ..tool(name, tool_name, id)
        }
    }

    /// State, count and what it waits for after these events.
    fn told(events: &[HookEvent]) -> (Option<AgentState>, u32, Option<WaitsFor>) {
        let kept = after(events).expect("something is kept");
        (kept.state, kept.subagent_count(), kept.waits_for)
    }

    #[test]
    fn the_count_is_the_larger_of_open_calls_and_started_subagents() {
        use HookEventName as E;
        let start = event(E::SessionStart);
        assert_eq!(told(std::slice::from_ref(&start)).1, 0);
        // Two calls of `Agent`, one of `Task`; no subagent has said it
        // started yet.
        let calls = [
            start.clone(),
            tool(E::PreToolUse, "Agent", "a1"),
            tool(E::PreToolUse, "Agent", "a2"),
            tool(E::PreToolUse, "Task", "a3"),
        ];
        assert_eq!(told(&calls).1, 3);
        // Their subagents start: each is one of the calls, not one more.
        let mut started = calls.to_vec();
        started.push(subagent(E::SubagentStart, "s1"));
        started.push(subagent(E::SubagentStart, "s2"));
        assert_eq!(told(&started).1, 3);
        // A subagent starts without a call (in the background, its call
        // already over).
        let alone = [
            start.clone(),
            subagent(E::SubagentStart, "s1"),
            subagent(E::SubagentStart, "s2"),
        ];
        assert_eq!(told(&alone).1, 2);
        let mut one_stopped = alone.to_vec();
        one_stopped.push(subagent(E::SubagentStop, "s1"));
        assert_eq!(told(&one_stopped).1, 1);
        // Another tool, and the same subagent twice, count nothing more.
        let mut more = alone.to_vec();
        more.push(tool(E::PreToolUse, "Bash", "b1"));
        more.push(subagent(E::SubagentStart, "s2"));
        assert_eq!(told(&more).1, 2);
        // The calls end with their result, with or without failure.
        let mut ended = calls.to_vec();
        ended.push(tool(E::PostToolUse, "Agent", "a1"));
        ended.push(tool(E::PostToolUseFailure, "Task", "a3"));
        assert_eq!(told(&ended).1, 1);
        // A new session of the same process forgets the count.
        let other = HookEvent {
            session_id: Some("11111111-2222-4333-8444-555555555555".to_owned()),
            ..event(E::UserPromptSubmit)
        };
        let kept = calls.iter().chain([&other]).fold(None, |kept, event| {
            apply_from(kept, event, 1000, None, Some(20))
        });
        assert_eq!(kept.unwrap().subagent_count(), 0);
    }

    #[test]
    fn what_the_agent_waits_for_comes_from_the_permission_and_the_notices() {
        use HookEventName as E;
        let start = event(E::SessionStart);
        let works = [start.clone(), event(E::UserPromptSubmit)];
        assert_eq!(told(&works), (Some(AgentState::Working), 0, None));

        let permission = |last: HookEvent| {
            let mut events = works.to_vec();
            events.push(last);
            told(&events)
        };
        let waits = |what: WaitsFor| -> (Option<AgentState>, u32, Option<WaitsFor>) {
            (Some(AgentState::Waiting), 0, Some(what))
        };
        assert_eq!(
            permission(event(E::PermissionRequest)),
            waits(WaitsFor::Permission)
        );
        assert_eq!(
            permission(notice("permission_prompt")),
            waits(WaitsFor::Permission)
        );
        assert_eq!(
            permission(notice("elicitation_dialog")),
            waits(WaitsFor::Input)
        );
        assert_eq!(
            permission(notice("agent_needs_input")),
            waits(WaitsFor::Input)
        );
        // Idle at the prompt: done, and waiting for nothing.
        assert_eq!(
            permission(notice("idle_prompt")),
            (Some(AgentState::Done), 0, None)
        );
        // Other notices leave the wait as it is.
        let mut events = works.to_vec();
        events.push(event(E::PermissionRequest));
        events.push(notice("auth_success"));
        assert_eq!(told(&events), waits(WaitsFor::Permission));

        // Every one of these ends the wait: the end of the call that
        // asks (`b1`), the end of the turn, a prompt, a new session. (Until
        // 25 December 2026 any tool event ended it; finding A1 of the audit
        // `agents-data`: the event of another call says nothing about the
        // question. `docs/BLOCKED.md`, "Schreiber w-agent-state".)
        for ends in [
            event(E::UserPromptSubmit),
            tool(E::PostToolUse, "Bash", "b1"),
            tool(E::PostToolUseFailure, "Bash", "b1"),
            event(E::Stop),
            event(E::SessionStart),
        ] {
            for asked in [event(E::PermissionRequest), notice("elicitation_dialog")] {
                let mut events = works.to_vec();
                events.push(tool(E::PreToolUse, "Bash", "b1"));
                events.push(asked.clone());
                events.push(ends.clone());
                assert_eq!(told(&events).2, None, "{asked:?} then {ends:?}");
                assert_ne!(
                    told(&events).0,
                    Some(AgentState::Waiting),
                    "{asked:?} then {ends:?}"
                );
            }
        }
        // None of these does: they are events of another call. Fails if
        // `change` takes the wait away on any tool event again (without
        // `kept.cover()` at its end, or with `Calls::closed` ending every
        // question).
        for goes_on in [
            tool(E::PreToolUse, "Read", "r2"),
            tool(E::PostToolUse, "Read", "r2"),
            tool(E::PostToolUseFailure, "Read", "r2"),
            tool_of_subagent(E::PreToolUse, "Bash", "b9"),
            tool_of_subagent(E::PostToolUse, "Bash", "b9"),
        ] {
            for asked in [event(E::PermissionRequest), notice("elicitation_dialog")] {
                let mut events = works.to_vec();
                events.push(tool(E::PreToolUse, "Bash", "b1"));
                events.push(asked.clone());
                events.push(goes_on.clone());
                assert_eq!(
                    told(&events).0,
                    Some(AgentState::Waiting),
                    "{asked:?} then {goes_on:?}"
                );
            }
        }
    }

    #[test]
    fn a_manager_whose_turn_ends_while_subagents_run_works_and_waits_for_them() {
        use HookEventName as E;
        let manager = [
            event(E::SessionStart),
            event(E::UserPromptSubmit),
            tool(E::PreToolUse, "Agent", "a1"),
            subagent(E::SubagentStart, "s1"),
            subagent(E::SubagentStart, "s2"),
            tool(E::PostToolUse, "Agent", "a1"),
            event(E::Stop),
        ];
        // Not done, not waiting for the user: working, for its subagents.
        let kept = after(&manager).unwrap();
        assert_eq!(kept.state, Some(AgentState::Working));
        assert_eq!(kept.waits_for, Some(WaitsFor::Subagents));
        assert_eq!(kept.subagent_count(), 2);
        assert_eq!(kept.running, None);
        let seen = kept.seen().unwrap();
        assert_eq!(seen.state, mimir_proto::AgentState::Working);
        assert_eq!(seen.subagents, 2);
        assert_eq!(seen.waits_for, Some(WaitsFor::Subagents));

        // One stops: it still waits for the other.
        let mut events = manager.to_vec();
        events.push(subagent(E::SubagentStop, "s1"));
        assert_eq!(
            told(&events),
            (Some(AgentState::Working), 1, Some(WaitsFor::Subagents))
        );
        // Idle at its prompt meanwhile: still waiting for them, not done.
        events.push(notice("idle_prompt"));
        assert_eq!(
            told(&events),
            (Some(AgentState::Working), 1, Some(WaitsFor::Subagents))
        );
        // What the other subagent does is not the manager's doing.
        events.push(tool_of_subagent(E::PreToolUse, "Bash", "b1"));
        assert_eq!(
            told(&events),
            (Some(AgentState::Working), 1, Some(WaitsFor::Subagents))
        );
        assert_eq!(after(&events).unwrap().running, None);
        // It asks the user for a permission: the manager waits for that.
        // (The request names the subagent whose call it is, `s1` as in
        // `tool_of_subagent`: since finding A1 only the end of that call
        // ends the wait, not a tool event of another subagent.)
        events.push(HookEvent {
            agent_id: Some("s1".to_owned()),
            ..event(E::PermissionRequest)
        });
        assert_eq!(
            told(&events),
            (Some(AgentState::Waiting), 1, Some(WaitsFor::Permission))
        );
        // Answered: the tool of the subagent ends, and the manager waits for
        // its subagent again.
        events.push(tool_of_subagent(E::PostToolUse, "Bash", "b1"));
        assert_eq!(
            told(&events),
            (Some(AgentState::Working), 1, Some(WaitsFor::Subagents))
        );
        // The last one stops: now it is done.
        events.push(subagent(E::SubagentStop, "s2"));
        assert_eq!(told(&events), (Some(AgentState::Done), 0, None));
        assert!(!after(&events).unwrap().turn_ended);
    }

    #[test]
    fn a_manager_is_done_when_the_last_call_of_a_subagent_ends_after_its_turn() {
        use HookEventName as E;
        // Two calls are open when the turn ends (no SubagentStart: an
        // older Claude Code).
        let mut events = vec![
            event(E::SessionStart),
            event(E::UserPromptSubmit),
            tool(E::PreToolUse, "Task", "t1"),
            tool(E::PreToolUse, "Agent", "t2"),
            event(E::Stop),
        ];
        assert_eq!(
            told(&events),
            (Some(AgentState::Working), 2, Some(WaitsFor::Subagents))
        );
        events.push(tool(E::PostToolUse, "Task", "t1"));
        assert_eq!(
            told(&events),
            (Some(AgentState::Working), 1, Some(WaitsFor::Subagents))
        );
        events.push(tool(E::PostToolUseFailure, "Agent", "t2"));
        assert_eq!(told(&events), (Some(AgentState::Done), 0, None));
    }

    #[test]
    fn a_stop_without_subagents_is_done_and_a_prompt_ends_the_wait_for_them() {
        use HookEventName as E;
        let plain = [
            event(E::SessionStart),
            event(E::UserPromptSubmit),
            tool(E::PreToolUse, "Bash", "b1"),
            event(E::Stop),
        ];
        assert_eq!(told(&plain), (Some(AgentState::Done), 0, None));

        let waiting = vec![
            event(E::SessionStart),
            event(E::UserPromptSubmit),
            subagent(E::SubagentStart, "s1"),
            event(E::Stop),
        ];
        // The user types the next prompt: it works on, for the user, with
        // its subagent still counted.
        let mut events = waiting.clone();
        events.push(event(E::UserPromptSubmit));
        assert_eq!(told(&events), (Some(AgentState::Working), 1, None));
        // Its subagent stops while it works: it stays working.
        events.push(subagent(E::SubagentStop, "s1"));
        assert_eq!(told(&events), (Some(AgentState::Working), 0, None));
        // A tool of its own after the turn ended: it works again.
        let mut events = waiting.clone();
        events.push(tool(E::PreToolUse, "Bash", "b2"));
        assert_eq!(told(&events), (Some(AgentState::Working), 1, None));
        // A new start ends the wait.
        let mut events = waiting;
        events.push(event(E::SessionStart));
        let (state, _, waits_for) = told(&events);
        assert_eq!((state, waits_for), (Some(AgentState::Done), None));
    }

    #[test]
    fn the_session_file_is_taken_only_where_claude_code_keeps_this_session() {
        let home = Path::new("/home/u");
        let file = format!("/home/u/.claude/projects/-home-u-proj/{SESSION}.jsonl");
        let taken = transcript_file(&file, home, SESSION).expect("the file is taken");
        assert_eq!(
            taken.names(),
            [
                ".claude".to_owned(),
                "projects".to_owned(),
                "-home-u-proj".to_owned(),
                format!("{SESSION}.jsonl"),
            ]
        );
        for wrong in [
            // Another session, another ending, another place.
            "/home/u/.claude/projects/-home-u-proj/11111111-2222-4333-8444-555555555555.jsonl"
                .to_owned(),
            format!("/home/u/.claude/projects/-home-u-proj/{SESSION}.json"),
            format!("/home/u/.claude/other/-home-u-proj/{SESSION}.jsonl"),
            format!("/home/v/.claude/projects/-home-u-proj/{SESSION}.jsonl"),
            format!("/home/u/.claude/projects/{SESSION}.jsonl"),
            format!("/home/u/.claude/projects/a/b/{SESSION}.jsonl"),
            format!("/home/u/.claude/projects/../projects/x/{SESSION}.jsonl"),
            format!("/home/u/.claude/projects/-home-u-proj/../x/{SESSION}.jsonl"),
            format!("/home/u/.claude/projects/a b/{SESSION}.jsonl"),
            format!("home/u/.claude/projects/-home-u-proj/{SESSION}.jsonl"),
        ] {
            assert_eq!(transcript_file(&wrong, home, SESSION), None, "{wrong}");
        }
        // Without a home there is no file; the hook state is kept without.
        let named = HookEvent {
            transcript_path: Some(file.clone()),
            ..event(HookEventName::SessionStart)
        };
        let kept = apply(None, &named, 1, None).unwrap();
        assert_eq!(kept.transcript, None);
        let kept = apply(None, &named, 1, Some(home)).unwrap();
        assert_eq!(kept.transcript, Some(taken));
    }

    /// An event as Mimir's command on an SSH host sends it: the name and,
    /// for a notice, its kind.
    fn remote(name: HookEventName) -> HookEvent {
        HookEvent {
            session_id: None,
            ..event(name)
        }
    }

    fn remote_notice(kind: &str) -> HookEvent {
        HookEvent {
            notification_type: Some(kind.to_owned()),
            ..remote(HookEventName::Notification)
        }
    }

    fn after_remote(events: &[HookEvent]) -> Option<HookState> {
        events.iter().enumerate().fold(None, |kept, (at, event)| {
            apply_remote(kept, event, 1000 + at as u64)
        })
    }

    fn told_remote(events: &[HookEvent]) -> (Option<AgentState>, u32, Option<WaitsFor>) {
        let kept = after_remote(events).expect("something is kept");
        assert!(kept.is_remote());
        (kept.state, kept.subagent_count(), kept.waits_for)
    }

    #[test]
    fn only_the_name_and_the_kind_of_a_notice_come_from_an_ssh_host() {
        use HookEventName as E;
        for name in HookEventName::ALL {
            assert!(remote(name).neutral().fits_host_command, "{name:?}");
        }
        assert!(
            remote_notice("permission_prompt")
                .neutral()
                .fits_host_command
        );
        // The ids that tell the calls apart, each a plain token: the
        // command on the host passes them on (decision of 25 December 2026
        // on review finding AS-2; until then a line with any of them was
        // refused whole, `docs/BLOCKED.md`, "Schreiber w-agent-state").
        let with_ids = [
            event(E::Stop),
            HookEvent {
                tool_use_id: Some("t1".to_owned()),
                ..remote(E::PreToolUse)
            },
            HookEvent {
                agent_id: Some("a1".to_owned()),
                ..remote(E::SubagentStart)
            },
            HookEvent {
                source: Some("compact".to_owned()),
                ..remote(E::SessionStart)
            },
        ];
        for event in with_ids {
            assert!(event.clone().neutral().fits_host_command, "{event:?}");
        }
        // A kind of notice or a source on another event, a path, a tool, a
        // reason: no line Mimir's command sends.
        let not_mimirs = [
            HookEvent {
                notification_type: Some("idle_prompt".to_owned()),
                ..remote(E::Stop)
            },
            HookEvent {
                transcript_path: Some("/home/u/x.jsonl".to_owned()),
                ..remote(E::Stop)
            },
            HookEvent {
                tool_name: Some("Bash".to_owned()),
                ..remote(E::PreToolUse)
            },
            HookEvent {
                source: Some("startup".to_owned()),
                ..remote(E::Stop)
            },
            HookEvent {
                reason: Some("other".to_owned()),
                ..remote(E::SessionEnd)
            },
        ];
        for event in not_mimirs {
            assert!(!event.clone().neutral().fits_host_command, "{event:?}");
        }
    }

    #[test]
    fn events_from_an_ssh_host_say_what_the_agent_does_without_a_session() {
        use HookEventName as E;
        // Without a session id an event is taken all the same.
        assert_eq!(
            told_remote(&[remote(E::UserPromptSubmit)]),
            (Some(AgentState::Working), 0, None)
        );
        let works = [remote(E::SessionStart), remote(E::UserPromptSubmit)];
        let then = |last: HookEvent| {
            let mut events = works.to_vec();
            events.push(last);
            told_remote(&events)
        };
        assert_eq!(
            then(remote_notice("permission_prompt")),
            (Some(AgentState::Waiting), 0, Some(WaitsFor::Permission))
        );
        assert_eq!(
            then(remote(E::PermissionRequest)),
            (Some(AgentState::Waiting), 0, Some(WaitsFor::Permission))
        );
        for asking in ["elicitation_dialog", "agent_needs_input"] {
            assert_eq!(
                then(remote_notice(asking)),
                (Some(AgentState::Waiting), 0, Some(WaitsFor::Input)),
                "{asking}"
            );
        }
        assert_eq!(
            then(remote_notice("idle_prompt")),
            (Some(AgentState::Done), 0, None)
        );
        assert_eq!(then(remote(E::Stop)), (Some(AgentState::Done), 0, None));
        // No tool name comes over SSH: none is shown from the hooks.
        let kept = after_remote(&[remote(E::UserPromptSubmit), remote(E::PreToolUse)]).unwrap();
        assert_eq!(kept.running, None);
        let seen = kept.seen().unwrap();
        assert!(seen.tool_from_file);
        // The end of the session keeps nothing; a new start forgets the
        // count.
        assert_eq!(
            after_remote(&[remote(E::UserPromptSubmit), remote(E::SessionEnd)]),
            None
        );
        let restarted = [
            remote(E::SubagentStart),
            remote(E::SubagentStart),
            remote(E::SessionStart),
        ];
        assert_eq!(told_remote(&restarted), (Some(AgentState::Done), 0, None));
        // What hooks on this machine say is not taken for a host's.
        assert!(!after(&[event(E::Stop)]).unwrap().is_remote());
    }

    #[test]
    fn subagents_on_an_ssh_host_are_counted_without_ids_from_0_to_64() {
        use HookEventName as E;
        let mut events = vec![remote(E::SessionStart), remote(E::UserPromptSubmit)];
        events.push(remote(E::SubagentStart));
        events.push(remote(E::SubagentStart));
        assert_eq!(told_remote(&events).1, 2);
        // The turn ends while they run: working, for them.
        events.push(remote(E::Stop));
        assert_eq!(
            told_remote(&events),
            (Some(AgentState::Working), 2, Some(WaitsFor::Subagents))
        );
        // Tool events after the end of the turn are the subagents'.
        events.push(remote(E::PreToolUse));
        assert_eq!(
            told_remote(&events),
            (Some(AgentState::Working), 2, Some(WaitsFor::Subagents))
        );
        // One of them asks for a permission; answered, it waits for them
        // again.
        events.push(remote(E::PermissionRequest));
        assert_eq!(
            told_remote(&events),
            (Some(AgentState::Waiting), 2, Some(WaitsFor::Permission))
        );
        events.push(remote(E::PostToolUse));
        assert_eq!(
            told_remote(&events),
            (Some(AgentState::Working), 2, Some(WaitsFor::Subagents))
        );
        events.push(remote(E::SubagentStop));
        assert_eq!(
            told_remote(&events),
            (Some(AgentState::Working), 1, Some(WaitsFor::Subagents))
        );
        // The last one stops: done.
        events.push(remote(E::SubagentStop));
        assert_eq!(told_remote(&events), (Some(AgentState::Done), 0, None));
        // More stops than starts never count below 0.
        events.push(remote(E::SubagentStop));
        events.push(remote(E::SubagentStop));
        assert_eq!(told_remote(&events), (Some(AgentState::Done), 0, None));
        // And more starts than may be counted stop at 64.
        let mut many = vec![remote(E::UserPromptSubmit)];
        many.extend((0..100).map(|_| remote(E::SubagentStart)));
        let kept = after_remote(&many).unwrap();
        assert_eq!(kept.counted, 64);
        assert_eq!(kept.subagent_count(), 64);
        many.push(remote(E::SubagentStop));
        assert_eq!(told_remote(&many).1, 63);
        // On this machine an event without an id counts nothing, as before.
        let unnamed = after(&[
            event(E::UserPromptSubmit),
            HookEvent {
                agent_id: None,
                ..event(E::SubagentStart)
            },
        ])
        .unwrap();
        assert_eq!(unnamed.subagent_count(), 0);
    }

    #[test]
    fn hook_state_goes_with_an_agent_that_a_round_does_not_find() {
        let kept = after(&[event(HookEventName::UserPromptSubmit)]).unwrap();
        let mut states: HashMap<PaneId, HookState> = [1, 2, 3, 4]
            .into_iter()
            .map(|pane| (PaneId(pane), kept.clone()))
            .collect();
        let agent = |pane: u64, kind: mimir_proto::AgentKind| PaneAgent {
            pane: PaneId(pane),
            kind,
            directory: None,
            state: AgentState::Working,
            running: None,
            from_hooks: true,
            subagents: 0,
            waits_for: None,
        };
        // Claude Code in 1 and 3; OpenCode in 2; nothing in 4.
        keep_where_claude_runs(
            &mut states,
            &[
                agent(1, mimir_proto::AgentKind::ClaudeCode),
                agent(2, mimir_proto::AgentKind::OpenCode),
                agent(3, mimir_proto::AgentKind::ClaudeCode),
            ],
        );
        let mut left: Vec<u64> = states.keys().map(|pane| pane.0).collect();
        left.sort_unstable();
        assert_eq!(left, [1, 3]);
    }
}
