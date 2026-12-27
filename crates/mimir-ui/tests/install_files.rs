//! `mimir install-files` and the scripts around it: what the script asks
//! for, that everything it can hear has words, and the installer as a whole
//! on a made-up home.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use mimir_core::installed::{self, read_manifest};
use mimir_core::installer::Code;
use mimir_ui::install_files::{parse, text_key, Task};

fn words(text: &str) -> Result<Task, String> {
    parse(text.split_whitespace().map(str::to_owned))
}

/// Runs a test script of the installer with the program of this build.
fn passes(script_name: &str, manifest_to: Option<&Path>) {
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../ci")
        .join(script_name);
    let mut command = Command::new("bash");
    command
        .arg(&script)
        .env("MIMIR_TEST_PROGRAM", env!("CARGO_BIN_EXE_mimir"))
        .stdin(Stdio::null());
    if let Some(path) = manifest_to {
        command.env("MIMIR_TEST_MANIFEST_TO", path);
    }
    let output = command.output().expect("bash runs");
    let said = String::from_utf8_lossy(&output.stdout);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{said}\n{errors}");
    // A part the script left out because a program is missing is a skip
    // like any other: counted by the check, and a failure where every test
    // must run (finding TQ-2). The words are the script's own.
    for skipped in said.lines().filter_map(|line| line.strip_prefix("SKIP")) {
        mimir_testkit::skip(&format!("{script_name}: {}", skipped.trim()));
    }
}

/// Runs the test script of the installer, and reads the manifest it wrote:
/// both sides agree on its form.
#[test]
fn the_installer_passes_its_own_tests_and_its_manifest_is_read() {
    let kept = tempfile::tempdir().expect("a temporary directory");
    passes(
        "install-local.test.sh",
        Some(&kept.path().join(installed::MANIFEST)),
    );

    let manifest = read_manifest(kept.path())
        .expect("the manifest of the installer is taken")
        .expect("the manifest was kept");
    let names: Vec<String> = manifest
        .files
        .iter()
        .map(|file| {
            file.path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(
        names,
        [
            "mimir",
            "mimir-hook",
            "io.github.andlouda.Mimir.desktop",
            "io.github.andlouda.Mimir.svg",
            "io.github.andlouda.Mimir.metainfo.xml",
            "LICENSE",
            "NOTICE",
            "THIRD-PARTY-LICENSES",
        ]
    );
    assert!(manifest.installed_at > 1_700_000_000);
}

/// What an uninstall does with the user's data: nothing while a Mimir or its
/// tmux server may run, and only after the word.
///
/// Fails if `Data::require_no_socket` (`mimir-core`) finds no socket, or if
/// `Data::remove` leaves one of the directories.
#[test]
fn an_uninstall_removes_the_data_only_when_nothing_runs() {
    passes("install-data.test.sh", None);
}

/// What a commit has to have shown, and that no script believes the
/// environment of its caller (finding R15 of the seventh review).
#[test]
fn the_scripts_that_vouch_for_a_commit_pass_their_tests() {
    passes("install-stamps.test.sh", None);
}

/// `ci/check.sh` runs `ci/tidy-target.sh` before every build, beside the
/// program the owner starts (`target/preview`) and the notes under
/// `target/`. Its test guards exactly those and was run by nothing (finding
/// TQ-9).
///
/// Fails if `ci/tidy-target.sh` removes anything beside `target/debug`,
/// for example with `rm -rf -- "$ROOT/target"` in the place of
/// `rm -rf -- "$DEBUG"`.
#[test]
fn the_script_that_tidies_the_build_directory_passes_its_tests() {
    passes("tidy-target.test.sh", None);
}

/// `ci/check.sh` fails when the tests left a tmux server behind, by what
/// `ci/tmux-left.sh` finds (review of 26 December 2026: a socket without
/// "tmux" in its path was not seen, and a list that cannot be read passed for
/// "nothing is left").
#[test]
fn the_script_that_looks_for_left_tmux_servers_passes_its_tests() {
    passes("tmux-left.test.sh", None);
}

/// The core gives codes, the interface has the sentences: a code without a
/// text in one of the languages fails here (finding R17 of the seventh
/// review).
#[test]
fn everything_the_installer_says_has_words_in_both_languages() {
    for locale in ["en", "de"] {
        let mut texts: Vec<String> = Code::ALL
            .iter()
            .map(|code| mimir_ui::text(&text_key(*code), locale))
            .collect();
        for text in &texts {
            assert!(!text.starts_with("install."), "{locale}: {text}");
        }
        texts.sort();
        texts.dedup();
        assert_eq!(texts.len(), Code::ALL.len(), "{locale}");
        // The way out of the refusal is a line that can be copied.
        let refusal = mimir_ui::text(&text_key(Code::OthersMayWrite), locale);
        assert!(refusal.ends_with("chmod go-w -- %{quoted}"), "{refusal}");
    }
}

#[test]
fn the_words_of_the_script_are_taken_and_no_others() {
    assert_eq!(words("form"), Ok(Task::Form));
    assert_eq!(words("verify"), Ok(Task::Verify));
    assert_eq!(words("tidy"), Ok(Task::Tidy));
    assert_eq!(words("rollback"), Ok(Task::RollBack { force: false }));
    let all = Task::Uninstall {
        force: true,
        with_data: true,
    };
    assert_eq!(words("uninstall --with-data --force"), Ok(all));

    let order = "install --commit c --mimir /m 1 --hook /h 2 --entry /e --icon /i --about /a \
                 --license /l --notice /n --third-party /t 3";
    let Ok(Task::Install(taken)) = words(order) else {
        panic!("the order was not taken");
    };
    assert_eq!(taken.commit, "c");
    assert!(!taken.force);
    let sum = |text: &str| Some(text.to_owned());
    let expected: [(PathBuf, Option<String>); 8] = [
        ("/m".into(), sum("1")),
        ("/h".into(), sum("2")),
        ("/e".into(), None),
        ("/i".into(), None),
        ("/a".into(), None),
        ("/l".into(), None),
        ("/n".into(), None),
        ("/t".into(), sum("3")),
    ];
    assert_eq!(taken.sources, expected);

    for wrong in [
        "",
        "other",
        "verify --force",
        "tidy --with-data",
        "rollback --with-data",
        "install",
        "install --commit",
        "install --commit c --mimir /m 1 --hook /h 2 --entry /e --icon /i",
        "install --mimir /m 1 --hook /h 2 --entry /e --icon /i --about /a",
        // The licence texts are part of every installation.
        "install --commit c --mimir /m 1 --hook /h 2 --entry /e --icon /i --about /a",
        "uninstall /home",
    ] {
        assert!(words(wrong).is_err(), "{wrong:?} was taken");
    }
}
