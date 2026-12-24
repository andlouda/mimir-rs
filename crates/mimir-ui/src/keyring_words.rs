//! Who answers as the system's keyring, in the words of the settings page
//! (`docs/SPEC.md`, "Der System-Schlüsselbund als zweite Quelle", "Wer
//! antwortet"; finding KR-M1).
//!
//! Every function takes the language, so that both are tested in one run.

use mimir_proto::{KeyringOwner, KeyringStanding};
use rust_i18n::t;

/// The line about the keyring that answers right now: which program it is,
/// and, for one Mimir does not use, that and why.
pub fn owner_text(owner: &KeyringOwner, locale: &str) -> String {
    let program = program_text(&owner.program, locale);
    match owner.standing {
        KeyringStanding::Outside => {
            t!(
                "settings.keyring_answers",
                program = program,
                locale = locale
            )
        }
        KeyringStanding::Pane => {
            t!(
                "settings.keyring_from_pane",
                program = program,
                locale = locale
            )
        }
        KeyringStanding::Unread => {
            t!(
                "settings.keyring_unread",
                program = program,
                locale = locale
            )
        }
    }
    .into_owned()
}

/// A path as it is; a name a process gives itself as that; nothing read as
/// that.
fn program_text(program: &str, locale: &str) -> String {
    if program.starts_with('/') {
        program.to_owned()
    } else if program.is_empty() || program == "?" {
        t!("settings.keyring_program_unknown", locale = locale).into_owned()
    } else {
        t!(
            "settings.keyring_program_by_name",
            name = program,
            locale = locale
        )
        .into_owned()
    }
}
