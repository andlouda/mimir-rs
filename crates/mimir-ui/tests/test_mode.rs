//! The test mode as a whole (`docs/SPEC.md`, "Testmodus"): its mark, and
//! that the scripts look for it. Compiled only with the feature
//! `test-mode`; `ci/check.sh` runs it with it.
#![cfg(feature = "test-mode")]

use std::path::Path;

use mimir_ui::test_mode::MARK;

fn script(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(name);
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
    for name in [
        "ci/build-release.sh",
        "ci/build-preview.sh",
        "ci/keep-test-program.sh",
        "ci/check.sh",
        "probe/headless.sh",
    ] {
        let text = script(name);
        assert!(
            text.contains(&format!("TEST_MODE_MARK='{MARK}'")),
            "{name} does not name the mark {MARK}"
        );
    }
    let release = script("ci/build-release.sh");
    assert!(
        release.contains(r#"found_in -a -q -F -e "$TEST_MODE_MARK" -- "$release/mimir""#),
        "ci/build-release.sh does not look into the program it built"
    );
}

/// Finding L1 of the review of the fixes of 25 December 2026: a program that
/// fails while it writes the list a loop reads leaves a shorter list, and the
/// loop ends as if it were whole.
///
/// Fails if a loop over licence files reads from such a program again, or if
/// the check asks `grep` without `found_in` whether it was partial.
#[test]
fn no_list_of_licences_is_read_from_a_program_that_may_fail_unseen() {
    assert!(!script("ci/third-party.sh").contains("done < <("));
    assert!(!script("ci/check.sh").contains("if grep -qv"));
}

/// Finding NT-M6 of the review of 25 December 2026: after a check,
/// `target/debug/mimir` is the program with the test interface, and the
/// program the owner starts used to be a copy of that very file made by
/// hand. The preview is built by a script that looks for the mark and
/// refuses; the tests of the whole program take theirs from a place of its
/// own.
///
/// Fails if `ci/build-preview.sh` stops looking for the mark or names a
/// feature, if the check stops keeping the test program apart, or if an
/// e2e script takes `target/debug/mimir` again.
#[test]
fn the_preview_is_built_without_test_mode_and_the_test_program_has_its_own_place() {
    let preview = script("ci/build-preview.sh");
    assert!(
        preview.contains(r#"if found_in -a -q -F -e "$TEST_MODE_MARK" -- "$built/mimir"; then"#),
        "ci/build-preview.sh does not look into the program it built"
    );
    assert!(
        !preview.contains("--features"),
        "the preview is built with the default features, which ship"
    );
    // The mark is looked for before anything is put into target/preview.
    let looked = preview.find("found_in -a -q -F").unwrap();
    let put = preview.find(r#"mv -f -- "$preview/$program.new""#).unwrap();
    assert!(looked < put);

    assert!(script("ci/check.sh").contains(". ci/keep-test-program.sh"));
    assert!(script("ci/keep-test-program.sh").contains("target/test-mode/$kept"));
    for name in [
        "agent-panel",
        "instances",
        "latency",
        "run",
        "sidebar-folders",
        "ssh-accept",
        "ssh-hooks",
        "window-place",
    ] {
        let text = script(&format!("e2e/{name}.sh"));
        assert!(
            text.contains(r#"MIMIR="${MIMIR:-$REPO/target/test-mode/mimir}""#),
            "e2e/{name}.sh"
        );
        assert!(!text.contains("target/debug/mimir"), "e2e/{name}.sh");
        assert!(
            text.contains(r#"require_test_mode "$MIMIR""#),
            "e2e/{name}.sh"
        );
    }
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

/// Finding M9 of the review of 25 December 2026: the answers that list the
/// panes, and what was last decided for their agents, named isolated ones.
///
/// Fails without the arms for `Response::Panes` and `Response::Checks` in
/// `without_isolated`.
#[test]
fn no_list_of_the_core_names_an_isolated_pane() {
    use mimir_proto::{PaneId, Response};
    let isolated = |pane: PaneId| pane.0 == 2;
    let mut panes = Response::Panes {
        panes: vec![PaneId(1), PaneId(2), PaneId(3)],
    };
    mimir_ui::test_mode::without_isolated(&mut panes, isolated);
    let left = Response::Panes {
        panes: vec![PaneId(1), PaneId(3)],
    };
    assert_eq!(panes, left);

    let checks = |pane: u64| serde_json::json!({"pane": pane, "denied": 1, "asked": 0});
    let listed = |panes: Vec<serde_json::Value>| Response::Checks {
        hosts: Vec::new(),
        panes: panes
            .into_iter()
            .map(|checks| serde_json::from_value(checks).expect("checks of a pane"))
            .collect(),
    };
    let mut told = listed(vec![checks(1), checks(2)]);
    mimir_ui::test_mode::without_isolated(&mut told, isolated);
    assert_eq!(told, listed(vec![checks(1)]));
}
