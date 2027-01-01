//! A line by which a checking hook has a call held (`docs/SPEC.md`, "Mimir
//! fragt im eigenen Fenster: halten statt fragen"; `crate::guard::holding`):
//! from the line to the one line the hook waits for.
//!
//! One way for this machine and for every host: the caller names how the
//! pane of a mark is found and whose line it is, and everything else is
//! here.
//!
//! - **Nothing of the line is taken at its word.** The pane is found as for
//!   every line of a hook; the call is judged once more by the rules of the
//!   core and the user's own patterns ([`Checker`]). What those deny is
//!   answered no at once. Whether an AI client may answer for another agent
//!   is what the judge says of the call, never what the hook says: only a
//!   question auto mode of a pane would leave out
//!   ([`crate::guard::auto_leaves_out`]), and only where it can be said
//!   which of the user's patterns hold.
//! - **No question without its entry** in the log of hooks
//!   (`crate::audit::HELD_EVENTS`), and **no yes without its entry**: a yes
//!   whose entry cannot be written is a no. Never the text of the call.
//! - **A held connection takes no place of the socket.** The places the
//!   caller holds are let go before the answer is waited for; how many calls
//!   are held at once is the book's to bound
//!   (`crate::core::held_calls::MAX_HELD`).
//! - **The question ends** with an answer of somebody who may, with its time
//!   ([`PATIENCE`]), with the end of the hook's connection (the user ended
//!   the wait in Claude Code), and where a vault is found locked, which is
//!   looked at every second. Whatever ends it, the core is told, and the
//!   window takes the question away.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use mimir_proto::control::RefusalCode;
use mimir_proto::PaneId;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::time::timeout;

use super::{auto, record, record_check, Checker, Found, WRITE_PATIENCE};
use crate::access::Reply;
use crate::audit::AuditLog;
use crate::core::held_calls::{Ended, Put, Unanswered, Waiting};
use crate::core::CoreLink;
use crate::guard::{self, Decision, Held, HoldRead, Verdict};
use crate::pane_mark::PaneMark;

/// How long the user has to answer a held call.
pub(crate) const PATIENCE: Duration = Duration::from_secs(guard::HOLD_PATIENCE_SECONDS);
/// How often a held call looks whether a vault was locked.
const VAULT_LOOK: Duration = Duration::from_secs(1);

/// The word of the entry for a question that was put to the user.
const PUT_WORD: &str = "hook_held";
/// The word of the entry for a question that was not put at all.
const REFUSED_WORD: &str = "hook_held_refused";

/// The core, as far as a held call needs it.
pub(crate) trait Holds: Sync {
    /// Has the core keep the question and tell the window.
    fn hold(&self, put: Put) -> Reply<'_, Result<Waiting, &'static str>>;
    /// Tells the core that the question is over without an answer.
    fn over(&self, question: u64, why: Unanswered) -> Reply<'_, ()>;
}

impl Holds for CoreLink {
    fn hold(&self, put: Put) -> Reply<'_, Result<Waiting, &'static str>> {
        Box::pin(CoreLink::hold(self, put))
    }

    fn over(&self, question: u64, why: Unanswered) -> Reply<'_, ()> {
        Box::pin(self.held_over(question, why))
    }
}

/// What serving a held call needs beside its line and its connection.
pub(crate) struct Serving<'a, H: Holds> {
    pub(crate) checker: &'a Checker,
    /// The host the line came from; `None` for this machine.
    pub(crate) profile: Option<&'a str>,
    pub(crate) log: &'a Arc<AuditLog>,
    pub(crate) core: &'a H,
    /// How long the question stands ([`PATIENCE`]; a test says less).
    pub(crate) patience: Duration,
}

/// Serves a line that holds a call, to its answer on `stream`. `false` if
/// the line is none: then nothing was done with it, and the other readers
/// take it. `find_pane` finds the pane for the mark the line names, as for
/// a check; `places` is what the caller holds of the socket's room: taken
/// and let go before the answer is waited for, and left with the caller for
/// a line that is none.
pub(crate) async fn serve<F, P, H, S>(
    line: &[u8],
    stream: &mut UnixStream,
    find_pane: F,
    serving: &Serving<'_, H>,
    places: &mut Option<S>,
) -> bool
where
    F: FnOnce(PaneMark) -> P,
    P: Future<Output = Found>,
    H: Holds,
{
    let Serving {
        checker,
        profile,
        log,
        core,
        patience,
    } = serving;
    let (profile, patience) = (*profile, *patience);
    let hold = match guard::read_hold_line(line) {
        HoldRead::NotAHold => return false,
        HoldRead::Unreadable => {
            let code = RefusalCode::Protocol;
            refuse(stream, log, None, profile, code, "check_failed").await;
            return true;
        }
        HoldRead::Hold(hold) => *hold,
    };
    let found = match hold.mark.clone() {
        Some(mark) => find_pane(mark).await,
        None => Found::Nobody,
    };
    let Some(pane) = found.pane() else {
        let code = RefusalCode::UnknownPane;
        refuse(stream, log, None, profile, code, "no_pane").await;
        return true;
    };
    // The core's own verdict on the call: what it denies is never put to
    // anybody.
    let usual = checker.judge(hold.call.clone(), profile).await;
    if usual.decision == Decision::Deny {
        record_check(log, hold.call.tool, &usual, Some(pane), profile).await;
        say(stream, Held::No("denied")).await;
        return true;
    }
    if checker.vault_waits() {
        let code = RefusalCode::Locked;
        refuse(stream, log, Some(pane), profile, code, "vault_locked").await;
        return true;
    }
    // Whether an AI client may say yes for another agent: only to what auto
    // mode of a pane would leave out, judged here and now.
    let for_clients = auto::is_liftable(&usual)
        && checker.judge_as(hold.call.clone(), profile, true).await == Verdict::AUTO;
    // The rule the window names: the core's own where it asks itself, else
    // the one the hook asks by (another Mimir's, or a failure).
    let rule = if usual.decision == Decision::Ask {
        usual.rule
    } else {
        hold.rule
    };
    // The log first: no question without its entry.
    if !record(log, PUT_WORD, Some(pane), None, profile).await {
        say(stream, Held::No("not_logged")).await;
        return true;
    }
    let put = Put::of(&hold.call, pane, rule, !for_clients, patience);
    let waiting = match core.hold(put).await {
        Ok(waiting) => waiting,
        Err(why) => {
            let code = match why {
                "vault_locked" => RefusalCode::Locked,
                "no_pane" => RefusalCode::UnknownPane,
                _ => RefusalCode::Busy,
            };
            refuse(stream, log, Some(pane), profile, code, why).await;
            return true;
        }
    };
    // From here on the connection only waits: it takes no place.
    drop(places.take());
    let ended = wait(stream, checker, *core, waiting, patience).await;
    // No yes without its entry.
    let logged = record(log, ended.word(), Some(pane), None, profile).await;
    let held = match ended.held() {
        Held::Yes if !logged => Held::No("not_logged"),
        held => held,
    };
    say(stream, held).await;
    true
}

/// Waits for the end of a held call: an answer through the core, its time,
/// the end of the hook's connection, or a vault that is found locked. What
/// ends it without an answer is told to the core.
async fn wait<H: Holds>(
    stream: &mut UnixStream,
    checker: &Checker,
    core: &H,
    waiting: Waiting,
    patience: Duration,
) -> Ended {
    let Waiting {
        question,
        mut answer,
    } = waiting;
    let time = tokio::time::sleep(patience);
    tokio::pin!(time);
    let gone = hook_gone(stream);
    tokio::pin!(gone);
    let mut look = tokio::time::interval(VAULT_LOOK);
    let why = loop {
        tokio::select! {
            // The core let go of the question without a word: it ended.
            ended = &mut answer => {
                return ended.unwrap_or(Ended::Without(Unanswered::CoreGone));
            }
            () = &mut time => break Unanswered::Time,
            () = &mut gone => break Unanswered::HookGone,
            _ = look.tick() => {
                if checker.vault_waits() {
                    break Unanswered::Vault;
                }
            }
        }
    };
    core.over(question, why).await;
    Ended::Without(why)
}

/// Back when the hook has closed its connection, or it broke. The hook says
/// nothing after its line; what it sends all the same is not read for
/// anything.
async fn hook_gone(stream: &mut UnixStream) {
    let mut rest = [0_u8; 64];
    loop {
        match stream.read(&mut rest).await {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
    }
}

/// Answers the hook with its one line.
async fn say(stream: &mut UnixStream, held: Held) {
    let line = held.answer_line();
    let _ = timeout(WRITE_PATIENCE, stream.write_all(line.as_bytes())).await;
}

/// A question that is not put at all: its entry in the log, and the no for
/// the hook with its word.
async fn refuse(
    stream: &mut UnixStream,
    log: &Arc<AuditLog>,
    pane: Option<PaneId>,
    profile: Option<&str>,
    code: RefusalCode,
    why: &str,
) {
    record(log, REFUSED_WORD, pane, Some(code), profile).await;
    say(stream, Held::no(why)).await;
}

#[cfg(test)]
#[path = "hold_tests.rs"]
mod tests;
