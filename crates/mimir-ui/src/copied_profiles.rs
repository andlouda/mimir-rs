//! What the window says after copying the profiles of the user's own Mimir
//! into this instance (`docs/SPEC.md`, "Instanzen"; decision of the owner
//! of 24 December 2026): the counts, what stayed behind of each original,
//! and which copies wait in the form to be adjusted. Names of profiles come
//! from files of another instance: data.

use mimir_proto::{CopyLeftBehind, CopyToAdjust};
use rust_i18n::t;

use crate::ai_page::as_data;

/// How many copies a notice names before it says how many more there are.
const NAMED: usize = 5;

/// How many profiles were copied, were here already, or are no profiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub added: u32,
    pub known: u32,
    pub skipped: u32,
}

/// What of an original did not travel, in words.
fn left_words(left: &CopyLeftBehind) -> String {
    let parts = [
        (left.mimir_key, t!("notice.copy_without_key")),
        (left.hooks, t!("notice.copy_without_hooks")),
        (left.sets, t!("notice.copy_without_sets")),
        (left.secret_source, t!("notice.copy_without_source")),
    ];
    let said: Vec<String> = parts
        .into_iter()
        .filter(|(left, _)| *left)
        .map(|(_, words)| words.into_owned())
        .collect();
    said.join(", ")
}

/// The whole notice.
pub fn said(counts: Counts, to_adjust: &[CopyToAdjust], left_behind: &[CopyLeftBehind]) -> String {
    let mut words = t!(
        "notice.profiles_copied",
        added = counts.added,
        known = counts.known,
        skipped = counts.skipped
    )
    .into_owned();
    if !left_behind.is_empty() {
        let named: Vec<String> = left_behind
            .iter()
            .take(NAMED)
            .map(|left| {
                t!(
                    "notice.copy_left_behind_one",
                    name = as_data(&left.name),
                    what = left_words(left)
                )
                .into_owned()
            })
            .collect();
        words.push(' ');
        words.push_str(&t!("notice.copy_left_behind", copies = named.join("; ")));
        let more = left_behind.len().saturating_sub(NAMED);
        if more > 0 {
            words.push(' ');
            words.push_str(&t!("notice.copy_more", more = more));
        }
    }
    if let Some(first) = to_adjust.first() {
        words.push(' ');
        words.push_str(&t!(
            "notice.copy_to_adjust",
            name = as_data(&first.profile.label()),
            more = to_adjust.len() - 1
        ));
    }
    words
}
