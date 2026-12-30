//! The messages the user closed in this run (`docs/SPEC.md`, "Jede Meldung
//! lässt sich schließen"), each in full and in order. The section is there
//! once one was closed, and ends with the run: no file holds it.

use gpui::{prelude::*, App, Div};
use rust_i18n::t;

use super::value_row;
use crate::theme::TEXT;
use crate::{closing, page, page_parts};

/// The rows of the section; none while nothing was closed.
pub(super) fn rows(cx: &App) -> Vec<Div> {
    let closed = closing::closed(cx);
    if closed.is_empty() {
        return Vec::new();
    }
    let mut rows = vec![
        page::section(t!("settings.closed_messages").into_owned())
            .debug_selector(|| "settings-closed".into()),
        // What closing did and did not do, before the list: as bright as
        // text that is read, as it was in the place of a value.
        page_parts::lead(t!("settings.closed_messages_note").into_owned()),
    ];
    rows.extend(closed.iter().enumerate().map(|(index, words)| {
        value_row((index + 1).to_string(), words.clone(), TEXT)
            .debug_selector(move || format!("settings-closed-{index}"))
    }));
    rows
}
