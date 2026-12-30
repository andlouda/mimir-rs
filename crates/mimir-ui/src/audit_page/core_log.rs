//! What the page "Log" says about Mimir's own log
//! (`mimir_core::security_log`): the words for the actions on the vault, and
//! how many lines could not be written.

use gpui::{div, prelude::*, rgb, Div};
use rust_i18n::t;

use super::AuditPage;
use crate::theme::TEXT;

/// The text for a word of the core's own log about the vault or about the log
/// itself (`mimir_core::vault_changes`); `None` for any other word.
pub(super) fn key_of(word: &str) -> Option<&'static str> {
    Some(match word {
        "vault_set_up" => "audit.tool_vault_set_up",
        "vault_opened_master" => "audit.tool_vault_opened_master",
        "vault_opened_key" => "audit.tool_vault_opened_key",
        "vault_key_wrong" => "audit.tool_vault_key_wrong",
        "vault_locked_asked" => "audit.tool_vault_locked_asked",
        "vault_key_added" => "audit.tool_vault_key_added",
        "vault_way_removed" => "audit.tool_vault_way_removed",
        "vault_master_changed" => "audit.tool_vault_master_changed",
        "vault_key_added_by_key" => "audit.tool_vault_key_added_by_key",
        "vault_master_changed_by_key" => "audit.tool_vault_master_changed_by_key",
        "vault_master_set_by_key" => "audit.tool_vault_master_set_by_key",
        "vault_ways_kept_only" => "audit.tool_vault_ways_kept_only",
        "vault_taken_over" => "audit.tool_vault_taken_over",
        "vault_deleted" => "audit.tool_vault_deleted",
        "vault_secret_stored" => "audit.tool_vault_secret_stored",
        "vault_secret_forgotten" => "audit.tool_vault_secret_forgotten",
        mimir_core::audit::CORE_LINES_LOST => "audit.tool_core_lines_lost",
        mimir_core::audit::RECORD_NEVER_KEPT => "audit.tool_record_never_kept",
        _ => return None,
    })
}

/// Lines of Mimir's own log that are not on disk, as sentences: those that
/// wait and those that are lost. Nothing while there are none.
pub fn unwritten_text(waiting: u64, lost: u64) -> Option<String> {
    let mut said = Vec::new();
    if waiting > 0 {
        said.push(t!("audit.core_waiting", count = waiting).into_owned());
    }
    if lost > 0 {
        said.push(t!("audit.core_lost", count = lost).into_owned());
    }
    (!said.is_empty()).then(|| said.join(" "))
}

impl AuditPage {
    /// Entries that are missing from the list because they could not be
    /// written. Like lines that could not be read, they are said with the
    /// count and as bright.
    pub(super) fn unwritten_line(&self) -> Option<Div> {
        let state = self.state();
        unwritten_text(state.core_waiting, state.core_lost).map(|text| {
            div()
                .debug_selector(|| "audit-core-unwritten".into())
                .text_color(rgb(TEXT))
                .child(text)
        })
    }
}
