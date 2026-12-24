//! What changed in the file with the user's own shell settings, as the
//! question before a login shows it (`docs/SPEC.md`, "Eigene
//! Shell-Einstellungen"; decision of the owner of 24 December 2026).
//!
//! The lines are text of a file a program on this machine may have changed:
//! each is written as what is asked ([`as_asked`]), one line of the bar per
//! line of the file, behind a mark of Mimir's own, so that nothing in it
//! passes for a word of the question. What is not shown is said.

use gpui::{div, prelude::*, Div};
use mimir_proto::ssh::{ShellDiff, ShellDiffKind, ShellDiffLine, UnconfirmedWay};
use mimir_proto::ProfileRestriction;
use rust_i18n::t;

use crate::ai_page::as_asked;

/// One changed line as the bar writes it: the mark, the line as data, and
/// a sign of Mimir's own where more of it is not shown.
pub fn line_text(line: &ShellDiffLine) -> String {
    let mark = match line.kind {
        ShellDiffKind::Removed => "\u{2212}",
        ShellDiffKind::Added => "+",
    };
    let cut = if line.cut { " \u{2026}" } else { "" };
    format!("{mark} {}{cut}", as_asked(&line.text))
}

/// What the bar says under the lines: that some are not shown, or that
/// nothing changed line by line.
pub fn note(diff: &ShellDiff) -> Option<String> {
    if diff.is_empty() {
        Some(t!("unconfirmed_way.shell_diff_same_lines").into_owned())
    } else if diff.is_cut() {
        Some(t!("unconfirmed_way.shell_diff_cut", more = diff.more).into_owned())
    } else {
        None
    }
}

/// The part of the question about the way that shows the difference; where
/// the file changed and there is no text of then to compare with, that this
/// is so. `None` where the question is not about a changed file.
pub fn shown(way: &UnconfirmedWay) -> Option<Div> {
    way.shell_settings.as_ref()?;
    let Some(diff) = &way.shell_diff else {
        return (way.why == ProfileRestriction::ShellSettingsChanged).then(|| {
            div()
                .debug_selector(|| "way-shell-diff-none".into())
                .pl_2()
                .child(t!("unconfirmed_way.shell_diff_none").into_owned())
        });
    };
    let mut block = div()
        .debug_selector(|| "way-shell-diff".into())
        .pl_2()
        .flex()
        .flex_col()
        .child(t!("unconfirmed_way.shell_diff").into_owned());
    for (number, line) in diff.lines.iter().enumerate() {
        block = block.child(
            div()
                .debug_selector(move || format!("way-shell-diff-line-{number}"))
                .pl_2()
                .child(line_text(line)),
        );
    }
    if let Some(note) = note(diff) {
        block = block.child(
            div()
                .debug_selector(|| "way-shell-diff-note".into())
                .child(note),
        );
    }
    Some(block)
}
