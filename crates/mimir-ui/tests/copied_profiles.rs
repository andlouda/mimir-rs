//! What the window says after copying profiles from the user's own Mimir
//! (`docs/SPEC.md`, "Instanzen"; decision of the owner of 24 December 2026).

use mimir_proto::ssh::SshProfile;
use mimir_proto::{CopyLeftBehind, CopyToAdjust};
use mimir_ui::copied_profiles::{said, Counts};

const COUNTS: Counts = Counts {
    added: 2,
    known: 1,
    skipped: 0,
};

fn left(name: &str) -> CopyLeftBehind {
    CopyLeftBehind {
        name: name.to_owned(),
        mimir_key: true,
        hooks: true,
        sets: false,
        secret_source: false,
    }
}

/// Fails where the notice gives only the counts although something of an
/// original stayed behind, or although a copy waits to be adjusted.
#[test]
fn the_notice_names_what_stayed_behind_and_what_waits_in_the_form() {
    let plain = said(COUNTS, &[], &[]);
    assert!(!plain.contains("%{"), "{plain}");
    let key = mimir_ui::text("notice.copy_without_key", "en");
    let hooks = mimir_ui::text("notice.copy_without_hooks", "en");
    let sets = mimir_ui::text("notice.copy_without_sets", "en");
    assert!(!plain.contains(&hooks));

    let with = said(COUNTS, &[], &[left("Build box")]);
    assert!(with.starts_with(&plain), "{with}");
    for named in ["Build box", key.as_str(), hooks.as_str()] {
        assert!(with.contains(named), "{named}: {with}");
    }
    assert!(!with.contains(&sets), "{with}");
    assert!(!with.contains("%{"), "{with}");

    // Many are not all named, and the rest is counted.
    let many: Vec<CopyLeftBehind> = (0..8)
        .map(|number| left(&format!("box-{number}")))
        .collect();
    let with_many = said(COUNTS, &[], &many);
    assert!(with_many.contains("box-4") && !with_many.contains("box-5"));
    assert!(with_many.contains(&mimir_ui::text("notice.copy_more", "en").replace("%{more}", "3")));

    let odd = CopyToAdjust {
        profile: Box::new(SshProfile {
            name: "Odd one".to_owned(),
            ..SshProfile::default()
        }),
        problems: Vec::new(),
    };
    let waiting = said(COUNTS, &[odd.clone(), odd], &[]);
    assert!(waiting.contains("Odd one"), "{waiting}");
    assert!(!waiting.contains("%{"), "{waiting}");
}

/// A name from the files of another instance is data: nothing in it passes
/// for words of Mimir's.
#[test]
fn a_name_from_another_instance_is_written_as_data() {
    let hidden = "Build\u{1b}[2Jbox";
    let with = said(COUNTS, &[], &[left(hidden)]);
    assert!(!with.contains('\u{1b}'), "{with:?}");
}

#[test]
fn both_languages_have_the_words() {
    for key in [
        "notice.copy_left_behind",
        "notice.copy_left_behind_one",
        "notice.copy_without_key",
        "notice.copy_without_hooks",
        "notice.copy_without_sets",
        "notice.copy_without_source",
        "notice.copy_more",
        "notice.copy_to_adjust",
    ] {
        for locale in ["en", "de"] {
            assert!(
                !mimir_ui::text(key, locale).starts_with("notice."),
                "{locale}: {key}"
            );
        }
    }
}
