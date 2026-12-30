//! Why a yes came to nothing, in words (`mimir_ui::void_texts`; `docs/SPEC.md`,
//! "Jede Ursache hat ihre eigene Meldung und eine Zeile im Protokoll"): every
//! reason of the core has a sentence of its own in both languages.

use std::collections::BTreeMap;

use mimir_core::access::{Void, VoidReason, WINDOW};
use mimir_core::audit::{VoidDetails, USER, YES_VOID};
use mimir_ui::ai_page::{LogOutcome, LogRow};
use mimir_ui::audit_page::line_of;
use mimir_ui::void_texts::{lift_void, once_only, preset_void, why_text, yes_void};

const PLACE: &str = "/data/of/mimir";

/// One with everything a reason can carry.
fn void(reason: VoidReason) -> Void {
    let denied = std::io::Error::from_raw_os_error(13);
    Void {
        place: Some(PLACE.into()),
        trouble: Some((&denied).into()),
        counts: Some((3, 4)),
        ..reason.into()
    }
}

/// Fails if a reason has no text in one of the languages, or if two reasons
/// have the same: then one of them names a wrong cause.
#[test]
fn every_reason_has_a_text_of_its_own_in_both_languages() {
    for locale in ["de", "en"] {
        let mut said = BTreeMap::new();
        for reason in VoidReason::ALL {
            let key = format!("void.{}", reason.word());
            let text = mimir_ui::text(&key, locale);
            assert!(!text.is_empty() && !text.contains(&key), "{locale}: {key}");
            if let Some(other) = said.insert(text, reason) {
                panic!("{locale}: {reason:?} and {other:?} say the same");
            }
        }
    }
}

/// Fails if an arm of `reason_text` has the text of another reason, or leaves a
/// place, an error or a number out that its text names.
#[test]
fn the_window_says_the_text_of_the_reason_with_what_is_known() {
    for reason in VoidReason::ALL {
        let void = void(*reason);
        let said = why_text(&void);
        assert!(!said.contains("%{"), "{reason:?}: {said}");
        let error = void.trouble.expect("an error").text();
        let count = match reason {
            VoidReason::SetFull => mimir_core::sets::MAX_RULES,
            _ => mimir_core::sets::MAX_PANE_SETS,
        };
        let text = mimir_ui::text(&format!("void.{}", reason.word()), "en")
            .replace("%{place}", PLACE)
            .replace("%{error}", &error)
            .replace("%{count}", &count.to_string());
        assert_eq!(said, text, "{reason:?}");
        for whole in [
            yes_void(&void),
            lift_void(3, &void),
            preset_void(&void),
            once_only(&void),
        ] {
            assert!(whole.ends_with(&said), "{whole}");
        }
    }
    assert!(lift_void(3, &void(VoidReason::TakenHere)).contains('3'));
}

/// Fails if a reason without a place or an error is shown with a hole.
#[test]
fn what_is_not_known_is_said_so() {
    for reason in VoidReason::ALL {
        let said = why_text(&(*reason).into());
        assert!(!said.contains("%{") && !said.contains("()"), "{said}");
    }
    let said = why_text(&VoidReason::LogUnwritable.into());
    assert!(said.contains(&mimir_ui::text("void.no_error", "en")));
}

/// The report of the owner of 30 December 2026: the window said "confirm it once
/// more" where only opening the vault helps, or repairing something. Fails if
/// one of these texts leaves out the step that comes first.
#[test]
fn the_text_names_the_step_that_helps() {
    for (reason, german, english) in [
        (VoidReason::VaultLocked, "Seite „Tresor“", "page “Vault”"),
        (VoidReason::VaultGone, "Seite „KI“", "page “AI”"),
        (
            VoidReason::SealsUnreadable,
            "Siegel neu anlegen",
            "Make the seals anew",
        ),
        (
            VoidReason::RegisterUnreadable,
            "Siegel neu anlegen",
            "Make the seals anew",
        ),
        (VoidReason::LogUnwritable, "Seite „Protokoll“", "page “Log”"),
        (VoidReason::LogHeld, "zweites Mimir", "second Mimir"),
        (VoidReason::DataLock, "zweites Mimir", "second Mimir"),
        (VoidReason::NoPlace, "starte Mimir neu", "start Mimir anew"),
    ] {
        let key = format!("void.{}", reason.word());
        let said = mimir_ui::text(&key, "de");
        assert!(said.contains(german), "{said}");
        let said = mimir_ui::text(&key, "en");
        assert!(said.contains(english), "{said}");
    }
    // The line the last text sends the user to is called so on the page "Log".
    for locale in ["de", "en"] {
        let line = mimir_ui::text("audit.tool_yes_void", locale);
        let said = mimir_ui::text("void.unknown", locale);
        assert!(said.contains(&line), "{locale}: {said}");
    }
}

/// Fails if the page "Log" leaves out why, where, the error or the numbers.
#[test]
fn the_page_log_says_why_with_the_error() {
    let row = LogRow {
        time: 1,
        role: USER.to_owned(),
        client: WINDOW.to_owned(),
        tool: YES_VOID.to_owned(),
        level: None,
        pane: None,
        profile: None,
        key: None,
        size: None,
        address: None,
        allowed_by: None,
        named: false,
        host_key: None,
        way: None,
        void: Some(VoidDetails::of(&void(VoidReason::LogUnwritable))),
        keyring: None,
        count: None,
        outcome: LogOutcome::Done,
        local_port: None,
        remote_port: None,
    };
    let line = line_of(&row, None).tool;
    let word = mimir_ui::text("audit.tool_yes_void", "en");
    for part in [word.as_str(), PLACE, "permission_denied", "13", "3", "4"] {
        assert!(line.contains(part), "{part}: {line}");
    }
    assert!(!line.contains("%{"), "{line}");
}
