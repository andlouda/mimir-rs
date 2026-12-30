//! Why a question of an AI client offers only "once", said with the question
//! and with what would change it (`docs/SPEC.md`, "Warum es nur Einmal
//! gibt"). The gate gives the reason (`mimir_core::access::OnlyOnce`); here
//! are its words.

use mimir_core::access::{Offer, OnceWhy, OnlyOnce};
use rust_i18n::t;

use crate::shortcuts;

/// The keys the list of the shortcuts has for this function, as they are
/// written for the user.
fn keys_for(label: &str) -> String {
    shortcuts::all()
        .iter()
        .find(|shortcut| shortcut.label == label)
        .map(|shortcut| shortcuts::display(shortcut.keys))
        .unwrap_or_default()
}

/// The sentences behind what a question asks: why it offers nothing that
/// lasts, and for a command that would run unasked in auto mode, that it
/// would.
pub fn words(once: &OnlyOnce) -> String {
    let mut said = match once.why {
        OnceWhy::Vault => t!("question.once_vault", keys = keys_for("keys.open_vault")),
        OnceWhy::Rest => t!("question.once_rest"),
        OnceWhy::Danger => t!("question.once_danger"),
        OnceWhy::NotSimple => t!("question.once_not_simple"),
        OnceWhy::EveryTime => t!("question.once_every_time"),
        OnceWhy::AutoList => t!("question.once_auto_list"),
    }
    .into_owned();
    if once.auto_mode_would {
        said.push(' ');
        said.push_str(&t!(
            "question.once_auto_mode",
            keys = keys_for("keys.toggle_auto_mode")
        ));
    }
    said
}

/// The sentence for a question that would offer "always" and does not,
/// because no rule can be kept while the vault is locked.
pub fn no_always(offer: Offer, rules_kept: bool) -> Option<String> {
    let would = matches!(offer, Offer::Tool | Offer::Host | Offer::Command);
    (would && !rules_kept)
        .then(|| t!("question.no_always", keys = keys_for("keys.open_vault")).into_owned())
}
