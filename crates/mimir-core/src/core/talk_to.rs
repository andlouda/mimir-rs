//! Text and Enter for the agent program at the terminal of a pane
//! (`Request::TalkTo`; `docs/SPEC.md`, "Text und Enter an einen Agenten").
//!
//! The gate lets such a call through without a question on a proof that an
//! agent reads the terminal. Between that proof and the terminal lie the
//! log, the window and three queues, and one proof once covered a whole
//! text with Enters in it (findings H1 and M1 of the review of `w-auto6`).
//! So the proof is made here, in the core, right where the bytes are
//! written, and a text and its Enter never go together:
//!
//! 1. The agent is proven ([`crate::agent_front`]): who it is, by process and
//!    start.
//! 2. The text goes in as pasted text between the paste marks, and only
//!    while the program asks for them: never as keys. It holds no carriage
//!    return and no other control character but line feeds. In a session of
//!    tmux that Mimir came back to only tmux knows whether the program asks:
//!    one line is handed to it all the same, for tmux sets the marks itself
//!    (finding M5 of the review of `w-open`).
//! 3. The Enter goes alone, and only once the text was read: the input of
//!    the terminal is empty, as the system says it, and stays so. Then the
//!    proof is made anew, and it has to name the very same process. Only
//!    then a carriage return is written.
//!
//! In a pane on an SSH host the same steps rest on what the host says
//! ([`crate::agent_front::on_host`]), and in the place of the third look a
//! fixed time passes: no host says whether its terminal was read empty.
//!
//! All of that takes seconds, and the user may say no meanwhile (finding M3
//! of the review of `w-open`). So each write is looked at once more where the
//! core takes it up, in the order of its own queue
//! ([`State::write_of_a_talk`]): the permit of the call still holds, the pane
//! is not isolated, and no question of Mimir's own hook stands there.
//!
//! What is left: the agent ends in the moment between the last look and the
//! bytes. Behind the Enter the shell gets an empty line then; the text was
//! read by the agent before. Behind the text a shell that knows the paste
//! marks has it standing in its line; one that does not (an old `bash`,
//! `dash`) runs each of its lines but the last (finding L1).
//!
//! One call at a time for a pane: a second one that comes while the first
//! still waits for the agent to read is refused ([`Talks`]), so that two
//! texts never share one Enter (finding M5 of the review of `w-auto6`).

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use mimir_proto::{
    is_text_for_an_agent, AgentEvidence, AgentInFront, AgentProgram, ErrorCode, InFront, PaneId,
    Request, Response,
};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{sleep, timeout, Instant};

use super::hooks_here::{self, Silence};
use super::question_doubt::runs_checks;
use super::{error, stopped, unknown, Envelope, State};
use crate::agent::{first_of, Root, REMOTE_PATIENCE};
use crate::agent_front;
use crate::host::Host;
use crate::input_latch::{InputSource, Stamp};
use crate::ssh::SshHost;
use crate::talk_permit::TalkPermit;

/// How long the agent has to read the text before the Enter is given up.
const READ_PATIENCE: Duration = Duration::from_millis(1500);
/// How long the text has to get from the core's queues into the terminal
/// before the first look at what waits there.
const SETTLE: Duration = Duration::from_millis(120);
/// The same over SSH, in the place of every look at what waits there: time
/// for the way to the host and for the agent to read.
const SETTLE_ON_A_HOST: Duration = Duration::from_millis(700);
/// The pause between two looks at the input of the terminal.
const STEP: Duration = Duration::from_millis(40);
/// So many looks in a row have to find the input empty.
const EMPTY_LOOKS: u8 = 2;

/// Fixed words for the answers: nothing of the text, nothing of the pane.
pub(crate) const NO_AGENT: &str =
    "no agent program is proven to read the terminal of the pane, the user took it back, or \
     Mimir's own check asked something there that only the user answers: nothing was sent";
pub(crate) const NOT_TEXT: &str =
    "this text holds a character that is no text for an agent, or is too long: nothing was sent";
pub(crate) const NOT_ONE_LINE: &str =
    "Mimir came back to this session and cannot see whether the agent takes several lines at \
     once: nothing was sent. Send the text as one line";
pub(crate) const NOT_READ: &str =
    "the text is in the pane, but the agent did not read it in time: Enter was not sent";
pub(crate) const AGENT_CHANGED: &str =
    "the text is in the pane, but another program sits at the terminal now, the user took it \
     back, or Mimir's own check asked something there that only the user answers: Enter was not \
     sent";
pub(crate) const ONE_AT_A_TIME: &str =
    "another text for the agent of this pane is still on its way: nothing was sent";
/// What a write is answered that was held back at the last look. The caller
/// says it in the words above.
const HELD_BACK: &str = "held back right before it was written";

/// The panes a text is on its way into.
#[derive(Debug, Default, Clone)]
pub(super) struct Talks {
    now: Arc<Mutex<HashSet<PaneId>>>,
}

impl Talks {
    /// The turn for this pane, or `None` while another call has it.
    pub(super) fn begin(&self, pane: PaneId) -> Option<Talk> {
        let mut now = self.now.lock().unwrap_or_else(PoisonError::into_inner);
        now.insert(pane).then(|| Talk {
            pane,
            now: Arc::clone(&self.now),
        })
    }
}

/// The turn of one call. Given back when it is dropped, however the call
/// ends.
#[derive(Debug)]
pub(super) struct Talk {
    pane: PaneId,
    now: Arc<Mutex<HashSet<PaneId>>>,
}

impl Drop for Talk {
    fn drop(&mut self) {
        let mut now = self.now.lock().unwrap_or_else(PoisonError::into_inner);
        now.remove(&self.pane);
    }
}

/// What a call asks for, and what lets it go in.
pub(super) struct Wanted {
    pub(super) pane: PaneId,
    pub(super) text: Option<String>,
    pub(super) enter: bool,
    pub(super) permit: TalkPermit,
}

/// One write of a call: input for its pane, held to the permit of the call.
pub(super) struct Write {
    pane: PaneId,
    request: Request,
    stamp: Stamp,
    permit: TalkPermit,
    /// Who was proven to get it.
    program: AgentProgram,
}

/// One call with what the core knows of its pane.
struct Asked {
    wanted: Wanted,
    host: Arc<dyn Host>,
    root: Root,
    back: mpsc::WeakSender<Envelope>,
}

impl State {
    /// Answers [`Request::AgentInFront`]. Never an agent in a pane the core
    /// was told is isolated, nor while a question of Mimir's own hook stands
    /// there or may stand there ([`super::question_doubt`]): only the user
    /// answers that one.
    pub(super) fn agent_in_front(&mut self, pane: PaneId, reply: oneshot::Sender<Response>) {
        if !self.panes.contains_key(&pane) {
            let _ = reply.send(unknown(pane));
            return;
        }
        self.look_at_the_hook_socket();
        let is_kept = self.typed_into.is_isolated(pane) || self.own_question_stands(pane);
        let asked = self.agent_root(pane).filter(|_| !is_kept);
        let on_a_host = self.pane_hosts.get(&pane).map(Arc::clone);
        // Whom what may stand there holds up: who sits in front is said later.
        let held = AgentProgram::ALL.map(|program| (program, self.holds_back(pane, program)));
        let mut all_held = false;
        let mut silently = false;
        let back = self.back.clone();
        tokio::spawn(async move {
            let response = match asked {
                Some((host, root)) if on_a_host.is_some() => {
                    let hooks = heard_from(on_a_host.as_deref(), &back);
                    let front = agent_front::on_host::answer(host.as_ref(), root);
                    let (front, is_heard) = tokio::join!(front, hooks);
                    all_held = !is_heard;
                    front
                }
                Some((host, root)) => {
                    // And a checking hook whose program is gone has Claude Code
                    // ask, and nobody tells (finding M1 of the review of
                    // `0f95595d..bd596304`).
                    let silent = hooks_here::silence_of(host.as_ref(), root.clone());
                    let front = agent_front::answer(host.as_ref(), root);
                    let (front, silence) = tokio::join!(front, silent);
                    silently = is_held_by(silence, pane, &back).await;
                    front
                }
                None => Response::AgentInFront {
                    front: InFront::Unknown,
                },
            };
            let response = match response {
                // Of an agent alone: no other program has a dialog of the
                // hook.
                Response::AgentInFront {
                    front: InFront::Agent(agent),
                } if all_held
                    || (silently && runs_checks(agent.program))
                    || held.contains(&(agent.program, true)) =>
                {
                    Response::AgentInFront {
                        front: InFront::Unknown,
                    }
                }
                other => other,
            };
            let _ = reply.send(response);
        });
    }

    /// Begins a call away from the core: it waits for the host and for the
    /// agent.
    pub(super) fn talk_to(&self, wanted: Wanted, reply: oneshot::Sender<Response>) {
        let pane = wanted.pane;
        if !self.panes.contains_key(&pane) {
            let _ = reply.send(unknown(pane));
            return;
        }
        // Nothing of a client goes into a pane the core was told is
        // isolated, whoever let the call through.
        if self.typed_into.is_isolated(pane) {
            let _ = reply.send(error(ErrorCode::Invalid, NO_AGENT));
            return;
        }
        let Some((host, root)) = self.agent_root(pane) else {
            let _ = reply.send(error(ErrorCode::Unavailable, NO_AGENT));
            return;
        };
        let Some(turn) = self.talks.begin(pane) else {
            let _ = reply.send(error(ErrorCode::Busy, ONE_AT_A_TIME));
            return;
        };
        let asked = Asked {
            wanted,
            host,
            root,
            back: self.back.clone(),
        };
        tokio::spawn(async move {
            let _ = reply.send(carry_out(asked, turn).await);
        });
    }

    /// The last look, with nothing waited for behind it: what the core was
    /// told up to this write counts, an isolation and a verdict of the hook
    /// among it; and the socket of the hooks is looked at once more.
    pub(super) fn write_of_a_talk(&mut self, write: Write, reply: oneshot::Sender<Response>) {
        let Write {
            pane,
            request,
            stamp,
            permit,
            program,
        } = write;
        self.look_at_the_hook_socket();
        let is_the_users = self.own_question_stands(pane) || self.holds_back(pane, program);
        let may = permit.holds() && !self.typed_into.is_isolated(pane) && !is_the_users;
        if !may {
            let _ = reply.send(error(ErrorCode::Unavailable, HELD_BACK));
            return;
        }
        self.handle(request, stamp, reply);
    }
}

/// Whether a checking hook that asked, or may have, without a word holds the
/// Enter in this pane. The core keeps it: the dialog outlives the return of the
/// program, and ends by the agent at rest alone.
async fn is_held_by(silence: Silence, pane: PaneId, back: &mpsc::WeakSender<Envelope>) -> bool {
    let ago = match silence {
        Silence::Never => return false,
        Silence::Unknown => return true,
        Silence::Ago(ago) => ago,
    };
    let Some(back) = back.upgrade() else {
        return true;
    };
    let (reply, held) = oneshot::channel();
    let told = Envelope::CheckerWasSilent { pane, ago, reply };
    // Where nobody answers it holds.
    back.send(told).await.is_err() || held.await.unwrap_or(true)
}

/// Whether the hooks of a host still find the socket that leads here, asked
/// of the host now: where they do not, its scripts ask by their own rules and
/// nobody tells. Then the core hears of it as of a lost line, before anything
/// is answered. `false` as well where the host does not say.
async fn heard_from(host: Option<&SshHost>, back: &mpsc::WeakSender<Envelope>) -> bool {
    let Some(host) = host.filter(|host| host.may_check()) else {
        return true;
    };
    let stands = timeout(REMOTE_PATIENCE, host.hook_socket_stands()).await;
    let Ok(Some(stands)) = stands else {
        return false;
    };
    if !stands {
        if let Some(back) = back.upgrade() {
            let lost = Envelope::RemoteHookLost {
                profile: host.profile_id().to_owned(),
                pane: None,
                lines: 1,
            };
            let _ = back.send(lost).await;
        }
    }
    stands
}

/// How many bytes wait unread in the terminal; `None` where nobody can say.
async fn unread(host: &dyn Host, root: &Root) -> Option<u64> {
    let asked = async {
        let first = first_of(host, root.clone()).await.ok().flatten()?;
        host.terminal_unread(first).await.ok().flatten()
    };
    timeout(REMOTE_PATIENCE, asked).await.ok().flatten()
}

/// Whether the agent has read what was put into its terminal: the input is
/// empty at [`EMPTY_LOOKS`] looks in a row, within [`READ_PATIENCE`].
async fn was_read(host: &dyn Host, root: &Root) -> bool {
    sleep(SETTLE).await;
    let until = Instant::now() + READ_PATIENCE;
    let mut empty = 0;
    while Instant::now() < until {
        match unread(host, root).await {
            Some(0) => empty += 1,
            Some(_) => empty = 0,
            // Nobody can say: no Enter.
            None => return false,
        }
        if empty >= EMPTY_LOOKS {
            return true;
        }
        sleep(STEP).await;
    }
    false
}

/// Hands something of the core's own to its queue and waits for the answer.
async fn sent(
    back: &mpsc::WeakSender<Envelope>,
    envelope: impl FnOnce(oneshot::Sender<Response>) -> Envelope,
) -> Response {
    let Some(back) = back.upgrade() else {
        return stopped();
    };
    let (reply, done) = oneshot::channel();
    if back.send(envelope(reply)).await.is_err() {
        return stopped();
    }
    done.await.unwrap_or_else(|_| stopped())
}

/// Whether an answer says this.
fn says(response: &Response, words: &str) -> bool {
    matches!(response, Response::Error { message, .. } if message == words)
}

impl Asked {
    /// The agent that is proven to read the terminal right now, while the
    /// call may still go in. Asked of the core itself, which knows what it
    /// was told until this moment.
    async fn proven(&self) -> Option<AgentInFront> {
        if !self.wanted.permit.holds() {
            return None;
        }
        let pane = self.wanted.pane;
        let stamp = Stamp::now(InputSource::Client);
        let asked = |reply| Envelope::Request(Request::AgentInFront { pane }, stamp, reply);
        match sent(&self.back, asked).await {
            Response::AgentInFront {
                front: InFront::Agent(agent),
            } => Some(agent),
            _ => None,
        }
    }

    /// Writes into the pane, held to the permit of the call.
    async fn write(&self, request: Request, program: AgentProgram) -> Response {
        let write = Write {
            pane: self.wanted.pane,
            request,
            stamp: Stamp::now(InputSource::Client),
            permit: self.wanted.permit.clone(),
            program,
        };
        sent(&self.back, |reply| Envelope::TalkWrite(write, reply)).await
    }

    /// Puts the text into the pane: between the marks, or not at all. `Err`
    /// says why nothing was sent.
    async fn paste(&self, text: &str, program: AgentProgram) -> Result<(), Response> {
        let pane = self.wanted.pane;
        let marked = Request::PasteAsText {
            pane,
            text: text.to_owned(),
        };
        let mut pasted = self.write(marked, program).await;
        // A program on the alternate screen that asks for the marks gets it
        // the same way: the agent is proven, which the rule against that
        // screen stands in for elsewhere. And in a session of tmux that this
        // terminal came back to, tmux sets the marks itself.
        let by_tmux = says(&pasted, crate::pane::MARKS_NOT_SEEN);
        if by_tmux || says(&pasted, crate::pane::ON_ALTERNATE_SCREEN) {
            let paste = Request::Paste {
                pane,
                text: text.to_owned(),
                confirmed: false,
            };
            pasted = self.write(paste, program).await;
        }
        match pasted {
            Response::Done => Ok(()),
            // Several lines, and nobody here can say that they stay one text.
            Response::PasteNeedsConfirmation if by_tmux => {
                Err(error(ErrorCode::Unavailable, NOT_ONE_LINE))
            }
            // The program asks for no marks any more.
            Response::PasteNeedsConfirmation => Err(error(ErrorCode::Unavailable, NO_AGENT)),
            held if says(&held, HELD_BACK) => Err(error(ErrorCode::Unavailable, NO_AGENT)),
            refused => Err(refused),
        }
    }
}

/// Carries one call out. `_turn` is held until it is over.
async fn carry_out(asked: Asked, _turn: Talk) -> Response {
    let text = asked.wanted.text.as_deref();
    if text.is_some_and(|text| !is_text_for_an_agent(text)) {
        return error(ErrorCode::Invalid, NOT_TEXT);
    }
    let Some(agent) = asked.proven().await else {
        return error(ErrorCode::Unavailable, NO_AGENT);
    };
    if let Some(text) = text {
        if let Err(refused) = asked.paste(text, agent.program).await {
            return refused;
        }
    }
    if !asked.wanted.enter {
        return Response::Done;
    }
    match agent.evidence {
        AgentEvidence::Proof => {
            if !was_read(asked.host.as_ref(), &asked.root).await {
                return error(ErrorCode::Unavailable, NOT_READ);
            }
        }
        // No host says what its terminal still holds.
        AgentEvidence::HostSays => sleep(SETTLE_ON_A_HOST).await,
    }
    let over = if text.is_some() {
        AGENT_CHANGED
    } else {
        NO_AGENT
    };
    let program = agent.program;
    // The very process the text went to, and nobody else.
    if asked.proven().await != Some(agent) {
        return error(ErrorCode::Unavailable, over);
    }
    let entered = Request::Input {
        pane: asked.wanted.pane,
        bytes: vec![b'\r'],
    };
    match asked.write(entered, program).await {
        held if says(&held, HELD_BACK) => error(ErrorCode::Unavailable, over),
        answer => answer,
    }
}

#[cfg(test)]
#[path = "talk_to_tests.rs"]
mod tests;
