//! The words for a settings file others can change (`docs/SPEC.md`, "Nur
//! dort, wo niemand sonst schreibt"; review of the patch, S4): which place
//! and which reason, in both languages.

use mimir_proto::{OpenPart, OpenPlace, OpenWhy};
use mimir_ui::open_place;

const PARTS: [&str; 6] = [
    "hooks.open_part_file",
    "hooks.open_part_directory",
    "hooks.open_part_above",
    "hooks.host_open_part_file",
    "hooks.host_open_part_directory",
    "hooks.host_open_part_above",
];

const REASONS: [&str; 5] = [
    "hooks.open_why_everybody",
    "hooks.open_why_group",
    "hooks.open_why_access_list",
    "hooks.open_why_owner",
    "hooks.open_why_not_read",
];

/// Fails where a place or a reason has no words of its own in a language:
/// the key itself would stand in the window.
#[test]
fn every_place_and_every_reason_has_words_in_both_languages() {
    for locale in ["en", "de"] {
        let mut seen = Vec::new();
        for key in PARTS.into_iter().chain(REASONS) {
            let words = mimir_ui::text(key, locale);
            assert!(!words.contains("hooks."), "{locale}: {key}");
            assert!(!seen.contains(&words), "{locale}: {key}");
            seen.push(words);
        }
    }
}

/// The rule locks out hosts where nothing is wrong (a directory service, a
/// umask of 002). The words for it say that Mimir cannot prove it, never
/// that somebody else is in the group, and name what brings the bit back.
///
/// Fails where the text for the group loses the `chmod g-w` or the umask,
/// or where the general refusal no longer says that the directory needs it
/// as well.
#[test]
fn a_group_nobody_can_prove_is_worded_as_not_proved_with_the_way_out() {
    for (locale, not_proved) in [("en", "cannot prove"), ("de", "nicht beweisen")] {
        let group = mimir_ui::text("hooks.open_why_group", locale);
        assert!(group.contains(not_proved), "{group}");
        for named in ["chmod g-w", "umask", "002", "022", "Claude Code"] {
            assert!(group.contains(named), "{locale}: {named}: {group}");
        }
        let refusal = mimir_ui::text("refusal.host_settings_open", locale);
        assert!(refusal.contains(not_proved), "{refusal}");
        for named in [
            "chmod g-w ~ ~/.claude ~/.claude/settings.json",
            "umask 022",
            "setfacl -b",
        ] {
            assert!(refusal.contains(named), "{locale}: {named}: {refusal}");
        }
    }
}

/// Fails where the state of a file names neither the place nor the reason
/// (`open_place::state`), on this machine or on a host.
#[test]
fn the_state_of_an_open_file_names_the_place_and_the_reason() {
    for part in OpenPart::ALL {
        for why in OpenWhy::ALL {
            let place = OpenPlace { part, why };
            for on_host in [false, true] {
                let state = open_place::state(place, on_host);
                assert!(state.contains(&open_place::part(place, on_host)), "{state}");
                assert!(state.contains(&open_place::why(place)), "{state}");
                assert!(!state.contains("%{"), "{state}");
            }
            let error = open_place::save_error(place);
            assert!(error.contains(&open_place::part(place, false)), "{error}");
            assert!(error.contains(&open_place::why(place)), "{error}");
        }
    }
}
