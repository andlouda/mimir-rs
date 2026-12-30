//! The third section of the page "Sessions": which panes run or ran
//! isolated (docs/SPEC.md, "Seite Sitzungen", "Isolierte Panes"), and what
//! a click on "Resume" carries beyond the name of the session.
//!
//! The records document. They hold nothing from a pane, the section has no
//! action and decides nothing, and it needs no vault: what is stored
//! stands in the program. Whether the pane of a resumed session begins
//! isolated is the core's word ([`PastSession::resume_isolated`]), which
//! it takes from these records and the listing; the page only shows it.

use gpui::{div, prelude::*, rgb, AnyElement, Context, Div};
use mimir_proto::{IsolatedBy, IsolationEnd, PaneId, PastSession};
use rust_i18n::t;

use super::{block, changed_text, SessionsPage, PANE_COLUMN};
use crate::ai_page::as_data;
use crate::page;
use crate::page_layout::READING_WIDTH;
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
    /// `None` while the pane still runs isolated, and where an earlier
    /// run ended without saying.
    pub until_ms: Option<u64>,
    /// Whether the window shows the pane right now: an entry without an
    /// end whose pane is not open has an end nobody wrote down.
    pub open: bool,
    /// How the isolation began.
    pub by: IsolatedBy,
    /// How it ended, where that is known.
    pub ended: Option<IsolationEnd>,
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
        /// Whether the place of the records can be read and written. If
        /// not, no pane that is isolated now is being recorded, and every
        /// session is resumed isolated: the section says so first.
        usable: bool,
        /// Since when the records are whole, where the core said it.
        known_since_ms: Option<u64>,
        /// The records carry no seal although they could: they are listed,
        /// and every session is resumed isolated all the same.
        unsealed: bool,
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

    /// Whether the core said that the records cannot be kept right now.
    /// Unknown (not answered, refused) is not "cannot": the core's word on
    /// each session covers that.
    pub fn records_unusable(&self) -> bool {
        matches!(self.records, Records::Answered { usable: false, .. })
    }

    /// Why every session is resumed isolated, whatever its row would say
    /// for itself, as the key of the sentence that tells it: the records
    /// cannot be read, or they carry no seal. `None` where the core judges
    /// each session.
    pub(super) fn all_isolated_why(&self) -> Option<&'static str> {
        match self.records {
            Records::Answered { usable: false, .. } => Some("sessions.all_isolated"),
            Records::Answered { unsealed: true, .. } => Some("sessions.all_isolated_unsealed"),
            _ => None,
        }
    }

    /// While the records of isolated panes cannot be read, or cannot be
    /// believed where they say that nothing ran isolated: one sentence
    /// above the earlier sessions, in the colour of text, that says why
    /// every one of them is resumed isolated and that the user lifts the
    /// isolation of the new pane. Said once, where it is read before the
    /// first row, and not under each of up to two hundred rows (finding
    /// R5-L3 of the review of w-resume-5). Nothing where there is no
    /// session to resume.
    pub(super) fn all_isolated_block(&mut self, blocks: &mut Vec<AnyElement>) {
        let Some(why) = self.all_isolated_why() else {
            return;
        };
        if self.sessions().is_empty() {
            return;
        }
        let words = page::note(t!(why).into_owned())
            .debug_selector(|| "sessions-all-isolated".into())
            .text_color(rgb(TEXT))
            .max_w(m(READING_WIDTH));
        self.push(blocks, block().mt(m(PAD_SMALL)).child(words));
    }

    /// What resuming this session carries beside its name, as its row
    /// showed it: the line the user read (none where the row showed none
    /// and the page asked first), and whether its pane is to begin
    /// isolated, which is the core's word on the session and nothing the
    /// page works out. A session that is not on the page (the list changed
    /// under the click) has no line and begins isolated: nothing is
    /// assumed.
    pub fn resume_terms(&self, project: &str, session: &str) -> (Option<String>, bool) {
        self.sessions()
            .iter()
            .find(|listed| listed.project == project && listed.session == session)
            .map_or((None, true), |listed| {
                let line = listed
                    .resume_line
                    .as_ref()
                    .map(|line| line.as_str().to_owned());
                (line, listed.resume_isolated)
            })
    }

    /// Whether resuming the session in this row opens its pane isolated.
    pub(super) fn opens_isolated(&self, row: usize) -> bool {
        let isolated = |session: &PastSession| session.pane.is_none() && session.resume_isolated;
        self.sessions().get(row).is_some_and(isolated)
    }

    /// The section: its name on a line, then one line for each record, or
    /// the words that stand in their place.
    pub(super) fn record_blocks(&mut self, blocks: &mut Vec<AnyElement>) {
        let title = t!("sessions.records_title").into_owned();
        self.begin_section(blocks, "sessions-records", title);
        let said = |name: &'static str, text: String| {
            block().mt(m(PAD_SMALL)).child(
                page::note(text)
                    .max_w(m(READING_WIDTH))
                    .debug_selector(move || name.into()),
            )
        };
        let (lines, more, now_ms, known_since_ms, usable) = match self.records.clone() {
            Records::Asking => {
                let asking = said(
                    "sessions-records-asking",
                    t!("sessions.records_asking").into_owned(),
                );
                return self.push(blocks, asking);
            }
            Records::Refused(reason) => {
                let words = t!("sessions.records_refused", reason = as_data(&reason)).into_owned();
                return self.push(blocks, said("sessions-records-refused", words));
            }
            Records::Answered {
                lines,
                more,
                now_ms,
                usable,
                known_since_ms,
                unsealed,
            } => {
                // First, and in the colour of text: nothing is being
                // recorded, and what follows from that.
                if !usable {
                    let unusable = block().mt(m(PAD_SMALL)).child(
                        page::note(t!("sessions.records_unusable").into_owned())
                            .max_w(m(READING_WIDTH))
                            .text_color(rgb(TEXT))
                            .debug_selector(|| "sessions-records-unusable".into()),
                    );
                    self.push(blocks, unusable);
                } else if unsealed {
                    let words = said(
                        "sessions-records-unsealed",
                        t!("sessions.records_unsealed").into_owned(),
                    );
                    self.push(blocks, words);
                }
                (lines, more, now_ms, known_since_ms, usable)
            }
        };
        // Where the entries cannot be read, "no record" would be a claim
        // about what nobody could look at.
        if lines.is_empty() && usable {
            let none = said(
                "sessions-records-none",
                t!("sessions.records_none").into_owned(),
            );
            self.push(blocks, none);
        }
        for (place, line) in lines.iter().enumerate() {
            let entry = Self::record_line(place, line, now_ms);
            self.push(blocks, entry);
        }
        if more {
            let older = said(
                "sessions-records-more",
                t!("sessions.records_more").into_owned(),
            );
            self.push(blocks, older);
        }
        if let Some(since) = known_since_ms {
            let since = changed_text(since, now_ms);
            let whole = t!("sessions.records_since", since = since).into_owned();
            self.push(blocks, said("sessions-records-since", whole));
        }
        let what = said(
            "sessions-records-what",
            t!("sessions.records_what").into_owned(),
        );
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
            None if line.open => t!("sessions.record_runs", since = since),
            // No end was written down, and the pane is not there any more.
            None => t!("sessions.record_end_unknown", since = since),
        };
        let first = div().w_full().flex().gap(m(PAD)).child(pane).child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(format!("{machine}  {when}")),
        );
        let how = how_text(line.by, line.ended);
        block()
            .debug_selector(move || format!("sessions-record-{place}"))
            .mt(m(PAD_SMALL))
            .child(first)
            .child(
                div()
                    .debug_selector(move || format!("sessions-record-how-{place}"))
                    .w_full()
                    .min_w_0()
                    .truncate()
                    .pl(m(PANE_COLUMN + PAD))
                    .text_color(rgb(TEXT_FAINT))
                    .child(how),
            )
    }
}

/// How the isolation of a pane began and, where that is known, how it
/// ended, in Mimir's words. The one place that reads these two fields of a
/// record.
fn how_text(by: IsolatedBy, ended: Option<IsolationEnd>) -> String {
    let began = match by {
        IsolatedBy::User => t!("sessions.record_by_user"),
        IsolatedBy::Began => t!("sessions.record_by_began"),
        IsolatedBy::Unproven => t!("sessions.record_by_unproven"),
    };
    let ended = ended.map(|ended| match ended {
        IsolationEnd::Lifted => t!("sessions.record_ended_lifted"),
        IsolationEnd::PaneGone => t!("sessions.record_ended_gone"),
    });
    match ended {
        Some(ended) => format!("{began}; {ended}"),
        None => began.into_owned(),
    }
}
