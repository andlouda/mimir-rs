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
//!   answered no at once. Whether an AI client may say yes for another agent
//!   is what the judge says of the call, never what the hook says: every
//!   question but those of the fixed core
//!   ([`mimir_judge::call::kept_for_the_user`]), and none where it cannot be
//!   said which of the user's patterns hold.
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
use tokio::sync::oneshot;
use tokio::time::timeout;

use super::{record, record_check, Checker, Found, WRITE_PATIENCE};
use crate::access::Reply;
use crate::audit::AuditLog;
use crate::core::held_calls::{Ended, Put, Unanswered, Waiting};
use crate::core::CoreLink;
use crate::guard::{self, Decision, Held, HoldRead};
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
    /// Tells the core that a question that also stands in the terminal of a
    /// pane was answered in Mimir, once the entry of the answer is in the
    /// log (`crate::core::terminal_key`).
    fn answered(&self, pane: PaneId, call: String, yes: bool) -> Reply<'_, ()>;
    /// Tells the core that the hook of this pane waits with this call and asks
    /// nothing in the terminal (`crate::core`, `checked_calls`).
    fn holds(&self, pane: PaneId, call: String) -> Reply<'_, ()>;
    /// Tells the core that a word of a hook on this call was not taken: no
    /// key is pressed for the call (`crate::core::terminal_key`).
    fn distrust(&self, pane: PaneId, call: String) -> Reply<'_, ()>;
}

impl Holds for CoreLink {
    fn hold(&self, put: Put) -> Reply<'_, Result<Waiting, &'static str>> {
        Box::pin(CoreLink::hold(self, put))
    }

    fn over(&self, question: u64, why: Unanswered) -> Reply<'_, ()> {
        Box::pin(self.held_over(question, why))
    }

    fn answered(&self, pane: PaneId, call: String, yes: bool) -> Reply<'_, ()> {
        Box::pin(self.terminal_answered(pane, call, yes))
    }

    fn holds(&self, pane: PaneId, call: String) -> Reply<'_, ()> {
        Box::pin(self.hook_holds(pane, call))
    }

    fn distrust(&self, pane: PaneId, call: String) -> Reply<'_, ()> {
        Box::pin(self.terminal_distrusted(pane, call))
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
    let mut hold = match guard::read_hold_line(line) {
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
    // The call of a hook that holds: what it is told of in the core once its
    // question ended there.
    let held_call = hold.id.clone().filter(|_| !hold.asks && profile.is_none());
    // A held call is judged like a check, and counts like one.
    if !checker.takes_one(Some(pane)) {
        // A word on a call that is not even read: whatever else was said of
        // that call is held against nothing, so no key is pressed for it.
        if let (true, Some(call)) = (hold.asks, hold.id.clone()) {
            core.distrust(pane, call).await;
        }
        refuse(stream, log, Some(pane), profile, RefusalCode::Busy, "busy").await;
        return true;
    }
    // The core's own verdict on the call: what it denies is never put to
    // anybody.
    let (usual, kept) = checker.judge_held(hold.call.clone(), profile).await;
    if usual.decision == Decision::Deny {
        record_check(log, hold.call.tool, &usual, Some(pane), profile).await;
        say(stream, Held::No("denied")).await;
        return true;
    }
    // What either of them keeps is kept: the hook's word only adds to the
    // core's own (`mimir_judge::call::HoldWords::kept`).
    let kept = kept || hold.kept;
    // The hook holds nothing and has Claude Code ask in the terminal (a pane
    // in a session of tmux, a pane on an SSH host): the same question goes
    // into the window, under the id Claude Code gave the call, and nobody
    // waits at this connection for its answer. The core presses the key in
    // the terminal where it can (`crate::core::terminal_key`). A call
    // without an id gets no question: nobody could say which dialog it is.
    let noted = mimir_judge::call::NOTED.as_bytes();
    let terminal = match (hold.asks, hold.id.take()) {
        (false, _) => None,
        (true, Some(id)) => Some(id),
        (true, None) => {
            let _ = timeout(WRITE_PATIENCE, stream.write_all(noted)).await;
            return true;
        }
    };
    // A hook on a host never holds ([`crate::remote_hooks::HOSTS_HOLD`]):
    // a line from there that asks for a yes is none of Mimir's scripts.
    if profile.is_some() && terminal.is_none() {
        let code = RefusalCode::Protocol;
        refuse(stream, log, Some(pane), profile, code, "check_failed").await;
        return true;
    }
    if checker.vault_waits() {
        let code = RefusalCode::Locked;
        refuse(stream, log, Some(pane), profile, code, "vault_locked").await;
        return true;
    }
    // The rule the window names: the core's own where it asks itself, else
    // the one the hook asks by (another Mimir's, or a failure).
    let rule = if usual.decision == Decision::Ask {
        usual.rule
    } else {
        hold.rule
    };
    // The log first: no question without its entry.
    if !record(log, PUT_WORD, Some(pane), None, profile).await {
        if let Some(call) = &terminal {
            core.distrust(pane, call.clone()).await;
        }
        say(stream, Held::No("not_logged")).await;
        return true;
    }
    // `kept`: the question is of the fixed core, or the call was not judged.
    // No AI client says yes to it; the core's own verdict says so, never
    // the line of the hook.
    // Nor to a call the window cannot show whole: its text cut, or fields
    // beside it that nobody sees ([`Put::of`], [`Put::with_more`]).
    let put = Put::of(&hold.call, pane, rule, kept, patience)
        .with_more(hold.more)
        .asked_by(hold.rule);
    let put = match &terminal {
        Some(call) => put.in_terminal(call.clone()),
        None => put,
    };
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
    let Waiting {
        question,
        answer,
        written,
    } = waiting;
    // The hook of a question in the terminal hears that it was taken, and
    // goes on to ask there; its connection ends, and ends nothing.
    if terminal.is_some() {
        let _ = timeout(WRITE_PATIENCE, stream.write_all(noted)).await;
    }
    let with_hook = terminal.is_none();
    let ended = wait(
        stream,
        checker,
        *core,
        (question, answer),
        patience,
        with_hook,
    )
    .await;
    // No yes without its entry.
    let logged = record(log, ended.word(), Some(pane), None, profile).await;
    let held = match ended.held() {
        Held::Yes if !logged => Held::No("not_logged"),
        held => held,
    };
    // Whoever answered hears "answered" only now, and only with the entry
    // (finding L2 of the review of `w-ask`). For an end without an answer
    // nobody listens.
    let _ = written.send(logged);
    // This hook asks nothing in the terminal, and its question is over: by an
    // answer, or after all of its time. Not where its connection ended, which
    // whoever made it can do at once.
    let is_over = !matches!(ended, Ended::Without(why) if why != Unanswered::Time);
    if let Some(call) = held_call.filter(|_| is_over) {
        core.holds(pane, call).await;
    }
    match terminal {
        None => say(stream, held).await,
        // No hook waits. An answer whose entry is in the log may press its
        // key in the terminal: the core says whether it does.
        Some(call) => {
            let yes = match ended {
                Ended::Yes(_) => Some(true),
                Ended::No(_) => Some(false),
                Ended::Without(_) => None,
            };
            if let Some(yes) = yes.filter(|_| logged) {
                core.answered(pane, call, yes).await;
            }
        }
    }
    true
}

/// Waits for the end of a held call: an answer through the core, its time,
/// the end of the hook's connection, or a vault that is found locked. What
/// ends it without an answer is told to the core.
async fn wait<H: Holds>(
    stream: &mut UnixStream,
    checker: &Checker,
    core: &H,
    (question, mut answer): (u64, oneshot::Receiver<Ended>),
    patience: Duration,
    with_hook: bool,
) -> Ended {
    let time = tokio::time::sleep(patience);
    tokio::pin!(time);
    // The end of the hook's connection ends a question only where the hook
    // waits at it.
    let gone = async {
        if with_hook {
            hook_gone(stream).await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    tokio::pin!(gone);
    let mut look = tokio::time::interval(VAULT_LOOK);
    let why = loop {
        tokio::select! {
            // In this order: an answer that is there counts before the time
            // that ran out in the same moment (finding L2 of the review of
            // `w-ask`: whoever answered heard "answered", and the hook
            // "time").
            biased;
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
    // An answer the core took before it heard that: it stands. One it takes
    // after this look finds nobody who writes its entry, and whoever gave it
    // hears that it did not count (`held_calls::written_outcome`).
    match answer.try_recv() {
        Ok(ended) => ended,
        Err(_) => Ended::Without(why),
    }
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
