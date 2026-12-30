//! Why a yes of the user's came to nothing, in words (`docs/SPEC.md`, "Jede
//! Ursache hat ihre eigene Meldung und eine Zeile im Protokoll"): one sentence
//! for each reason, with what the user can do about it. Every place that says
//! it says the same: the notice at the bottom, a pane that stays isolated, a
//! settings preset, and the line on the page "Log".

use mimir_core::access::{LevelsWait, Void, VoidReason};
use mimir_core::audit::VoidDetails;
use mimir_core::sets::{MAX_PANE_SETS, MAX_RULES};
use mimir_proto::control::Level;
use rust_i18n::t;

use crate::ai_page::as_data;

/// The reason alone.
pub fn why_text(void: &Void) -> String {
    let place = void.place.as_ref().map(|place| place.display().to_string());
    let error = void.trouble.map(|trouble| trouble.text());
    reason_text(void.reason, place, error)
}

/// What the window says at the bottom about a yes that came to nothing.
pub fn yes_void(void: &Void) -> String {
    t!("notice.yes_void", why = why_text(void)).into_owned()
}

/// The same about an answer to the question of a client that said more than
/// "once" and was no more than that.
pub fn once_only(void: &Void) -> String {
    t!("notice.once_only", why = why_text(void)).into_owned()
}

/// The same about the isolation of a pane that did not end.
pub fn lift_void(pane: u64, void: &Void) -> String {
    t!("notice.lift_void", pane = pane, why = why_text(void)).into_owned()
}

/// The same about a settings preset of which nothing opened.
pub fn preset_void(void: &Void) -> String {
    t!("preset.void", why = why_text(void)).into_owned()
}

/// What the page "AI" says beside the switches of levels no yes can switch on
/// right now.
pub fn levels_wait(wait: LevelsWait) -> String {
    let names: Vec<String> = Level::ALL
        .into_iter()
        .filter(|level| wait.levels.allows(*level))
        .map(|level| level.number().to_string())
        .collect();
    t!(
        "ai.levels_wait",
        levels = names.join(", "),
        why = why_text(&wait.why.into())
    )
    .into_owned()
}

/// What the window says to a click on one of them, in the place of the question.
pub fn level_waits(level: Level, why: VoidReason) -> String {
    t!(
        "notice.level_waits",
        level = level.number(),
        why = why_text(&why.into())
    )
    .into_owned()
}

/// What the page "Log" says of its line: the same sentence, and the error and
/// the numbers as the log has them. The directory was read from a file: data.
pub(crate) fn line_text(details: &VoidDetails) -> String {
    let place = details.place.as_deref().map(as_data);
    let kind = details.kind.as_deref().map(as_data);
    let reason = details.reason().unwrap_or(VoidReason::Unknown);
    let mut said = vec![reason_text(reason, place, kind.clone())];
    match (kind, details.os_error) {
        (Some(kind), Some(number)) => {
            said.push(t!("audit.void_error", kind = kind, number = number).into_owned());
        }
        (Some(kind), None) => {
            said.push(t!("audit.void_error_kind", kind = kind).into_owned());
        }
        (None, _) => {}
    }
    if let (Some(expected), Some(found)) = (details.expected, details.found) {
        said.push(t!("audit.void_counts", expected = expected, found = found).into_owned());
    }
    said.join(" ")
}

/// No reason is left out here: one that comes to the core does not build until
/// it has a sentence.
fn reason_text(reason: VoidReason, place: Option<String>, error: Option<String>) -> String {
    let place = place.unwrap_or_else(|| t!("void.no_place_known").into_owned());
    let error = error.unwrap_or_else(|| t!("void.no_error").into_owned());
    match reason {
        VoidReason::QuestionUnknown => t!("void.question_unknown"),
        VoidReason::QuestionGone => t!("void.question_gone"),
        VoidReason::QuestionTooOld => t!("void.question_too_old"),
        VoidReason::TooEarly => t!("void.too_early"),
        VoidReason::NotConfirmed => t!("void.not_confirmed"),
        VoidReason::ConfirmedTooLongAgo => t!("void.confirmed_too_long_ago"),
        VoidReason::LogHeld => t!("void.log_held", place = place),
        VoidReason::LogUnwritable => t!("void.log_unwritable", place = place, error = error),
        VoidReason::LogRefused => t!("void.log_refused"),
        VoidReason::TakenHere => t!("void.taken_here"),
        VoidReason::TakenElsewhere => t!("void.taken_elsewhere"),
        VoidReason::TakenInRegister => t!("void.taken_in_register"),
        VoidReason::ClientsTaken => t!("void.clients_taken"),
        VoidReason::DataLock => t!("void.data_lock", place = place),
        VoidReason::NoLock => t!("void.no_lock", place = place, error = error),
        VoidReason::MarksLock => t!("void.marks_lock", place = place),
        VoidReason::MarksUnwritable => t!("void.marks_unwritable", place = place, error = error),
        VoidReason::MarksChange => t!("void.marks_change", place = place),
        VoidReason::VaultLocked => t!("void.vault_locked"),
        VoidReason::VaultGone => t!("void.vault_gone"),
        VoidReason::SealsUnreadable => t!("void.seals_unreadable"),
        VoidReason::RegisterUnreadable => t!("void.register_unreadable"),
        VoidReason::RegisterNotWritten => t!("void.register_not_written"),
        VoidReason::SealNotMade => t!("void.seal_not_made"),
        VoidReason::EntryNotWritten => t!("void.entry_not_written", place = place, error = error),
        VoidReason::DraftGone => t!("void.draft_gone"),
        VoidReason::Changed => t!("void.changed"),
        VoidReason::PaneNotOpen => t!("void.pane_not_open"),
        VoidReason::HostNotFree => t!("void.host_not_free"),
        VoidReason::SetsFull => t!("void.sets_full", count = MAX_PANE_SETS),
        VoidReason::SetFull => t!("void.set_full", count = MAX_RULES),
        VoidReason::NoPlace => t!("void.no_place"),
        VoidReason::Unknown => t!("void.unknown"),
    }
    .into_owned()
}
