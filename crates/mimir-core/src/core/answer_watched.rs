//! What the core looks at behind input that a pane takes: whether it answers a
//! question of the agent, whether it is an Enter of the user's that may have
//! sent off a prompt, and who got that (`docs/SPEC.md`, "Der Agent fragt gerade
//! selbst etwas"; [`super::question_doubt`], [`super::agent_state`]).

use std::time::Instant;

use mimir_proto::{PaneId, Response};
use tokio::sync::oneshot;

use super::{Envelope, State};
use crate::input_latch::Stamp;

/// The number of the next Enter of the user's that may have sent off a prompt.
static ENTERS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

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

impl State {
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
        // Also where no question is known any more and something is kept that
        // only the rest after a prompt ends: without the Enter of that prompt
        // nothing ever would.
        let calls = self.agent_more.calls.get(&pane);
        let counts = is_kept || calls.is_some_and(|calls| calls.wait_for_rest());
        let enter = (is_the_users && counts && is_enter(bytes) && !answers)
            .then(|| ENTERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        if !keys.any() && !keys.may_end_a_permission && enter.is_none() {
            return reply;
        }
        // Who gets that Enter: only the prompt of that one is the user's.
        let front = enter
            .filter(|_| !self.pane_hosts.contains_key(&pane))
            .and_then(|enter| Some((enter, self.agent_root(pane)?)));
        // Where no hook is heard: whether one could be.
        let heard = self
            .agent_more
            .heard
            .get(&pane)
            .cloned()
            .unwrap_or_default();
        let look = (enter.is_some() && self.may_never_hear(pane))
            .then(|| {
                super::hooks_here::Look::at(&self.options, self.agent_root(pane)?, heard.clone())
            })
            .flatten();
        let (taken, answer) = oneshot::channel();
        let back = self.back.clone();
        #[cfg(test)]
        let watched = std::sync::Arc::clone(&self.agent_more.watched);
        tokio::spawn(async move {
            #[cfg(test)]
            let _until_it_is_over = watched;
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
                let whose = async {
                    if let Some((enter, (host, root))) = front {
                        let agent = crate::agent_front::process_in_front(host.as_ref(), root).await;
                        let told = Envelope::FrontAtEnter { pane, enter, agent };
                        if let Some(back) = back.upgrade() {
                            let _ = back.send(told).await;
                        }
                    }
                };
                // Both at once: neither look waits for the other.
                tokio::join!(tell_of_an_enter(&back, answer, look, unheard), whose);
            }
        });
        taken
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
            enter: Some(1),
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
