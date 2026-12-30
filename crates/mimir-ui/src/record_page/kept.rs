//! What the page "Verlauf" says about what the record keeps (finding M5 of
//! the audit of the hooks on hosts; "Aufzeichnung der Agenten" in
//! docs/SPEC.md): the budget of a pane for an hour, that a flood pushes
//! nothing out, and the honest sentence that the record of an SSH pane is
//! what the host chose to report. Above the entries, only when it
//! happened: how many lines were counted and not stored, and how many
//! entries were pushed out and when.
//!
//! The numbers are the core's, counted since Mimir started
//! (`mimir_proto::RecordStatus::limited`); the log of hooks holds every
//! pushing out for good (`record_dropped`). Nothing here is text from a
//! pane or a host.

use gpui::{prelude::*, rgb, AnyElement, Div, FontWeight};
use mimir_core::record::budget::{PANE_BYTES, PANE_HOUR_BYTES};
use mimir_proto::{RecordNeverKept, RecordStatus};
use rust_i18n::t;

use super::{block, note_block, said, RecordFor, RecordPage};
use crate::ai_page::{utc_day, utc_time};
use crate::page;
use crate::theme::{m, PAD, TEXT};

/// What the limits of the record did to what the page shows, since Mimir
/// started. Times are milliseconds since the Unix epoch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordKept {
    /// The most bytes of one pane that are kept of one hour, and of one
    /// pane in all.
    pub hour_bytes: u64,
    pub pane_bytes: u64,
    /// The numbers are of all panes together (the page of a host), not of
    /// the one pane of the page.
    pub all_panes: bool,
    /// Lines counted and not stored, and when the last one came.
    pub over_budget: u64,
    pub over_budget_at: Option<u64>,
    /// Entries pushed out by a size, and when the last ones went.
    pub pushed_out: u64,
    pub pushed_out_at: Option<u64>,
    /// Entries pushed out of sealed files whose pane cannot be told.
    pub pushed_out_unknown: u64,
    pub pushed_out_unknown_at: Option<u64>,
    /// Entries that could not be written, and when the last one came.
    pub unwritten: u64,
    pub unwritten_at: Option<u64>,
    /// What the limits did in earlier runs of Mimir, of all panes
    /// together: lines not stored, entries pushed out, and when last.
    pub earlier_over: u64,
    pub earlier_pushed: u64,
    pub earlier_unwritten: u64,
    pub earlier_at: Option<u64>,
    /// The file beside the record that keeps those numbers, if any.
    pub limits_file: Option<String>,
    /// Entries of earlier runs that waited for the vault and were never
    /// recorded.
    pub never_kept: Option<RecordNeverKept>,
}

impl Default for RecordKept {
    /// The limits of the core, and nothing counted.
    fn default() -> Self {
        Self {
            hour_bytes: PANE_HOUR_BYTES,
            pane_bytes: PANE_BYTES,
            all_panes: false,
            over_budget: 0,
            over_budget_at: None,
            pushed_out: 0,
            pushed_out_at: None,
            pushed_out_unknown: 0,
            pushed_out_unknown_at: None,
            unwritten: 0,
            unwritten_at: None,
            earlier_over: 0,
            earlier_pushed: 0,
            earlier_unwritten: 0,
            earlier_at: None,
            limits_file: None,
            never_kept: None,
        }
    }
}

/// The later of two moments, where there is one.
fn later(one: Option<u64>, other: Option<u64>) -> Option<u64> {
    one.max(other)
}

impl RecordKept {
    /// What the core's status says for the record the page shows: of its
    /// one pane, or of all panes together for the page of a host (the
    /// status does not say which pane is on which host). What cannot be
    /// told of a pane is said on every page.
    pub fn of(status: &RecordStatus, of: &RecordFor) -> Self {
        let mut kept = Self {
            all_panes: matches!(of, RecordFor::Host { .. }),
            ..Self::default()
        };
        if status.pane_hour_bytes > 0 {
            kept.hour_bytes = status.pane_hour_bytes;
        }
        if status.max_pane_bytes > 0 {
            kept.pane_bytes = status.max_pane_bytes;
        }
        if let Some(earlier) = &status.earlier {
            kept.earlier_over = earlier.over_budget;
            kept.earlier_pushed = earlier.pushed_out;
            kept.earlier_unwritten = earlier.unwritten;
            let stored = later(earlier.over_budget_at_ms, earlier.pushed_out_at_ms);
            kept.earlier_at = later(stored, earlier.unwritten_at_ms);
        }
        kept.limits_file.clone_from(&status.limits_file);
        // Which pane they were of nobody can tell: said on every page.
        kept.never_kept.clone_from(&status.never_kept);
        for limited in &status.limited {
            let Some(pane) = limited.pane else {
                let unknown = kept.pushed_out_unknown.saturating_add(limited.pushed_out);
                kept.pushed_out_unknown = unknown;
                kept.pushed_out_unknown_at =
                    later(kept.pushed_out_unknown_at, limited.pushed_out_at_ms);
                // Of a pane beyond those that are counted one by one: said
                // on every page rather than on none.
                kept.unwritten = kept.unwritten.saturating_add(limited.unwritten);
                kept.unwritten_at = later(kept.unwritten_at, limited.unwritten_at_ms);
                continue;
            };
            let shown = match of {
                RecordFor::Pane { pane: page, .. } => *page == pane,
                RecordFor::Host { .. } => true,
            };
            if shown {
                kept.over_budget = kept.over_budget.saturating_add(limited.over_budget);
                kept.over_budget_at = later(kept.over_budget_at, limited.over_budget_at_ms);
                kept.pushed_out = kept.pushed_out.saturating_add(limited.pushed_out);
                kept.pushed_out_at = later(kept.pushed_out_at, limited.pushed_out_at_ms);
                kept.unwritten = kept.unwritten.saturating_add(limited.unwritten);
                kept.unwritten_at = later(kept.unwritten_at, limited.unwritten_at_ms);
            }
        }
        kept
    }

    /// The note of the rail: the budget, what makes older entries go, and
    /// what the record of an SSH pane is.
    pub fn note_text(&self) -> String {
        let kib = self.hour_bytes / 1024;
        let mib = self.pane_bytes >> 20;
        let mut text = t!("record.kept", kib = kib, mib = mib).into_owned();
        // The file that keeps the numbers from run to run is named where
        // the user reads what is kept: no file that the program does not
        // show. A path is the user's own; shown as data.
        if let Some(file) = &self.limits_file {
            let file = crate::workspace::visible_text(file);
            text.push(' ');
            text.push_str(&t!("record.kept_file", file = file));
        }
        text
    }

    /// What happened, in the sentences of the page: each with whether it
    /// is a warning (entries went) or a count (lines were not stored).
    /// Empty while nothing happened.
    pub fn happened(&self) -> Vec<(KeptLine, String)> {
        let when = |at: Option<u64>| {
            let at = at.unwrap_or(0);
            (utc_day(at), utc_time(at))
        };
        let mut lines = Vec::new();
        if let Some(never_kept) = &self.never_kept {
            lines.push((KeptLine::NeverKept, never_kept_text(never_kept)));
        }
        if self.unwritten > 0 {
            let (day, time) = when(self.unwritten_at);
            let count = self.unwritten;
            let text = if self.all_panes {
                t!(
                    "record.kept_unwritten_all",
                    count = count,
                    day = day,
                    time = time
                )
            } else {
                t!(
                    "record.kept_unwritten",
                    count = count,
                    day = day,
                    time = time
                )
            };
            lines.push((KeptLine::Unwritten, text.into_owned()));
        }
        if self.pushed_out > 0 {
            let (day, time) = when(self.pushed_out_at);
            let count = self.pushed_out;
            let text = if self.all_panes {
                t!(
                    "record.kept_pushed_all",
                    count = count,
                    day = day,
                    time = time
                )
            } else {
                t!("record.kept_pushed", count = count, day = day, time = time)
            };
            lines.push((KeptLine::PushedOut, text.into_owned()));
        }
        if self.pushed_out_unknown > 0 {
            let (day, time) = when(self.pushed_out_unknown_at);
            let count = self.pushed_out_unknown;
            let text = t!(
                "record.kept_pushed_unknown",
                count = count,
                day = day,
                time = time
            );
            lines.push((KeptLine::PushedOutUnknown, text.into_owned()));
        }
        if self.over_budget > 0 {
            let (day, time) = when(self.over_budget_at);
            let count = self.over_budget;
            let text = if self.all_panes {
                t!(
                    "record.kept_over_all",
                    count = count,
                    day = day,
                    time = time
                )
            } else {
                t!("record.kept_over", count = count, day = day, time = time)
            };
            lines.push((KeptLine::OverBudget, text.into_owned()));
        }
        if self.earlier_over > 0 || self.earlier_pushed > 0 || self.earlier_unwritten > 0 {
            let (day, time) = when(self.earlier_at);
            let text = t!(
                "record.kept_earlier",
                over = self.earlier_over,
                pushed = self.earlier_pushed,
                unwritten = self.earlier_unwritten,
                day = day,
                time = time
            );
            lines.push((KeptLine::Earlier, text.into_owned()));
        }
        lines
    }
}

/// What an earlier run never recorded: how many and since when as far as its
/// note said it, and that more may be missing where a note did not read.
fn never_kept_text(never_kept: &RecordNeverKept) -> String {
    let known = never_kept.since_ms.filter(|_| never_kept.entries > 0);
    let Some(since) = known else {
        return t!("record.never_kept_unknown").into_owned();
    };
    let mut text = t!(
        "record.never_kept",
        count = never_kept.entries,
        day = utc_day(since),
        time = utc_time(since)
    )
    .into_owned();
    if never_kept.unread {
        text.push(' ');
        text.push_str(&t!("record.never_kept_unknown"));
    }
    text
}

/// A sentence of [`RecordKept::happened`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeptLine {
    /// Entries of an earlier run were never recorded.
    NeverKept,
    /// Entries could not be written.
    Unwritten,
    /// Entries of the panes of the page were pushed out.
    PushedOut,
    /// Entries were pushed out of files whose pane cannot be told.
    PushedOutUnknown,
    /// Lines were counted and not stored.
    OverBudget,
    /// What the limits did in earlier runs, of all panes together.
    Earlier,
}

impl KeptLine {
    /// Whether entries went (said in bold), not only lines uncounted.
    fn is_a_warning(self) -> bool {
        matches!(
            self,
            KeptLine::NeverKept
                | KeptLine::Unwritten
                | KeptLine::PushedOut
                | KeptLine::PushedOutUnknown
        )
    }

    /// The name the page gives the sentence.
    pub fn selector(self) -> &'static str {
        match self {
            KeptLine::NeverKept => "record-never-kept",
            KeptLine::Unwritten => "record-kept-unwritten",
            KeptLine::PushedOut => "record-kept-pushed",
            KeptLine::PushedOutUnknown => "record-kept-pushed-unknown",
            KeptLine::OverBudget => "record-kept-over",
            KeptLine::Earlier => "record-kept-earlier",
        }
    }
}

impl RecordPage {
    /// What the limits did, before the entries: entries that went stand
    /// out, lines that were not stored are said plainly.
    pub(super) fn kept_blocks(&mut self, blocks: &mut Vec<AnyElement>) {
        for (line, text) in self.state.kept.happened() {
            let selector = line.selector();
            let sentence = said(text)
                .text_color(rgb(TEXT))
                .when(line.is_a_warning(), |sentence| {
                    sentence.font_weight(FontWeight::BOLD)
                })
                .debug_selector(move || selector.into());
            self.push(blocks, block().mb(m(PAD)).child(sentence));
        }
    }

    /// The note of the rail about what is kept.
    pub(super) fn kept_note(&self) -> Div {
        note_block()
            .debug_selector(|| "record-kept".into())
            .child(page::note_title(t!("record.kept_title").into_owned()))
            .child(page::note(self.state.kept.note_text()))
    }
}
