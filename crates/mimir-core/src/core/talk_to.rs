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
//!    return and no other control character but line feeds. A shell that got
//!    it instead of the agent would have it standing in its line, and would
//!    not run it.
//! 3. The Enter goes alone, and only once the text was read: the input of
//!    the terminal is empty, as the system says it, and stays so. Then the
//!    proof is made anew, and it has to name the very same process. Only
//!    then a carriage return is written.
//!
//! In a pane on an SSH host the same steps rest on what the host says
//! ([`crate::agent_front::on_host`]), and in the place of the third look a
//! fixed time passes: no host says whether its terminal was read empty.
//!
//! What is left: the agent ends in the moment between the last look and the
//! carriage return. The shell behind it gets an empty line then; the text
//! was read by the agent before.
//!
//! One call at a time for a pane: a second one that comes while the first
//! still waits for the agent to read is refused ([`Talks`]), so that two
//! texts never share one Enter (finding M5).

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use mimir_proto::{
    is_text_for_an_agent, AgentEvidence, AgentInFront, ErrorCode, InFront, PaneId, Request,
    Response,
};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{sleep, timeout, Instant};

use super::{error, stopped, Envelope};
use crate::agent::{first_of, Root, REMOTE_PATIENCE};
use crate::host::Host;
use crate::input_latch::{InputSource, Stamp};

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
    "no agent program is proven to read the terminal of the pane, or it waits for an answer of \
     the user's: nothing was sent";
pub(crate) const NOT_TEXT: &str =
    "this text holds a character that is no text for an agent, or is too long: nothing was sent";
pub(crate) const NOT_READ: &str =
    "the text is in the pane, but the agent did not read it in time: Enter was not sent";
pub(crate) const AGENT_CHANGED: &str =
    "the text is in the pane, but another program sits at the terminal now or the agent asks the \
     user something: Enter was not sent";
pub(crate) const ONE_AT_A_TIME: &str =
    "another text for the agent of this pane is still on its way: nothing was sent";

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

/// What one call asks for, with what the core knows of its pane.
pub(super) struct Asked {
    pub(super) pane: PaneId,
    pub(super) text: Option<String>,
    pub(super) enter: bool,
    pub(super) host: Arc<dyn Host>,
    pub(super) root: Root,
    pub(super) back: mpsc::WeakSender<Envelope>,
}

/// The agent that is proven to read the terminal right now, and that does
/// not wait for an answer of the user's. Asked of the core itself, which
/// knows what the hooks told it until this moment (finding M2).
async fn proven(back: &mpsc::WeakSender<Envelope>, pane: PaneId) -> Option<AgentInFront> {
    match typed(back, Request::AgentInFront { pane }).await {
        Response::AgentInFront {
            front: InFront::Agent(agent),
        } => Some(agent),
        _ => None,
    }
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

/// Hands a request of the core's own to its queue and waits for the answer.
async fn typed(back: &mpsc::WeakSender<Envelope>, request: Request) -> Response {
    let Some(back) = back.upgrade() else {
        return stopped();
    };
    let (reply, done) = oneshot::channel();
    let stamp = Stamp::now(InputSource::Client);
    if back
        .send(Envelope::Request(request, stamp, reply))
        .await
        .is_err()
    {
        return stopped();
    }
    done.await.unwrap_or_else(|_| stopped())
}

/// Carries one call out. `_turn` is held until it is over.
pub(super) async fn carry_out(asked: Asked, _turn: Talk) -> Response {
    let Asked {
        pane,
        text,
        enter,
        host,
        root,
        back,
    } = asked;
    if let Some(text) = &text {
        if !is_text_for_an_agent(text) {
            return error(ErrorCode::Invalid, NOT_TEXT);
        }
    }
    let Some(agent) = proven(&back, pane).await else {
        return error(ErrorCode::Unavailable, NO_AGENT);
    };
    if let Some(text) = text {
        // Between the marks, or not at all. A program on the alternate
        // screen that asks for the marks gets it the same way: the agent is
        // proven, which the rule against that screen stands in for
        // elsewhere.
        let pasted = match typed(&back, Request::PasteAsText { pane, text: text.clone() }).await {
            Response::Error { code: ErrorCode::Invalid, message }
                if message == crate::pane::ON_ALTERNATE_SCREEN =>
            {
                let paste = Request::Paste {
                    pane,
                    text,
                    confirmed: false,
                };
                typed(&back, paste).await
            }
            other => other,
        };
        match pasted {
            Response::Done => {}
            // The program asks for no marks any more: nothing was sent.
            Response::PasteNeedsConfirmation => return error(ErrorCode::Unavailable, NO_AGENT),
            refused => return refused,
        }
    }
    if !enter {
        return Response::Done;
    }
    match agent.evidence {
        AgentEvidence::Proof => {
            if !was_read(host.as_ref(), &root).await {
                return error(ErrorCode::Unavailable, NOT_READ);
            }
        }
        // No host says what its terminal still holds.
        AgentEvidence::HostSays => sleep(SETTLE_ON_A_HOST).await,
    }
    // The very process the text went to, and nobody else.
    if proven(&back, pane).await != Some(agent) {
        return error(ErrorCode::Unavailable, AGENT_CHANGED);
    }
    let entered = Request::Input {
        pane,
        bytes: vec![b'\r'],
    };
    typed(&back, entered).await
}
