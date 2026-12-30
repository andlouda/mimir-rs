//! The record of the agents on the page "Hooks" ("Aufzeichnung der
//! Agenten" in docs/SPEC.md): for each SSH host and for this machine the
//! level (off, what was done, with prompts and answers), the warning and
//! the yes before prompts are recorded, and the way to the record. For a
//! host, reporting, checking and recording stand together in one row.
//!
//! The page decides nothing: the level of a host is its profile's, that of
//! this machine the core's. A choice goes to the owner as
//! [`HooksPageEvent::RecordLevelChosen`]; the page shows what the owner
//! hands back.

use gpui::{div, prelude::*, rgb, AnyElement, Context};
use mimir_core::claude_hooks::{self, Change, RecordingGap, Which};
use mimir_proto::{CheckState, RecordLevel};
use rust_i18n::t;

use super::host::{HooksTag, HostView};
use super::{
    control, marked, prose_row, value_row, HooksPage, HooksPageEvent, Outcome, Stop, TabStops,
    MISSING_MARK, ON_MARK,
};
use crate::page::Tone;
use crate::theme::{m, PAD, PAD_SMALL, TEXT};

/// The selector of a control of the record: of a host by its place, or of
/// this machine.
fn name(place: Option<usize>, part: &str) -> String {
    match place {
        Some(index) => format!("hooks-host-{index}-record-{part}"),
        None => format!("hooks-record-local-{part}"),
    }
}

/// The level in a word of the selector.
fn level_part(level: RecordLevel) -> &'static str {
    match level {
        RecordLevel::Off => "off",
        RecordLevel::Actions => "actions",
        RecordLevel::Prompts => "prompts",
    }
}

/// The level in the words of the page.
pub fn record_level_text(level: RecordLevel) -> String {
    match level {
        RecordLevel::Off => t!("hooks.record_off").into_owned(),
        RecordLevel::Actions => t!("hooks.record_actions").into_owned(),
        RecordLevel::Prompts => t!("hooks.record_prompts").into_owned(),
    }
}

/// The tag of a host as the page has it: from what the core read where it
/// answered about the host, from the file the window read only where it
/// said nothing (finding HT-M1 of the review of 25 December 2026).
fn host_tag(host: &HostView) -> HooksTag {
    match &host.checking {
        Some(checking) => HooksTag::of_standing(&host.hooks, &checking.standing),
        None => HooksTag::of_host(&host.hooks, host.file.as_ref()),
    }
}

/// Report, check and record of a host in one sentence of fixed words,
/// each part a name and its state. Reporting is said as the tag says it
/// ([`HooksTag::decide`]): on only where events can arrive.
pub fn three_switches_text(host: &HostView) -> String {
    let report = match host_tag(host) {
        HooksTag::On => t!("hooks.three_on").into_owned(),
        HooksTag::OnWithoutEvents => t!("hooks.three_no_events").into_owned(),
        HooksTag::Off => t!("hooks.three_off").into_owned(),
        HooksTag::NotKnown => t!("hooks.three_not_known").into_owned(),
    };
    let check = match host.checking.as_ref().map(|checking| checking.state) {
        Some(CheckState::On) => t!("hooks.three_on").into_owned(),
        Some(CheckState::Unreachable) => t!("hooks.three_unreachable").into_owned(),
        Some(CheckState::Off) => t!("hooks.three_off").into_owned(),
        // The core says nothing of a host nobody connected to in this run:
        // not known, which is not "off".
        None => t!("hooks.three_unknown").into_owned(),
    };
    let record = record_level_text(host.record);
    // Where the core read on the host that a part stands otherwise than
    // the profile says, the row says that and not the wish (finding H1 of
    // the audit of 25 December 2026).
    let standing = host.checking.as_ref().map(|checking| &checking.standing);
    let other = |part: fn(&mimir_proto::HostStanding) -> mimir_proto::PartStanding| {
        standing.and_then(|standing| super::standing::short_said(standing, part(standing)))
    };
    let report = other(|standing| standing.reporting).unwrap_or(report);
    let check = other(|standing| standing.checking).unwrap_or(check);
    let record = other(|standing| standing.recording).unwrap_or(record);
    t!(
        "hooks.three",
        report = report,
        check = check,
        record = record
    )
    .into_owned()
}

impl HooksPage {
    /// Where the warning before recording prompts stands, if it does: a
    /// host by its place, or `Some(None)` for this machine.
    pub fn record_pending(&self) -> Option<Option<usize>> {
        self.record_pending
    }

    /// Report, check and record of a host, in one row.
    pub(super) fn three_switches_row(
        &self,
        index: usize,
        host: &HostView,
        stops: &mut TabStops,
        blocks: &mut Vec<AnyElement>,
    ) {
        let selector = format!("hooks-host-{index}-three");
        let differs = host
            .checking
            .as_ref()
            .is_some_and(|checking| checking.standing.differs());
        let mark = if differs {
            super::FAILED_MARK
        } else if host_tag(host) == HooksTag::On {
            ON_MARK
        } else {
            MISSING_MARK
        };
        stops.push(
            blocks,
            false,
            value_row(
                t!("hooks.three_title").into_owned(),
                marked(mark, three_switches_text(host)).debug_selector(move || selector),
            )
            .mt(m(PAD_SMALL)),
        );
    }

    /// The level of the record of a host or of this machine as three
    /// controls, the chosen one filled; the warning with its yes and no
    /// where prompts were asked for; the way to the record.
    pub(super) fn record_blocks(
        &self,
        place: Option<usize>,
        level: RecordLevel,
        stops: &mut TabStops,
        blocks: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let selector = name(place, "level");
        let state = if level == RecordLevel::Off {
            marked(MISSING_MARK, record_level_text(level))
        } else {
            marked(ON_MARK, record_level_text(level))
        };
        stops.push(
            blocks,
            false,
            value_row(
                t!("hooks.record_title").into_owned(),
                state.debug_selector(move || selector),
            ),
        );
        // The three levels are one group, and only they are in it: the way
        // to the record is no fourth level and stands in a line of its own.
        let choices = name(place, "choices");
        let mut row = div()
            .debug_selector(move || choices)
            .mt(m(PAD_SMALL))
            .flex()
            .flex_wrap()
            .gap(m(PAD));
        for choice in [RecordLevel::Off, RecordLevel::Actions, RecordLevel::Prompts] {
            let tone = if choice == level {
                Tone::Primary
            } else {
                Tone::Plain
            };
            row = row.child(control(
                stops,
                Stop::RecordLevel(place, choice),
                name(place, level_part(choice)),
                record_level_text(choice),
                tone,
                cx,
            ));
        }
        stops.push(blocks, false, row);
        // Its words say that it opens a page; it stays next in the order of
        // Tab, under the group.
        let view = match place {
            Some(_) => t!("hooks.record_view").into_owned(),
            None => t!("hooks.record_view_local").into_owned(),
        };
        let open = control(
            stops,
            Stop::RecordView(place),
            name(place, "view"),
            view,
            Tone::Plain,
            cx,
        );
        stops.push(blocks, false, div().mt(m(PAD_SMALL)).flex().child(open));
        if self.record_pending == Some(place) {
            let warning = name(place, "warning");
            let question = div()
                .mt(m(PAD_SMALL))
                .flex()
                .flex_col()
                .gap(m(PAD_SMALL))
                .child(
                    prose_row(t!("hooks.record_warning").into_owned())
                        .text_color(rgb(TEXT))
                        .debug_selector(move || warning),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(m(PAD))
                        .child(control(
                            stops,
                            Stop::RecordCancel(place),
                            name(place, "cancel"),
                            t!("hooks.record_cancel").into_owned(),
                            Tone::Plain,
                            cx,
                        ))
                        .child(control(
                            stops,
                            Stop::RecordConfirm(place),
                            name(place, "confirm"),
                            t!("hooks.record_confirm").into_owned(),
                            Tone::Plain,
                            cx,
                        )),
                );
            stops.push(blocks, false, question);
        } else if level == RecordLevel::Prompts {
            let selector = name(place, "prompts-on");
            stops.push(
                blocks,
                false,
                prose_row(t!("hooks.record_prompts_on").into_owned())
                    .debug_selector(move || selector),
            );
        }
        if place.is_some() {
            let selector = name(place, "note");
            stops.push(
                blocks,
                false,
                prose_row(t!("hooks.record_host_note").into_owned())
                    .debug_selector(move || selector),
            );
        }
    }

    /// The profile of the host at this place, as it was painted; `None`
    /// for this machine. `Err` for a place that is gone.
    fn record_profile(&self, place: Option<usize>) -> Result<Option<String>, ()> {
        match place {
            None => Ok(None),
            Some(index) => self
                .shown_hosts
                .get(index)
                .map(|shown| Some(shown.profile.clone()))
                .ok_or(()),
        }
    }

    /// A control of the record was used.
    pub(super) fn record_pressed(&mut self, stop: Stop, cx: &mut Context<Self>) {
        match stop {
            Stop::RecordLevel(place, RecordLevel::Prompts) => {
                // Prompts only after the warning and its yes.
                let current = match place {
                    None => self.record_level,
                    Some(index) => self
                        .hosts
                        .get(index)
                        .map_or(RecordLevel::Actions, |host| host.record),
                };
                if current != RecordLevel::Prompts {
                    self.record_pending = Some(place);
                    cx.notify();
                }
            }
            Stop::RecordLevel(place, level) => {
                self.record_pending = None;
                if let Ok(profile) = self.record_profile(place) {
                    cx.emit(HooksPageEvent::RecordLevelChosen { profile, level });
                }
                cx.notify();
            }
            Stop::RecordConfirm(place) => {
                if self.record_pending != Some(place) {
                    return;
                }
                self.record_pending = None;
                if let Ok(profile) = self.record_profile(place) {
                    cx.emit(HooksPageEvent::RecordLevelChosen {
                        profile,
                        level: RecordLevel::Prompts,
                    });
                }
                cx.notify();
            }
            Stop::RecordCancel(_) => {
                self.record_pending = None;
                cx.notify();
            }
            Stop::RecordView(place) => {
                if let Ok(profile) = self.record_profile(place) {
                    cx.emit(HooksPageEvent::RecordRequested { profile });
                }
            }
            _ => {}
        }
    }

    /// How the recording entries of a file differ from the level that was
    /// chosen for this machine, as the file was read.
    pub fn record_gap(&self, which: Which) -> Option<RecordingGap> {
        let program = self.setup.hook_program.as_deref()?;
        let hooks = &self.file(which)?.loaded.hooks;
        claude_hooks::recording_gap(hooks, program, self.record_level)
    }

    /// Writes the recording entries of a file at the chosen level, and nothing
    /// else of it. The level reaches the hook in no other way.
    pub fn put_record_in_force(&mut self, which: Which, cx: &mut Context<Self>) {
        let Some(program) = self.setup.hook_program.clone() else {
            self.tell(which, Outcome::NoProgram, cx);
            return;
        };
        let Some(file) = self.file(which) else {
            return;
        };
        if file.dirty() {
            self.tell(which, Outcome::SaveFirst, cx);
            return;
        }
        let level = self.record_level;
        match claude_hooks::add_recording(&file.loaded.hooks, &program, level) {
            Ok(hooks) => self.write(which, &hooks, Change::RecommendedOn, cx),
            Err(error) => self.tell(which, Outcome::Edit(error), cx),
        }
    }

    /// Where the entries of a file send something else than the level says:
    /// that it is so, and the one action that sets it right.
    fn record_gap_blocks(
        &self,
        which: Which,
        stops: &mut TabStops,
        blocks: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let (Some(gap), Some(file)) = (self.record_gap(which), self.file(which)) else {
            return;
        };
        let tag = super::tag(which);
        let path = file.loaded.path.display().to_string();
        let level = record_level_text(self.record_level);
        let said = match gap {
            RecordingGap::SendsLess => t!("hooks.record_not_yet", level = level, file = path),
            RecordingGap::SendsMore => t!("hooks.record_sends_more", level = level, file = path),
        };
        stops.push(
            blocks,
            false,
            marked(super::FAILED_MARK, said.into_owned())
                .max_w(m(super::PROSE_WIDTH))
                .text_color(rgb(TEXT))
                .debug_selector(move || format!("hooks-record-local-gap-{tag}")),
        );
        // A file Mimir does not write says so in its own section.
        if !file.loaded.writable() {
            return;
        }
        let set_right = control(
            stops,
            Stop::RecordInForce(which),
            format!("hooks-record-local-in-force-{tag}"),
            t!("hooks.record_put_in_force").into_owned(),
            Tone::Primary,
            cx,
        );
        let row = div().mt(m(PAD_SMALL)).flex().child(set_right);
        stops.push(blocks, false, row);
    }

    /// The record of this machine: its level and the way to it, right
    /// under the program of the hook.
    pub(super) fn local_record_blocks(
        &self,
        stops: &mut TabStops,
        blocks: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        self.record_blocks(None, self.record_level, stops, blocks, cx);
        for which in [Which::Mimir, Which::User] {
            self.record_gap_blocks(which, stops, blocks, cx);
        }
        // The store says another level, in an entry without a seal that
        // can be read: it is not followed, and the user is told (finding
        // SF-3 of the audit of 25 December 2026). Choosing a level above
        // makes it the user's.
        if let Some(stored) = self.record_stored {
            let words = t!(
                "hooks.record_stored_not_followed",
                stored = record_level_text(stored),
                holds = record_level_text(self.record_level)
            );
            stops.push(
                blocks,
                false,
                prose_row(words.into_owned())
                    .text_color(rgb(TEXT))
                    .debug_selector(|| "hooks-record-local-stored".into()),
            );
        }
    }
}
