//! Why the core did not do something, in the language of the user
//! (finding R17 of the seventh review).
//!
//! The core says it twice: a code from a closed list ([`ErrorCode`]) and a
//! sentence in English for a log. A code that says all there is to say has
//! words of its own in both locale files and the sentence is not shown.
//! The general codes (`Invalid`, `Unavailable`, `Spawn`) say too little:
//! there the sentence of the core stands. Whoever gives such a sentence to
//! the user for good gives it a code instead.

use mimir_proto::ErrorCode;
use rust_i18n::t;

/// The key of the words for a code, if it has some. No arm for the rest:
/// a new code is decided here before the window compiles again.
pub fn key(code: ErrorCode) -> Option<&'static str> {
    Some(match code {
        ErrorCode::HostSettingsLink => "refusal.host_settings_link",
        ErrorCode::HostSettingsNotPlain => "refusal.host_settings_not_plain",
        ErrorCode::HostSettingsForeign => "refusal.host_settings_foreign",
        ErrorCode::HostSettingsOpen => "refusal.host_settings_open",
        ErrorCode::HostSettingsChanged => "refusal.host_settings_changed",
        ErrorCode::HostSettingsTools => "refusal.host_settings_tools",
        ErrorCode::HostSettingsNotWritten => "refusal.host_settings_not_written",
        ErrorCode::HostSettingsNotKnown => "refusal.host_settings_not_known",
        ErrorCode::HostNoSender => "refusal.host_no_sender",
        ErrorCode::HostNoChecker => "refusal.host_no_checker",
        ErrorCode::HostHomeUnusable => "refusal.host_home_unusable",
        ErrorCode::HostBarNotWhole => "refusal.host_bar_not_whole",
        ErrorCode::HandleOnDisk => "refusal.handle_on_disk",
        ErrorCode::LogNotWritten => "refusal.log_not_written",
        ErrorCode::UploadPathRefused => "refusal.upload_path_refused",
        ErrorCode::StoredSecretLeft => "refusal.stored_secret_left",
        ErrorCode::Busy => "refusal.busy",
        ErrorCode::Exited => "refusal.exited",
        ErrorCode::Stopped => "refusal.stopped",
        // Their sentence says which one, or the page words them itself
        // (`crate::vault_page`).
        ErrorCode::UnknownPane
        | ErrorCode::Spawn
        | ErrorCode::Invalid
        | ErrorCode::Unavailable
        | ErrorCode::Locked
        | ErrorCode::WrongSecret
        | ErrorCode::TooFewWays
        | ErrorCode::KeyAlreadyAWay
        | ErrorCode::KeysNotApart
        | ErrorCode::ProofOver
        | ErrorCode::KeysNeeded
        | ErrorCode::MasterNeeded
        | ErrorCode::Inconsistent
        | ErrorCode::TryLater
        | ErrorCode::VaultPlaceRefused
        | ErrorCode::NoHardLinks
        | ErrorCode::MemoryUnprotected => return None,
    })
}

/// The reason to show where the core did not save a profile: what stands behind
/// "The profile was not saved". What a profile is for and where it leads is kept
/// with a seal of the vault, so a locked vault is one of them.
pub fn profile_not_saved(code: ErrorCode, message: &str) -> String {
    match code {
        ErrorCode::Locked => t!("seal.profile_needs_vault").into_owned(),
        code => reason(code, message),
    }
}

/// The reason to show for an answer of the core.
pub fn reason(code: ErrorCode, message: &str) -> String {
    match key(code) {
        Some(key) => t!(key).into_owned(),
        None => message.to_owned(),
    }
}
