//! The third section of the page "Sessions": which panes run or ran
//! isolated (docs/SPEC.md, "Seite Sitzungen", "Isolierte Panes"), and what
//! a click on "Resume" carries beyond the name of the session.
//!
//! The records document. They hold nothing from a pane, the section has no
//! action, and it is shown with a locked vault like everything else that
//! Mimir keeps: what is stored stands in the program.

use gpui::{div, prelude::*, rgb, AnyElement, Context, Div};
use mimir_proto::PaneId;
use rust_i18n::t;

use super::{block, changed_text, SessionsPage, PANE_COLUMN, PROSE_WIDTH};
use crate::ai_page::as_data;
use crate::page;
use crate::theme::{m, PAD, PAD_SMALL, TEXT, TEXT_FAINT};

/// The record that a pane runs or ran isolated, as a line shows it. The
/// owner makes it from the core's answer and names the machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordLine {
    pub pane: PaneId,
    /// The name of the profile of its host, or its id where the profile is
    /// gone; `None` for this machine. The user's words or an id: data.
    pub machine: Option<String>,
    /// Milliseconds since the Unix epoch, by the clock of this machine.
    pub since_ms: u64,
    /// `None` while the pane still runs isolated.
    pub until_ms: Option<u64>,
    /// When a mark that rests on the record was lifted last.
    pub lifted_ms: Option<u64>,
    /// Whether the seal of the entry holds.
    pub sealed: bool,
}

/// What the core said of the panes that run or ran isolated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Records {
    /// The core has not answered yet.
    Asking,
    /// Its answer, the newest first, and the time of this machine when it
    /// came. `more`: older ones exist beyond these.
    Answered {
        lines: Vec<RecordLine>,
        more: bool,
        now_ms: u64,
    },
    /// The core refused, in its words.
    Refused(String),
}

impl SessionsPage {
    /// What the core said of the panes that run or ran isolated.
    pub fn set_records(&mut self, records: Records, cx: &mut Context<Self>) {
        if self.records != records {
            self.records = records;
            cx.notify();
        }
    }

    pub fn records(&self) -> &Records {
        &self.records
    }

    /// What resuming this session carries beside its name, as its row
    /// showed it: the line the user read (none where the row showed none
    /// and the page asked first), and whether its pane is to begin
    /// isolated: the session ran isolated, or Mimir cannot tell right now
    /// which did. A session that is not on the page (the list changed under
    /// the click) has no line and begins isolated: nothing is assumed.
    pub fn resume_terms(&self, project: &str, session: &str) -> (Option<String>, bool) {
        let unknown = self.marks_unknown();
        self.sessions()
            .iter()
            .find(|listed| listed.project == project && listed.session == session)
            .map_or((None, true), |listed| {
                let line = listed.resume_line.as_ref().map(|line| line.as_str().to_owned());
                (line, listed.ran_isolated || unknown)
            })
    }

    /// Whether resuming the session in this row opens its pane isolated.
    pub(super) fn opens_isolated(&self, row: usize) -> bool {
        let unknown = self.marks_unknown();
        self.sessions()
            .get(row)
            .is_some_and(|session| session.pane.is_none() && (session.ran_isolated || unknown))
    }

    /// The section: its name on a line, then one line for each record, or
    /// the words that stand in their place.
    pub(super) fn record_blocks(&mut self, blocks: &mut Vec<AnyElement>) {
        let title = page::section(t!("sessions.records_title").into_owned())
            .debug_selector(|| "sessions-records".into());
        self.push(blocks, block().child(title));
        let said = |name: &'static str, text: String| {
            block().mt(m(PAD_SMALL)).child(
                page::note(text)
                    .max_w(m(PROSE_WIDTH))
                    .debug_selector(move || name.into()),
            )
        };
        let (lines, more, now_ms) = match self.records.clone() {
            Records::Asking => {
                let asking = said("sessions-records-asking", t!("sessions.records_asking").into_owned());
                return self.push(blocks, asking);
            }
            Records::Refused(reason) => {
                let words = t!("sessions.records_refused", reason = as_data(&reason)).into_owned();
                return self.push(blocks, said("sessions-records-refused", words));
            }
            Records::Answered { lines, more, now_ms } => (lines, more, now_ms),
        };
        if lines.is_empty() {
            let none = said("sessions-records-none", t!("sessions.records_none").into_owned());
            self.push(blocks, none);
        }
        for (place, line) in lines.iter().enumerate() {
            let entry = Self::record_line(place, line, now_ms);
            self.push(blocks, entry);
        }
        if more {
            let older = said("sessions-records-more", t!("sessions.records_more").into_owned());
            self.push(blocks, older);
        }
        let what = said("sessions-records-what", t!("sessions.records_what").into_owned());
        self.push(blocks, what);
    }

    /// One record: the pane, where it is, from when to when, and below it
    /// what else there is to say of it. Signs and words, never colour alone.
    fn record_line(place: usize, line: &RecordLine, now_ms: u64) -> Div {
        let pane = page::cell(PANE_COLUMN)
            .truncate()
            .text_color(rgb(TEXT))
            .child(t!("sessions.in_pane", pane = line.pane.0).into_owned());
        let machine = match &line.machine {
            Some(machine) => as_data(machine),
            None => t!("sessions.this_machine").into_owned(),
        };
        let since = changed_text(line.since_ms, now_ms);
        let when = match line.until_ms {
            Some(until) => t!(
                "sessions.record_ran",
                since = since,
                until = changed_text(until, now_ms)
            ),
            None => t!("sessions.record_runs", since = since),
        };
        let first = div()
            .w_full()
            .flex()
            .gap(m(PAD))
            .child(pane)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(format!("{machine}  {when}")),
            );
        let lifted = line.lifted_ms.map(|lifted| {
            t!("sessions.record_lifted", when = changed_text(lifted, now_ms)).into_owned()
        });
        let unsealed = (!line.sealed).then(|| t!("sessions.record_unsealed").into_owned());
        let below: Vec<String> = lifted.into_iter().chain(unsealed).collect();
        block()
            .debug_selector(move || format!("sessions-record-{place}"))
            .mt(m(PAD_SMALL))
            .child(first)
            .children((!below.is_empty()).then(|| {
                div()
                    .pl(m(PANE_COLUMN + PAD))
                    .text_color(rgb(TEXT_FAINT))
                    .child(below.join("  "))
            }))
    }
}
