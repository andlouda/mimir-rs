//! What the page "Sessions" is built from below its band: the machines to
//! choose from, the two lines of a session, the words that stand where the
//! sessions would, and the notes. The page itself (`super`) holds the
//! state, the keyboard and the order of the stops; these only build.

use gpui::{div, prelude::*, rgb, AnyElement, Context, Div, FontWeight, Stateful, Window};
use mimir_proto::{MarksUnknown, PastSession};
use rust_i18n::t;

use super::{
    changed_text, directory_text, line_text, prompt_text, Act, Asked, Empty, Listing, Machine,
    SessionsPage, Stop, PANE_COLUMN, PROSE_WIDTH, WHEN_COLUMN,
};
use crate::ai_page::as_data;
use crate::page::{self, Tone};
use crate::theme::{m, PAD, PAD_SMALL, TEXT, TEXT_FAINT};

impl SessionsPage {
    /// What a machine is called in the choice.
    pub(super) fn machine_name(machine: &Machine) -> String {
        match machine.profile {
            None => t!("sessions.this_machine").into_owned(),
            Some(_) => as_data(&machine.label),
        }
    }

    /// The machines to choose from, side by side; what does not fit goes to
    /// the next line, whole. The chosen one is filled.
    pub(super) fn machine_choice(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let mut choice = div()
            .debug_selector(|| "sessions-machines".into())
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(m(PAD_SMALL));
        for place in 0..self.machines.len() {
            let chosen = place == self.chosen;
            let name = Self::machine_name(&self.machines[place]);
            let selector = if chosen {
                format!("sessions-machine-chosen-{place}")
            } else {
                format!("sessions-machine-{place}")
            };
            let tone = if chosen { Tone::Primary } else { Tone::Plain };
            let button = self.button(
                (Stop::Machine(place), Act::Choose(place)),
                selector,
                name,
                tone,
                window,
                cx,
            );
            choice = choice.child(button.max_w_full().overflow_hidden());
        }
        choice
    }

    /// The names of the columns of the first line of a session.
    pub(super) fn column_heads() -> Div {
        block()
            .mt(m(PAD))
            .flex()
            .items_center()
            .gap(m(PAD))
            .child(page::cell(WHEN_COLUMN).child(page::column_head(
                t!("sessions.column_changed").into_owned(),
            )))
            .child(page::cell(PANE_COLUMN).child(page::column_head(
                t!("sessions.column_pane").into_owned(),
            )))
            .child(page::column_head(
                t!("sessions.column_directory").into_owned(),
            ))
    }

    /// One session: its line, and under it what was typed last.
    pub(super) fn session_block(
        &mut self,
        row: usize,
        session: &PastSession,
        now_ms: u64,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        // A session a pane shows is not resumed a second time: its action
        // says where it leads.
        let label = match session.pane {
            Some(_) => t!("sessions.go_to_pane").into_owned(),
            // A session that ran isolated comes back isolated, and the
            // action says so before it is chosen.
            None if self.opens_isolated(row) => t!("sessions.resume_isolated").into_owned(),
            None => t!("sessions.resume").into_owned(),
        };
        // The next step where the keyboard is.
        let tone = if self.has_keyboard(Stop::Row(row), window) {
            Tone::Primary
        } else {
            Tone::Plain
        };
        let held = self.has_keyboard(Stop::Row(row), window)
            || self.has_keyboard(Stop::Lift(row), window);
        let when = page::cell(WHEN_COLUMN)
            .debug_selector(move || format!("sessions-when-{row}"))
            .truncate()
            .child(changed_text(session.modified_ms, now_ms));
        let pane = page::cell(PANE_COLUMN)
            .debug_selector(move || format!("sessions-pane-{row}"))
            .truncate()
            .text_color(rgb(TEXT))
            .children(
                session
                    .pane
                    .map(|pane| t!("sessions.in_pane", pane = pane.0).into_owned()),
            );
        let directory = match directory_text(session) {
            Some(directory) => div()
                .text_color(rgb(TEXT))
                .font_weight(FontWeight::BOLD)
                .child(directory),
            None => div()
                .text_color(rgb(TEXT_FAINT))
                .child(t!("sessions.directory_unread").into_owned()),
        }
        .debug_selector(move || format!("sessions-directory-{row}"))
        .flex_1()
        .min_w_0()
        .truncate();
        // The mark of a session that ran in an isolated pane: a sign and
        // words, never colour alone. Lifting it is offered while no pane
        // shows the session.
        let mark = session.ran_isolated.then(|| {
            div()
                .debug_selector(move || format!("sessions-isolated-{row}"))
                .flex_none()
                .text_color(rgb(TEXT))
                .child(t!("sessions.ran_isolated").into_owned())
        });
        let lift = self.may_lift(row).then(|| {
            self.button(
                (Stop::Lift(row), Act::Lift(row)),
                format!("sessions-lift-{row}"),
                t!("sessions.lift").into_owned(),
                Tone::Plain,
                window,
                cx,
            )
        });
        // The order of building is the order of Tab: lifting stands before
        // resuming on the line, and is built before it.
        let resume = self.button(
            (Stop::Row(row), Act::Resume(row)),
            format!("sessions-resume-{row}"),
            label,
            tone,
            window,
            cx,
        );
        let first = div()
            .w_full()
            .flex()
            .items_center()
            .gap(m(PAD))
            .child(when)
            .child(pane)
            .child(directory)
            .children(mark)
            .children(lift)
            .child(resume);
        let prompt = match prompt_text(session) {
            Some(prompt) => div().child(prompt),
            None => div()
                .text_color(rgb(TEXT_FAINT))
                .child(t!("sessions.prompt_unread").into_owned()),
        }
        .debug_selector(move || format!("sessions-prompt-{row}"))
        .w_full()
        .min_w_0()
        .truncate()
        // Under the directory: the two columns before it hold nothing here.
        .pl(m(WHEN_COLUMN + PANE_COLUMN + 2. * PAD));
        let line = self.line_of(row, session, held);
        let question = self.question_of(row, window, cx);
        block()
            .debug_selector(move || format!("sessions-row-{row}"))
            .mt(m(PAD_SMALL))
            .flex()
            .flex_col()
            .child(first)
            .child(prompt)
            .children(line)
            .children(question)
    }

    /// The line that "Resume" will run, under a session no pane shows: as
    /// the core gave it, behind the sign of a prompt, cut at the edge, and
    /// whole (wrapped) while the row has the keyboard. Where the core gave
    /// none, the words that the directory is read at that moment.
    fn line_of(&self, row: usize, session: &PastSession, held: bool) -> Option<Div> {
        if session.pane.is_some() {
            return None;
        }
        let indent = m(WHEN_COLUMN + PANE_COLUMN + 2. * PAD);
        let line = match line_text(session) {
            Some(line) => {
                let shown = div()
                    .debug_selector(move || format!("sessions-line-{row}"))
                    .w_full()
                    .min_w_0()
                    .pl(indent)
                    .text_color(rgb(TEXT))
                    .child(format!("$ {line}"));
                if held {
                    shown
                } else {
                    shown.truncate()
                }
            }
            None => div()
                .debug_selector(move || format!("sessions-line-unread-{row}"))
                .w_full()
                .min_w_0()
                .pl(indent)
                .truncate()
                .text_color(rgb(TEXT_FAINT))
                .child(t!("sessions.line_unread").into_owned()),
        };
        Some(line)
    }

    /// What the page asks about this row, with its two answers: the no
    /// first, where the keyboard goes.
    fn question_of(&mut self, row: usize, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let words = match self.asked {
            Some(Asked::Resume(asked)) if asked == row => t!("sessions.ask_resume"),
            Some(Asked::Lift(asked)) if asked == row => t!("sessions.ask_lift"),
            _ => return None,
        };
        let yes_label = match self.asked {
            Some(Asked::Lift(_)) => t!("sessions.lift_yes"),
            _ => t!("sessions.resume_yes"),
        };
        let no = self.button(
            (Stop::No, Act::Cancel),
            "sessions-ask-no".into(),
            t!("sessions.ask_no").into_owned(),
            Tone::Primary,
            window,
            cx,
        );
        let yes = self.button(
            (Stop::Yes, Act::Confirm),
            "sessions-ask-yes".into(),
            yes_label.into_owned(),
            Tone::Plain,
            window,
            cx,
        );
        Some(
            div()
                .debug_selector(|| "sessions-ask".into())
                .w_full()
                .mt(m(PAD_SMALL))
                .pl(m(WHEN_COLUMN + PANE_COLUMN + 2. * PAD))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(m(PAD_SMALL))
                .child(
                    said(words.into_owned())
                        .text_color(rgb(TEXT))
                        .debug_selector(|| "sessions-ask-words".into()),
                )
                .child(no)
                .child(yes),
        )
    }

    /// What stands where the sessions would: that the core is asked, why it
    /// refused, or what is missing and how to get there.
    pub(super) fn word_blocks(&mut self, blocks: &mut Vec<AnyElement>) {
        let on_host = self.machine().profile.is_some();
        let (selector, words): (&'static str, Vec<String>) = match (&self.listing, self.empty()) {
            (Listing::Asking, _) => ("sessions-asking", vec![t!("sessions.asking").into_owned()]),
            (Listing::Refused(reason), _) => (
                "sessions-refused",
                vec![t!("sessions.refused", reason = as_data(reason)).into_owned()],
            ),
            (_, Some(Empty::NotConnected)) => (
                "sessions-not-connected",
                vec![
                    t!("sessions.not_connected").into_owned(),
                    t!("sessions.not_connected_way").into_owned(),
                ],
            ),
            (_, Some(Empty::NotReadable)) => (
                "sessions-not-readable",
                vec![
                    t!("sessions.not_readable").into_owned(),
                    if on_host {
                        t!("sessions.not_readable_host").into_owned()
                    } else {
                        t!("sessions.not_readable_here").into_owned()
                    },
                ],
            ),
            (_, Some(Empty::NoSessions)) => (
                "sessions-none",
                vec![
                    if on_host {
                        t!("sessions.none_host").into_owned()
                    } else {
                        t!("sessions.none_here").into_owned()
                    },
                    t!("sessions.none_way").into_owned(),
                ],
            ),
            (Listing::Answered { .. }, None) => return,
        };
        let mut words = words.into_iter();
        let first = said(words.next().unwrap_or_default())
            .text_color(rgb(TEXT))
            .debug_selector(move || selector.into());
        self.push(blocks, block().mt(m(PAD)).child(first));
        for more in words {
            self.push(blocks, block().mt(m(PAD_SMALL)).child(said(more)));
        }
    }

    pub(super) fn session_blocks(
        &mut self,
        blocks: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Listing::Answered { more, now_ms, .. } = &self.listing else {
            return;
        };
        let (more, now_ms) = (*more, *now_ms);
        let sessions = self.sessions().to_vec();
        if sessions.is_empty() {
            return;
        }
        if self.marks_unknown() {
            let unknown = said(self.marks_unknown_words())
                .text_color(rgb(TEXT))
                .debug_selector(|| "sessions-marks-unknown".into());
            self.push(blocks, block().mt(m(PAD)).child(unknown));
        }
        if let Some(reason) = self.lift_refused.clone() {
            let refused = said(t!("sessions.lift_refused", reason = as_data(&reason)).into_owned())
                .text_color(rgb(TEXT))
                .debug_selector(|| "sessions-lift-refused".into());
            self.push(blocks, block().mt(m(PAD)).child(refused));
        }
        self.push(blocks, Self::column_heads());
        for (row, session) in sessions.iter().enumerate() {
            // A session that runs stands once, in the section above.
            if !self.listed_below(session) {
                continue;
            }
            let entry = self.session_block(row, session, now_ms, window, cx);
            self.push(blocks, entry);
        }
        if more > 0 {
            let older = said(t!("sessions.more", count = more).into_owned())
                .debug_selector(|| "sessions-more".into());
            self.push(blocks, block().mt(m(PAD)).child(older));
        }
    }

    /// Why Mimir cannot say which sessions ran isolated, and the way on:
    /// each reason of the core has its own words. Without a reason (an
    /// older core, or one that does not say) the words name none.
    fn marks_unknown_words(&self) -> String {
        let why = match &self.listing {
            Listing::Answered { marks_why, .. } => *marks_why,
            _ => None,
        };
        match why {
            Some(MarksUnknown::NoVault) => t!("sessions.marks_no_vault"),
            Some(MarksUnknown::VaultLocked) => t!("sessions.marks_locked"),
            Some(MarksUnknown::NotTakenOver) => t!("sessions.marks_not_taken_over"),
            Some(MarksUnknown::Owed) => t!("sessions.marks_owed"),
            Some(MarksUnknown::Full) => t!("sessions.marks_full"),
            Some(MarksUnknown::Damaged) => t!("sessions.marks_damaged"),
            None => t!("sessions.marks_unknown"),
        }
        .into_owned()
    }

    /// The sentences that explain: what "Resume" does, where the list comes
    /// from, and what never happens.
    pub(super) fn notes(marks_unknown: bool) -> Vec<Div> {
        let mut notes = vec![
            page::note_title(t!("sessions.note_resume_title").into_owned()),
            page::note(t!("sessions.note_resume").into_owned()),
            page::note_title(t!("sessions.note_list_title").into_owned()),
            page::note(t!("sessions.note_list").into_owned()),
            page::note(t!("sessions.note_clean").into_owned()),
            page::note_title(t!("sessions.note_mark_title").into_owned()),
            page::note(t!("sessions.note_mark").into_owned()),
        ];
        if marks_unknown {
            notes.push(page::note(t!("sessions.note_marks_unknown").into_owned()));
        }
        notes
    }

    pub(super) fn rail(&self, notes: Vec<Div>) -> Stateful<Div> {
        // The rail carries its own id and scrolls on its own (`page::rail`).
        page::rail("sessions-rail")
            .debug_selector(|| "sessions-rail".into())
            .track_scroll(&self.rail_scroll)
            .children(notes)
    }
}

/// A part of the main part that lies directly in it: as wide as the main
/// part, with its content kept away from the edges, and never squeezed when
/// the list is taller than the window.
pub(in crate::sessions_page) fn block() -> Div {
    div().flex_none().w_full().px(m(PAD))
}

/// A sentence in the main part, no wider than can be read.
fn said(text: String) -> Div {
    page::note(text).max_w(m(PROSE_WIDTH))
}
