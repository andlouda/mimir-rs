//! The calls of agents that Mimir's checking hook holds (`docs/SPEC.md`,
//! "Mimir fragt im eigenen Fenster: halten statt fragen").
//!
//! In a pane of Mimir the checking hook never has Claude Code ask in the
//! terminal. It sends its question here (`crate::hook_server::hold`), the
//! core keeps it in this book and tells the window, and whoever may answer
//! does so through the core: nothing stands in the terminal that an Enter of
//! an AI client could confirm.
//!
//! # Who answers: a chain of sources
//!
//! [`Source`] is the one list of who can answer a held call, and
//! [`Source::admits`] the one place that says what each of them may. Built
//! are two: the user in the window, and an AI client through the tool
//! `held_call`. A further one (a message to a phone, then an agent that
//! decides after a while) is a further case of that list and of that
//! function, not a second way into the book.
//!
//! - **The user** may answer every question.
//! - **An AI client** may answer for another agent and never for itself: it
//!   runs in a pane of this machine that the system proved, and that pane is
//!   not the one the call came from. A yes of a client counts only for a
//!   question that is not kept for the user ([`HeldCall::only_user`]); a no
//!   is welcome for every question. That the user's one switch is on, and
//!   the pane open by it, is the gate's to say before it hands the answer on
//!   (`crate::access`): the switch lives there.
//!
//! What holds for every source is looked at here as well, at the moment of
//! the answer: the question still stands, it is one of the pane the answer
//! names, the pane is neither isolated nor closed, and no vault waits to be
//! opened.
//!
//! # What the book keeps
//!
//! The pane, the tool and the text of the call (for the window to show and
//! for nothing else; it goes with the question), the rule, whether the
//! question is kept for the user, and until when it stands. Never more than
//! [`MAX_HELD`] questions, and never more than [`MAX_HELD_OF_A_PANE`] of one
//! pane: a further one is refused at once. Every question has a number of
//! its own that is never used again in a run.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use mimir_proto::{Event, HeldCall as ToldCall, HeldOutcome, PaneId, Said};
use tokio::sync::{mpsc, oneshot};

use super::{CoreLink, Envelope, State};
use crate::guard::Call;
use crate::seal::SealState;

/// How many calls are held at once, of all panes.
pub(crate) const MAX_HELD: usize = 16;
/// How many calls of one pane are held at once.
pub(crate) const MAX_HELD_OF_A_PANE: usize = 4;
/// The most bytes of the text of a call that the window is shown.
pub(crate) const MAX_SHOWN: usize = 16 << 10;

/// Who answered a held call with a yes or a no.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Who {
    /// The user, in Mimir's window.
    User,
    /// An AI client, through the tool `held_call`.
    Client,
}

/// Why a held call ended without an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unanswered {
    /// Nobody answered in time.
    Time,
    /// The hook that held the call is gone.
    HookGone,
    /// A vault is there and not open.
    Vault,
    /// The pane was isolated or closed.
    Pane,
    /// The question also stood in the terminal of its pane, and its call is
    /// over there: it was answered by hand (`super::terminal_key`).
    ByHand,
    /// What hooks said of its call does not fit together: somebody showed a
    /// text that is not that of the call. It stands in the terminal, where the
    /// call itself is read.
    Conflict,
    /// The core let go of the question: it ended.
    CoreGone,
}

/// How a held call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ended {
    /// Somebody who may said yes.
    Yes(Who),
    /// Somebody who may said no.
    No(Who),
    /// Nobody said anything that counts.
    Without(Unanswered),
}

impl Ended {
    /// The word of the entry in the log of hooks
    /// (`crate::audit::HELD_EVENTS`): how it ended, and by whom. Which
    /// client it was stands in the entry of its tool.
    pub(crate) fn word(self) -> &'static str {
        match self {
            Ended::Yes(Who::User) => "hook_held_yes_user",
            Ended::Yes(Who::Client) => "hook_held_yes_client",
            Ended::No(Who::User) => "hook_held_no_user",
            Ended::No(Who::Client) => "hook_held_no_client",
            Ended::Without(Unanswered::Time) => "hook_held_no_time",
            Ended::Without(Unanswered::HookGone | Unanswered::CoreGone) => "hook_held_no_gone",
            Ended::Without(Unanswered::Vault) => "hook_held_no_vault",
            Ended::Without(Unanswered::Pane) => "hook_held_no_pane",
            Ended::Without(Unanswered::ByHand) => "hook_held_by_hand",
            Ended::Without(Unanswered::Conflict) => "hook_held_conflict",
        }
    }

    /// What the hook is told: a yes, or a no with its word
    /// (`mimir_judge::call::HELD_WHYS`).
    pub(crate) fn held(self) -> crate::guard::Held {
        use crate::guard::Held;
        match self {
            Ended::Yes(_) => Held::Yes,
            Ended::No(_) => Held::No("refused"),
            Ended::Without(Unanswered::Time) => Held::No("time"),
            Ended::Without(Unanswered::HookGone | Unanswered::CoreGone) => Held::No("gone"),
            Ended::Without(Unanswered::Vault) => Held::No("vault_locked"),
            Ended::Without(Unanswered::Pane) => Held::No("no_pane"),
            // No hook waits for the answer to such a question.
            Ended::Without(Unanswered::ByHand | Unanswered::Conflict) => Held::No("gone"),
        }
    }
}

/// One who can answer a held call (see the top of this file).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    /// The user, in Mimir's window.
    User,
    /// An AI client through the tool `held_call`: the pane it runs in
    /// itself, as the system of this machine proved it; `None` where nobody
    /// could.
    Client { own_pane: Option<PaneId> },
}

impl Source {
    /// Whether this source may give this answer to this call.
    pub(crate) fn admits(self, call: &HeldCall, yes: bool) -> Result<Who, HeldOutcome> {
        match self {
            Source::User => Ok(Who::User),
            Source::Client { own_pane } => {
                // Whoever cannot be placed may be the agent itself.
                let Some(own) = own_pane else {
                    return Err(HeldOutcome::ClientNotPlaced);
                };
                if own == call.pane {
                    return Err(HeldOutcome::OwnCall);
                }
                if yes && call.only_user {
                    return Err(HeldOutcome::OnlyUser);
                }
                Ok(Who::Client)
            }
        }
    }
}

/// A call the hook asks the core to hold.
pub(crate) struct Put {
    pub(crate) pane: PaneId,
    /// The tool, as Claude Code names it.
    pub(crate) tool: &'static str,
    /// The command, or the path or pattern: what the window shows.
    pub(crate) what: String,
    /// `what` is not all of it.
    pub(crate) cut: bool,
    /// The rule that asks.
    pub(crate) rule: &'static str,
    /// Only the user may say yes.
    pub(crate) only_user: bool,
    /// How long it stands.
    pub(crate) patience: Duration,
    /// The working directory the call runs in, where the hook knew it.
    pub(crate) directory: Option<String>,
    /// The names of the fields of the call that are neither judged nor
    /// shown ([`mimir_judge::call::unshown_fields`]).
    pub(crate) more: Vec<String>,
    /// The hook holds nothing: Claude Code asks about the call in the
    /// terminal as well, and this is what it calls the call
    /// ([`Put::in_terminal`]).
    pub(crate) terminal: Option<String>,
    /// The rule that hook asks by, as it says.
    pub(crate) asked_by: &'static str,
}

impl Put {
    /// The question about `call` in this pane. The text of the call is what
    /// is judged of it: the command, or every path and pattern, a line each,
    /// up to [`MAX_SHOWN`] bytes.
    ///
    /// **A yes covers the whole call, so nobody but the user says yes to
    /// one the window does not show whole** (finding M3 of the review of
    /// `w-ask`): a text that was cut here keeps the question for the user,
    /// and so do fields nobody sees ([`Put::with_more`]).
    pub(crate) fn of(
        call: &Call,
        pane: PaneId,
        rule: &'static str,
        only_user: bool,
        patience: Duration,
    ) -> Self {
        let whole: Vec<&str> = call.judged().map(|(_, value)| value).collect();
        let whole = whole.join("\n");
        let mut end = whole.len().min(MAX_SHOWN);
        while !whole.is_char_boundary(end) {
            end -= 1;
        }
        let cut = end < whole.len();
        Self {
            pane,
            tool: call.tool,
            cut,
            what: whole[..end].to_owned(),
            rule,
            only_user: only_user || cut,
            patience,
            directory: call.directory().map(str::to_owned),
            more: Vec::new(),
            terminal: None,
            asked_by: rule,
        }
    }

    /// The same question about a call its hook does not hold (a pane in a
    /// session of tmux, a pane on an SSH host: nothing proves to the hook
    /// who listens at its socket): Claude Code asks in the terminal as
    /// well. `call`: what Claude Code calls the call. No hook waits for the
    /// answer; the core presses the key for it where it can
    /// (`super::terminal_key`).
    pub(crate) fn in_terminal(mut self, call: String) -> Self {
        self.terminal = Some(call);
        self
    }

    /// The same question, of a hook that asks by this rule.
    pub(crate) fn asked_by(mut self, rule: &'static str) -> Self {
        self.asked_by = rule;
        self
    }

    /// What this question shows of its call, as one number: two words of a
    /// hook on one call that show something else have another one.
    fn print(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (self.tool, &self.what, self.cut).hash(&mut hasher);
        (&self.directory, &self.more).hash(&mut hasher);
        hasher.finish()
    }

    /// The same question about a call with these fields that are neither
    /// judged nor shown: with one, only the user may say yes.
    pub(crate) fn with_more(mut self, more: Vec<String>) -> Self {
        self.only_user |= !more.is_empty();
        self.more = more;
        self
    }
}

/// A call that is held.
pub(crate) struct HeldCall {
    pub(crate) pane: PaneId,
    pub(crate) tool: &'static str,
    what: String,
    cut: bool,
    pub(crate) rule: &'static str,
    /// Only the user may say yes: no AI client answers it for another agent.
    pub(crate) only_user: bool,
    /// Until when it stands: counted from the moment the core took it
    /// (finding M7 of the review of `w-ask`).
    until: Instant,
    directory: Option<String>,
    more: Vec<String>,
    /// The question stands in the terminal as well ([`Put::in_terminal`]).
    pub(super) terminal: Option<InTerminal>,
    /// Where the hook server hears how it ended.
    answer: oneshot::Sender<Ended>,
    /// Where whoever answered hears whether the entry of the answer is in
    /// the log ([`Waiting::written`]).
    written: oneshot::Receiver<bool>,
}

impl HeldCall {
    /// The call as the window is told it.
    fn told(&self, question: u64, now: Instant) -> ToldCall {
        let left = self.until.saturating_duration_since(now);
        ToldCall {
            question,
            pane: self.pane,
            tool: self.tool.to_owned(),
            what: Said::new(self.what.clone()),
            cut: self.cut,
            rule: self.rule.to_owned(),
            only_user: self.only_user,
            left_ms: u64::try_from(left.as_millis()).unwrap_or(u64::MAX),
            directory: self.directory.clone().map(Said::new),
            more: self.more.clone(),
            terminal: self.terminal.is_some(),
            by_hand: self.terminal.as_ref().is_some_and(|there| there.by_hand),
        }
    }
}

/// What is known of a question that stands in the terminal of its pane as
/// well.
pub(crate) struct InTerminal {
    /// What Claude Code calls the call.
    pub(super) call: String,
    /// Its call was seen among the open calls of the pane: once it is open
    /// no more, the question was answered in the terminal.
    pub(super) seen_open: bool,
    /// The core cannot say just now that a key it presses would answer this
    /// question: the window says that the terminal has to be answered by hand.
    /// Looked at anew with everything that is heard of the pane.
    pub(super) by_hand: bool,
}

/// What the hook server gets for a call that is held now: its number, and
/// where it hears how it ended.
pub(crate) struct Waiting {
    pub(crate) question: u64,
    pub(crate) answer: oneshot::Receiver<Ended>,
    /// Where the hook server says whether the entry of the answer is in the
    /// log, once it tried to write it: whoever answered hears "answered"
    /// only then, and only for `true` (finding L2 of the review of `w-ask`).
    /// Let go without a word where the question ended otherwise.
    pub(crate) written: oneshot::Sender<bool>,
}

/// Where whoever answered a held call hears whether the entry of the answer
/// is in the log.
pub(crate) type Written = oneshot::Receiver<bool>;

/// The book of the held calls.
#[derive(Default)]
pub(crate) struct HeldCalls {
    /// The number of the last question.
    last: u64,
    open: BTreeMap<u64, HeldCall>,
}

impl HeldCalls {
    /// Takes a call into the book. `Err` with the word for the hook
    /// (`mimir_judge::call::HELD_WHYS`) where the book is full.
    pub(crate) fn put(&mut self, put: Put, now: Instant) -> Result<Waiting, &'static str> {
        // A hook that is gone has let go of its question: its place is free.
        self.open.retain(|_, call| !call.answer.is_closed());
        let of_pane = self
            .open
            .values()
            .filter(|call| call.pane == put.pane)
            .count();
        if self.open.len() >= MAX_HELD || of_pane >= MAX_HELD_OF_A_PANE {
            return Err("busy");
        }
        self.last += 1;
        let question = self.last;
        let (answer, heard) = oneshot::channel();
        let (written, is_written) = oneshot::channel();
        self.open.insert(
            question,
            HeldCall {
                pane: put.pane,
                tool: put.tool,
                what: put.what,
                cut: put.cut,
                rule: put.rule,
                only_user: put.only_user,
                until: now + put.patience,
                directory: put.directory,
                more: put.more,
                terminal: put.terminal.map(|call| InTerminal {
                    call,
                    seen_open: false,
                    by_hand: false,
                }),
                answer,
                written: is_written,
            },
        );
        Ok(Waiting {
            question,
            answer: heard,
            written,
        })
    }

    /// The call of this number, if it still stands.
    pub(crate) fn get(&self, question: u64) -> Option<&HeldCall> {
        self.open.get(&question)
    }

    /// Ends a call with this word and tells its hook. `false` if it does not
    /// stand any more.
    pub(crate) fn end(&mut self, question: u64, ended: Ended) -> bool {
        self.end_heard(question, ended).is_some()
    }

    /// [`HeldCalls::end`], with where it is heard whether the entry of this
    /// end is in the log; `None` if the call does not stand any more.
    pub(crate) fn end_heard(&mut self, question: u64, ended: Ended) -> Option<Written> {
        let call = self.open.remove(&question)?;
        // A hook that is gone hears nothing, and needs not.
        let _ = call.answer.send(ended);
        Some(call.written)
    }

    /// The numbers of the calls of a pane, the oldest first.
    pub(crate) fn of_pane(&self, pane: PaneId) -> Vec<u64> {
        self.open
            .iter()
            .filter(|(_, call)| call.pane == pane)
            .map(|(question, _)| *question)
            .collect()
    }

    /// The questions of a pane that stand in its terminal as well, with
    /// their numbers, the oldest first.
    pub(super) fn in_terminal_mut(
        &mut self,
        pane: PaneId,
    ) -> impl Iterator<Item = (u64, &mut InTerminal)> {
        self.open.iter_mut().filter_map(move |(question, call)| {
            if call.pane != pane {
                return None;
            }
            Some((*question, call.terminal.as_mut()?))
        })
    }

    /// Keeps every call of a pane for the user: no AI client says yes to one
    /// any more.
    pub(crate) fn keep_for_the_user(&mut self, pane: PaneId) {
        for call in self.open.values_mut().filter(|call| call.pane == pane) {
            call.only_user = true;
        }
    }

    /// The numbers of every call, the oldest first.
    pub(crate) fn all(&self) -> Vec<u64> {
        self.open.keys().copied().collect()
    }

    /// Every call as the window is told it, the oldest first.
    pub(crate) fn told(&self, now: Instant) -> Vec<ToldCall> {
        self.open
            .iter()
            .map(|(question, call)| call.told(*question, now))
            .collect()
    }

    /// How many calls are held.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.open.len()
    }
}

/// Whether a vault is there and does not let anything be given right now:
/// locked, or gone although there was one. Without a vault nothing waits.
pub(crate) fn vault_waits(state: SealState) -> bool {
    matches!(state, SealState::Locked | SealState::Gone)
}

/// The answer of a source to a call in the book, with everything that holds
/// for every source: the question stands, it is one of the pane the answer
/// names, and the source may give this answer. The place, the pane's
/// isolation and the vault are the caller's to have looked at
/// ([`State::answer_held`]).
#[cfg(test)]
pub(crate) fn answered(
    book: &mut HeldCalls,
    question: u64,
    named: Option<PaneId>,
    yes: bool,
    source: Source,
) -> HeldOutcome {
    answered_heard(book, question, named, yes, source).0
}

/// [`answered`], with where it is heard whether the entry of the answer is
/// in the log: there for [`HeldOutcome::Answered`] and for nothing else.
/// "Answered" is the book's word; whoever tells it on waits for the entry
/// first ([`written_outcome`]).
pub(crate) fn answered_heard(
    book: &mut HeldCalls,
    question: u64,
    named: Option<PaneId>,
    yes: bool,
    source: Source,
) -> (HeldOutcome, Option<Written>) {
    let Some(call) = book.get(question) else {
        return (HeldOutcome::Gone, None);
    };
    if named.is_some_and(|named| named != call.pane) {
        return (HeldOutcome::OtherPane, None);
    }
    let who = match source.admits(call, yes) {
        Ok(who) => who,
        Err(refused) => return (refused, None),
    };
    let ended = if yes { Ended::Yes(who) } else { Ended::No(who) };
    match book.end_heard(question, ended) {
        Some(written) => (HeldOutcome::Answered, Some(written)),
        None => (HeldOutcome::Gone, None),
    }
}

/// What whoever answered is told in the end: "answered" only once the entry
/// of the answer is in the log (finding L2 of the review of `w-ask`). An
/// entry that could not be written, or a hook server that let go of the
/// question first (its hook was gone, or its time was over in the same
/// moment), is [`HeldOutcome::NotWritten`]: the call does not run.
pub(crate) async fn written_outcome(written: Written) -> HeldOutcome {
    match written.await {
        Ok(true) => HeldOutcome::Answered,
        Ok(false) | Err(_) => HeldOutcome::NotWritten,
    }
}

impl CoreLink {
    /// Has the core hold a call of an agent and put it to the user. `Err`
    /// with the word for the hook where it does not: no such pane, a vault
    /// that waits, a full book, or a core that has stopped.
    pub(crate) async fn hold(&self, put: Put) -> Result<Waiting, &'static str> {
        let (reply, answer) = oneshot::channel();
        {
            let core = self.0.upgrade().ok_or("gone")?;
            let asked = Envelope::HoldCall {
                put: Box::new(put),
                reply,
            };
            core.send(asked).await.map_err(|_| "gone")?;
        }
        answer.await.unwrap_or(Err("gone"))
    }

    /// Tells the core that a held call is over without an answer. Back once
    /// the core has it in its queue.
    pub(crate) async fn held_over(&self, question: u64, why: Unanswered) {
        if let Some(core) = self.0.upgrade() {
            let _ = core.send(Envelope::HeldOver { question, why }).await;
        }
    }
}

impl State {
    /// Whether the vault of this core waits to be opened, as its seals say.
    pub(super) fn held_vault_waits(&self) -> bool {
        vault_waits(self.held_seals.state())
    }

    /// Whether a pane can have a question put for it: it is there, and it is
    /// An isolated pane has its questions as every other (the owner's
    /// decision of 1 January 2027, finding M1 of the review of `w-ask`: "Du
    /// wirst gefragt, KI nie"): they are the user's alone
    /// ([`State::hold_call`], [`State::keep_held_for_the_user`]), and no AI
    /// client answers one ([`State::answer_held`]) or is told of one (the
    /// gate, `crate::access::held`).
    fn held_pane_stands(&self, pane: PaneId) -> bool {
        self.panes.contains_key(&pane)
    }

    /// The pane was isolated: what is held for it stays, and is the user's
    /// alone from here on, also once the isolation is lifted again.
    pub(super) fn keep_held_for_the_user(&mut self, pane: PaneId) {
        self.held.keep_for_the_user(pane);
    }

    /// Tells the window something about the held calls. The queue of the
    /// events may be full for a moment: then the word waits for its room,
    /// and the window takes a question away by itself when its time is over.
    fn tell_held(&self, event: Event) {
        if let Err(mpsc::error::TrySendError::Full(event)) = self.events.try_send(event) {
            let events = self.events.clone();
            tokio::spawn(async move {
                let _ = events.send(event).await;
            });
        }
    }

    /// `Envelope::HoldCall`: takes a call into the book and tells the
    /// window.
    pub(super) fn hold_call(&mut self, mut put: Put) -> Result<Waiting, &'static str> {
        if !self.held_pane_stands(put.pane) {
            return Err("no_pane");
        }
        // The question of an isolated pane is the user's alone.
        put.only_user |= self.typed_into.is_isolated(put.pane);
        // One question for one call: a second word of a hook on a call whose
        // question stands in the terminal puts no second one.
        // A second word that says something else of the same call than the
        // first did: one of the two is not the hook of that call, and nobody
        // here can say which. The question leaves the window, and no key is
        // pressed for that call (`super::terminal_key`): the terminal shows
        // what is really asked, and is answered by hand.
        let terminal = put.terminal.clone();
        let print = put.print();
        if let Some(call) = &terminal {
            let pane = put.pane;
            // Held against the first word on this call, also where its
            // question was answered already.
            let calls = self.agent_more.calls.entry(pane).or_default();
            if !calls.shown(call, print, put.asked_by) {
                self.terminal_conflict(pane, call);
                return Err("busy");
            }
            // One question for one call.
            let mut standing = self.held.in_terminal_mut(pane);
            if standing.any(|(_, there)| there.call == *call) {
                return Err("busy");
            }
        }
        if self.held_vault_waits() {
            return Err("vault_locked");
        }
        let now = Instant::now();
        let pane = put.pane;
        let waiting = self.held.put(put, now)?;
        // Whether a key of the core's would answer this question, as far as
        // that can be said now: the window says so with the question. And with
        // those that stand in this terminal already: with this one beside them
        // it may be another matter.
        let mut changed = match terminal {
            Some(_) => self.keys_that_could_go(pane),
            None => Vec::new(),
        };
        changed.retain(|question| *question != waiting.question);
        changed.push(waiting.question);
        self.tell_held_again(&changed);
        Ok(waiting)
    }

    /// Looks anew at which questions of a pane a key of the core's would
    /// answer. The numbers of those for which that is another matter now.
    fn keys_that_could_go(&mut self, pane: PaneId) -> Vec<u64> {
        let asked: Vec<(u64, String, bool)> = self
            .held
            .in_terminal_mut(pane)
            .map(|(question, there)| (question, there.call.clone(), there.by_hand))
            .collect();
        let now: Vec<(u64, bool)> = asked
            .into_iter()
            .map(|(question, call, before)| (question, !self.key_could_go(pane, &call), before))
            .filter(|(_, by_hand, before)| by_hand != before)
            .map(|(question, by_hand, _)| (question, by_hand))
            .collect();
        for (question, there) in self.held.in_terminal_mut(pane) {
            if let Some((_, by_hand)) = now.iter().find(|(changed, _)| *changed == question) {
                there.by_hand = *by_hand;
            }
        }
        now.into_iter().map(|(question, _)| question).collect()
    }

    /// Something was heard of a pane: the window hears of each of its questions
    /// that the core could answer in the terminal before and cannot now, or the
    /// other way round.
    pub(super) fn keys_looked_at(&mut self, pane: PaneId) {
        let changed = self.keys_that_could_go(pane);
        self.tell_held_again(&changed);
    }

    /// Tells the window of these questions as they are now: a new one, or one it
    /// has already.
    fn tell_held_again(&mut self, questions: &[u64]) {
        let now = Instant::now();
        for question in questions {
            if let Some(call) = self.held.get(*question) {
                let call = call.told(*question, now);
                self.tell_held(Event::CallHeld { call });
            }
        }
    }

    /// `Envelope::HeldOver`: a held call ended without an answer.
    pub(super) fn held_over(&mut self, question: u64, why: Unanswered) {
        if self.held.end(question, Ended::Without(why)) {
            let conflict = why == Unanswered::Conflict;
            self.tell_held(Event::HeldCallOver { question, conflict });
        }
    }

    /// Ends every held call of a pane: it was closed.
    pub(super) fn end_held_of(&mut self, pane: PaneId) {
        for question in self.held.of_pane(pane) {
            self.held_over(question, Unanswered::Pane);
        }
    }

    /// `Request::HeldCalls`: every call that is held.
    pub(super) fn held_calls(&self) -> Vec<ToldCall> {
        self.held.told(Instant::now())
    }

    /// `Request::AnswerHeld`: the answer of a source to a held call. With
    /// [`HeldOutcome::Answered`] comes where it is heard whether the entry
    /// of the answer is in the log: the caller tells "answered" only after
    /// that ([`written_outcome`]), and never waits for it in the core's own
    /// turn.
    pub(super) fn answer_held(
        &mut self,
        question: u64,
        named: Option<PaneId>,
        yes: bool,
        source: Source,
    ) -> (HeldOutcome, Option<Written>) {
        let Some(pane) = self.held.get(question).map(|call| call.pane) else {
            return (HeldOutcome::Gone, None);
        };
        // What went wrong since the question was put ends it for everybody.
        if !self.held_pane_stands(pane) {
            self.held_over(question, Unanswered::Pane);
            return (HeldOutcome::PaneClosed, None);
        }
        // No AI client answers for an isolated pane, with a yes or a no: the
        // question stays for the user.
        if source != Source::User && self.typed_into.is_isolated(pane) {
            return (HeldOutcome::PaneClosed, None);
        }
        if self.held_vault_waits() {
            for question in self.held.all() {
                self.held_over(question, Unanswered::Vault);
            }
            return (HeldOutcome::VaultLocked, None);
        }
        let (outcome, written) = answered_heard(&mut self.held, question, named, yes, source);
        if outcome == HeldOutcome::Answered {
            self.tell_held(Event::HeldCallOver {
                question,
                conflict: false,
            });
        }
        (outcome, written)
    }
}

#[cfg(test)]
#[path = "held_calls_tests.rs"]
mod tests;
