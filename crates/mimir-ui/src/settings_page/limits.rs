//! What Mimir cannot protect, said in the program itself (`docs/SPEC.md`,
//! "Bedrohungsmodell und Grenzen").
//!
//! Levels, isolation, questions and seals bound a client that has nothing
//! but the control socket. They do not bound a program that runs as the
//! user. This is the short form of what the specification says about it,
//! at the end of the settings page. Read only: fixed words, nothing of the
//! machine. What Mimir loads at its start has a section of its own there
//! ([`crate::started_with`]).

use gpui::{prelude::*, Div};
use rust_i18n::t;

use super::value_row;
use crate::theme::TEXT;
use crate::{page, page_parts};

/// The limits in the order of the page: the key of the name, the key of
/// the sentence, and the name of the row for tests.
const LIMITS: [(&str, &str, &str); 4] = [
    (
        "settings.limits_same_user",
        "settings.limits_same_user_value",
        "settings-limits-same-user",
    ),
    (
        "settings.limits_input",
        "settings.limits_input_value",
        "settings-limits-input",
    ),
    (
        "settings.limits_text",
        "settings.limits_text_value",
        "settings-limits-text",
    ),
    (
        "settings.limits_vault",
        "settings.limits_vault_value",
        "settings-limits-vault",
    ),
];

/// The rows of the section: its name, the one sentence the rest hangs on,
/// then each limit by name. None of it folds.
pub(super) fn rows() -> Vec<Div> {
    let mut rows = vec![
        page::section(t!("settings.limits").into_owned())
            .debug_selector(|| "settings-limits".into()),
        // The sentence the rest hangs on stands under the head, at the
        // edge of the page and as bright as text that is read.
        page_parts::lead(t!("settings.limits_intro").into_owned())
            .debug_selector(|| "settings-limits-intro".into()),
    ];
    for (name, value, selector) in LIMITS {
        rows.push(
            value_row(t!(name).into_owned(), t!(value).into_owned(), TEXT)
                .debug_selector(move || selector.into()),
        );
    }
    rows
}
