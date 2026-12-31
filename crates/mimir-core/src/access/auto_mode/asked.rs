//! A command of the hard list in a pane in auto mode does not hold its client
//! up (`docs/SPEC.md`, "Automodus eines Panes", "Ein Befehl der festen Liste
//! hält niemanden auf"; finding M5 of the second review of 30 December 2026).
//!
//! In every other pane a call that is asked about waits for the user, up to
//! two minutes. An agent that works by itself stood still for each. Here the
//! call is answered at once: nothing ran, the user is asked, call again with
//! the same line. The question stands on without the call.
//!
//! What the user's yes gives is **one run of exactly that line**, and no
//! right ([`Gate::take_answer`]):
//!
//! - for this pane, this client on this connection, and the line to the byte;
//! - once: it is gone the moment a call takes it, whatever comes of the call;
//! - for [`ANSWER_LASTS`], and only while the shell stands where it stood when
//!   the question was put and the judge finds the same in the line;
//! - void with every no: of the user to another question in this pane, with
//!   the end of auto mode there for whatever reason, with an isolation, with
//!   anything the user takes away in any window, and when the client goes;
//! - void once anything else of a client goes into the pane: a line can do
//!   something else after it ([`Gate::goes_into_a_pane`]; finding L1 of the
//!   review of `cee393bc`).
//!
//! Where nobody can say in which directory the shell stands no yes is kept,
//! and the call waits as in any other pane.
//!
//! A question that still stands goes from the window with the same ends.
//! Both the answer and the run are in the log ([`QUESTION_ALLOWED`],
//! [`QUESTION_REFUSED`], [`ANSWERED_BEFORE`]). The line is kept in memory
//! alone and is in no log.
//!
//! Outside auto mode a call waits as before: there a client may be one that
//! does not know to call again, and to such a one an answer that came early
//! would read as a refusal.

use std::fmt;
use std::sync::{Arc, Weak};
use std::time::Duration;

use mimir_proto::control::{RefusalCode, Tool};
use tokio::task::AbortHandle;

use super::super::at_click::Seen;
use super::super::{
    fixed, open_call, Caller, Check, Confirmation, Gate, Judged, Offer, OnceWhy, OnlyOnce, Record,
    Refusal, State, Verdict,
};
use crate::audit::AuditEntry;
use crate::command::Danger;

/// The words of the entries for the user's answer to such a question.
pub const QUESTION_ALLOWED: &str = "auto_question_allowed";
pub const QUESTION_REFUSED: &str = "auto_question_refused";
/// What `allowed_by` says of a command that ran on such a yes.
pub const ANSWERED_BEFORE: &str = "answered_before";

/// How long a yes waits for the call it is for.
pub const ANSWER_LASTS: Duration = Duration::from_secs(10 * 60);
/// How many questions and yeses that wait one client may have, and all
/// together.
pub const MOST_ASKED_OF_A_CLIENT: usize = 3;
pub const MOST_ASKED: usize = 8;

const TOO_MANY_ASKED: &str = "Several commands of yours wait for the user's answer already. \
    Nothing was asked or run; go on with other work until the user has answered.";
const ANSWER_VOID: &str = "Nothing was sent: what the user said yes to does not hold any more \
    (the pane, its directory or auto mode changed). Call again; Mimir asks the user then.";

/// What a yes was given to, looked at again before the command is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::access) struct Answered {
    directory: Option<String>,
    dangers: Vec<Danger>,
    seen: Seen,
    /// By the clock of the gate.
    given: u64,
}

#[derive(Debug)]
enum Stands {
    /// The user is being asked; the task that hears the answer.
    Asked(Option<AbortHandle>),
    Allowed(Answered),
}

/// A question that was put for a call which did not wait for it.
pub(super) struct Question {
    id: u64,
    caller: Caller,
    pane: u64,
    command: String,
    directory: Option<String>,
    dangers: Vec<Danger>,
    stands: Stands,
}

impl fmt::Debug for Question {
    /// Not the command: it may hold what does not belong in a log.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Question")
            .field("id", &self.id)
            .field("pane", &self.pane)
            .finish_non_exhaustive()
    }
}

impl Question {
    fn is_of(&self, caller: &Caller, pane: u64, command: &str) -> bool {
        self.caller == *caller && self.pane == pane && self.command == command
    }

    fn is_allowed(&self) -> bool {
        matches!(self.stands, Stands::Allowed(_))
    }

    /// Whether it is a yes nobody came for in time. A yes from after now is
    /// one of a clock that was set back since.
    fn is_late(&self, now: u64) -> bool {
        let lasts = u64::try_from(ANSWER_LASTS.as_millis()).unwrap_or(u64::MAX);
        match &self.stands {
            Stands::Asked(_) => false,
            Stands::Allowed(answered) => answered.given > now || now - answered.given >= lasts,
        }
    }
}

impl State {
    /// Takes the questions and yeses away that fit: a question goes from the
    /// window with the task that waits for its answer.
    fn void_questions(&mut self, fits: impl Fn(&Question) -> bool) {
        self.auto.asked.retain(|question| {
            let goes = fits(question);
            if let (true, Stands::Asked(Some(task))) = (goes, &question.stands) {
                task.abort();
            }
            !goes
        });
    }

    /// Auto mode of the pane ended, or it never had any.
    pub(super) fn void_questions_in(&mut self, pane: u64) {
        self.void_questions(|question| question.pane == pane);
    }

    /// The user said no to a question about this pane: no yes from before
    /// waits in it any more.
    pub(in crate::access) fn void_answers_in(&mut self, pane: u64) {
        self.void_questions(|question| question.pane == pane && question.is_allowed());
    }

    /// The client on this connection has gone.
    pub(in crate::access) fn void_questions_of(&mut self, connection: u64) {
        self.void_questions(|question| question.caller.connection == connection);
    }
}

impl Gate {
    /// Has questions of this gate stand on without the call they were put
    /// for. Until this is called every call waits for its answer.
    pub fn answers_at_once(self: &Arc<Self>) {
        let _ = self.itself.set(Arc::downgrade(self));
    }

    /// The user's yes to exactly this call, if there is one that still
    /// holds. Used up by this.
    pub(in crate::access) fn take_answer(
        &self,
        record: &Record,
        tool: &Tool,
        judged: Option<&Judged>,
    ) -> Option<Answered> {
        let (Tool::RunCommand { pane, command }, Some(judged)) = (tool, judged) else {
            return None;
        };
        if self.state().auto.asked.is_empty() {
            return None;
        }
        // What was taken away in another window voids it as well.
        self.hear_of_others();
        let now = (self.clock)();
        let caller = record.caller();
        let mut state = self.state();
        state.void_questions(|question| question.is_late(now));
        let place = state
            .auto
            .asked
            .iter()
            .position(|kept| kept.is_allowed() && kept.is_of(&caller, *pane, command))?;
        let Stands::Allowed(answered) = state.auto.asked.remove(place).stands else {
            return None;
        };
        let holds =
            answered.seen == state.seen() && answered.is_to(judged) && state.has_auto(*pane);
        holds.then_some(answered)
    }

    /// Right before a command is carried out on such a yes: it is judged once
    /// more, from where the shell stands now, and then everything that voids
    /// the yes is looked at. As [`Gate::auto_still_lets`].
    pub(in crate::access) async fn answer_still_holds(
        &self,
        connection: u64,
        tool: &Tool,
        answered: &Answered,
    ) -> Result<(), Refusal> {
        let judged = self.judge(tool).await?;
        let is_same = judged.is_some_and(|judged| answered.is_to(&judged));
        self.check_call(connection, tool).await?;
        self.hear_of_others();
        let is_in_auto = tool.pane().is_some_and(|pane| self.auto_mode(pane));
        if is_same && is_in_auto && self.state().seen() == answered.seen {
            Ok(())
        } else {
            Err(fixed(RefusalCode::Invalid, ANSWER_VOID))
        }
    }

    /// Something of a client is about to go into a pane: no yes to another
    /// line waits in it any more. The yes this call itself came with is used
    /// up already. And whoever may talk there unasked waits after it
    /// ([`super::talking`]).
    pub(in crate::access) fn goes_into_a_pane(&self, tool: &Tool) {
        if let Tool::RunCommand { pane, .. }
        | Tool::WriteText { pane, .. }
        | Tool::SendEnter { pane, .. }
        | Tool::SendKey { pane, .. } = tool
        {
            let mut state = self.state();
            state.void_answers_in(*pane);
            state.is_typed_into(tool);
        }
    }

    /// Puts a call to the user without having it wait: what the client is
    /// told at once. `None` for every call that waits as before: any but a
    /// command in a pane in auto mode, one that came over no connection, for
    /// whom a yes could not be kept, and one of which nobody can say where it
    /// would run.
    pub(in crate::access) fn ask_aside(
        &self,
        record: &Record,
        tool: &Tool,
        judged: &Judged,
        question_key: u64,
    ) -> Option<Refusal> {
        let Tool::RunCommand { pane, command } = tool else {
            return None;
        };
        let gate = self.itself.get().and_then(Weak::upgrade)?;
        let keeps_a_yes = record.connection != 0 && judged.directory.is_some();
        if !keeps_a_yes || !self.auto_for_clients().contains(pane) {
            return None;
        }
        let asked = Refusal {
            code: RefusalCode::Asked,
            message: format!(
                "Asked in Mimir's window, not run: {}. Call again with the same line once the \
                 user has answered; a yes is for one run within 10 minutes.",
                judged.why
            ),
        };
        let now = (self.clock)();
        let caller = record.caller();
        let id = {
            let mut state = self.state();
            state.void_questions(|question| question.is_late(now));
            let stands = &state.auto.asked;
            if stands
                .iter()
                .any(|kept| kept.is_of(&caller, *pane, command))
            {
                // It is before the user already.
                return Some(asked);
            }
            let mine = stands.iter().filter(|kept| kept.caller == caller).count();
            if mine >= MOST_ASKED_OF_A_CLIENT || stands.len() >= MOST_ASKED {
                return Some(fixed(RefusalCode::RateLimited, TOO_MANY_ASKED));
            }
            state.auto.last_asked = state.auto.last_asked.wrapping_add(1);
            let id = state.auto.last_asked;
            state.auto.asked.push(Question {
                id,
                caller,
                pane: *pane,
                command: command.clone(),
                directory: judged.directory.clone(),
                dangers: judged.check.dangers.clone(),
                stands: Stands::Asked(None),
            });
            id
        };
        let question = Confirmation {
            client: record.client.clone(),
            tool: tool.clone(),
            // Once or no: nothing in it can be made a rule.
            check: Some(Check {
                words: Vec::new(),
                sets: Vec::new(),
                ..judged.check.clone()
            })
            .filter(|check| !check.dangers.is_empty() || check.shown.is_some()),
            once: Some(OnlyOnce {
                why: OnceWhy::AutoList,
                auto_mode_would: false,
            }),
        };
        let pane = *pane;
        let hears = async move {
            gate.hear_the_answer(id, pane, question, question_key).await;
        };
        let task = tokio::spawn(hears).abort_handle();
        let mut state = self.state();
        match state.auto.asked.iter_mut().find(|kept| kept.id == id) {
            Some(kept) => {
                if let Stands::Asked(waits) = &mut kept.stands {
                    *waits = Some(task);
                }
            }
            // Answered with a no already, or voided meanwhile.
            None => task.abort(),
        }
        Some(asked)
    }

    /// Waits for the user's answer to a question whose call is over, and
    /// keeps a yes. Aborted where the question is void.
    async fn hear_the_answer(&self, id: u64, pane: u64, question: Confirmation, key: u64) {
        let (verdict, way) = self.ask_user(question, Offer::Once).await;
        // The moment of the answer: what the user takes away from here on is
        // the later word.
        let clicked = self.clicked();
        let is_yes = verdict == Verdict::Once;
        if !is_yes {
            // A no and no answer alike, as for a call that waits.
            self.remember_refused(key);
            self.state().void_answers_in(pane);
        }
        let entry = AuditEntry {
            allowed_by: way.map(|way| way.word().to_owned()),
            ..self.pane_entry(
                pane,
                if is_yes {
                    QUESTION_ALLOWED
                } else {
                    QUESTION_REFUSED
                },
            )
        };
        // The entry first; the run it is for gets its own.
        open_call::note(Arc::clone(&self.audit), entry).await;
        let given = (self.clock)();
        let mut state = self.state();
        let Some(place) = state.auto.asked.iter().position(|kept| kept.id == id) else {
            return;
        };
        if is_yes {
            let kept = &mut state.auto.asked[place];
            kept.stands = Stands::Allowed(Answered {
                directory: kept.directory.clone(),
                dangers: kept.dangers.clone(),
                seen: clicked.seen,
                given,
            });
        } else {
            state.auto.asked.remove(place);
        }
    }
}

impl Answered {
    /// Whether a call is judged now as the one was that the user saw: from
    /// the same directory, one that is known, with the same found in it.
    fn is_to(&self, judged: &Judged) -> bool {
        self.directory.is_some()
            && self.directory == judged.directory
            && self.dangers == judged.check.dangers
    }
}
