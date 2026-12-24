//! The test mode as a whole (`docs/SPEC.md`, "Testmodus"): its mark, and
//! that the scripts look for it. Compiled only with the feature
//! `test-mode`; `ci/check.sh` runs it with it.
#![cfg(feature = "test-mode")]

use std::path::Path;

use mimir_ui::test_mode::MARK;

fn script(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// The release build refuses a program that holds the mark of the test
/// interface, and the check notices a mark that got lost. Both look for
/// the very bytes the program holds.
///
/// Fails if `MARK` in `src/test_mode.rs` is changed without the scripts, or
/// if a script stops looking.
#[test]
fn the_release_build_and_the_check_look_for_the_mark_of_the_program() {
    for name in ["ci/build-release.sh", "ci/check.sh", "probe/headless.sh"] {
        let text = script(name);
        assert!(
            text.contains(&format!("TEST_MODE_MARK='{MARK}'")),
            "{name} does not name the mark {MARK}"
        );
    }
    let release = script("ci/build-release.sh");
    assert!(
        release.contains(r#"grep -a -q -F -e "$TEST_MODE_MARK" -- "$release/mimir""#),
        "ci/build-release.sh does not look into the program it built"
    );
}

/// The mark is in no locale file: a text there is in every program, and
/// the release build would then refuse every program, or (were the search
/// loosened for it) none.
///
/// Fails if the mark is written into `locales/de.yml` or `locales/en.yml`.
#[test]
fn the_mark_is_in_no_text_of_the_interface() {
    for file in ["locales/de.yml", "locales/en.yml"] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains(MARK), "{file}");
    }
}

/// Test mode shows itself in the title of the window, in both languages,
/// with the title of the instance still whole in it (a test finds the
/// window of an instance by that).
///
/// Fails if `window.test_mode` loses its placeholder or its word.
#[test]
fn the_title_of_a_run_in_test_mode_says_so() {
    for (locale, word) in [("de", "Testmodus"), ("en", "test mode")] {
        let title = mimir_ui::text("window.test_mode", locale);
        assert!(title.starts_with("%{title}"), "{locale}: {title}");
        assert!(title.contains(word), "{locale}: {title}");
    }
}
