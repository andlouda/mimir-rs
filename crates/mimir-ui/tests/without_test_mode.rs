//! The program as it is released has no test mode (`docs/SPEC.md`,
//! "Testmodus"; findings T4, S1 and T7 of the audit of 25 December 2026).
//!
//! These tests are about the default set of features, which is the one
//! `ci/build-release.sh` builds. `ci/check.sh` runs this file without any
//! feature, in a pass of its own; with the feature `test-mode` it is empty.
#![cfg(not(feature = "test-mode"))]

use mimir_ui::startup::{parse_arguments, Command, Options};

fn arguments(list: &[&str]) -> Result<Command, String> {
    parse_arguments(list.iter().map(|argument| argument.to_string()))
}

/// Every switch of the test mode, with and without a value, alone and
/// together with the socket: the option parser knows none of them. Each is
/// a wrong argument, which ends the program with exit code 2 before it
/// reads or opens anything.
///
/// Fails if one of the `#[cfg(feature = "test-mode")]` lines above the
/// arms of `parse_arguments` in `src/startup.rs` is taken away.
#[test]
fn the_option_parser_knows_no_switch_of_the_test_mode() {
    let switches = [
        ("--test-socket", Some("/run/user/1000/x/s")),
        ("--test-ssh-config", Some("/work/ssh/config")),
        ("--test-position", Some("0,0")),
        ("--test-size", Some("800,600")),
        ("--test-link-opener", Some("/work/bin/opener")),
        ("--test-hardware-key", None),
    ];
    for (switch, value) in switches {
        // As `--name value`.
        let mut separate = vec![switch];
        separate.extend(value);
        assert_eq!(arguments(&separate), Err(switch.to_owned()), "{switch}");
        // As `--name=value`: the whole argument is named.
        if let Some(value) = value {
            let joined = format!("{switch}={value}");
            assert_eq!(
                arguments(&[joined.as_str()]),
                Err(joined.clone()),
                "{joined}"
            );
        }
        // After another option, and before `--version`, which wins over
        // everything that is an argument and over nothing that is none.
        assert_eq!(
            arguments(&["--render", "gpu", switch]),
            Err(switch.to_owned()),
            "{switch}"
        );
        assert_eq!(
            arguments(&[switch, "--version"]),
            Err(switch.to_owned()),
            "{switch}"
        );
    }
}

/// What the rest of the program asks about a test has one answer in a
/// program without test mode, whatever the arguments were.
///
/// Fails if the `#[cfg(not(feature = "test-mode"))]` answers of `Options`
/// in `src/startup.rs` say anything else.
#[test]
fn nothing_of_a_test_counts_in_a_program_without_test_mode() {
    let options = Options::default();
    assert!(!options.is_driven_by_a_test());
    assert!(options.reaches_hardware_key());
    assert_eq!(options.fixed_window(), mimir_ui::layout::Fixed::default());
    assert_eq!(options.ssh_config_of_a_test(), None);
    use mimir_ui::link_opener::Starts;
    assert_eq!(Starts::in_run(&options), Starts::Browser);
}

/// The help names no switch of the test mode, in either language: what the
/// program does not know it does not offer.
///
/// Fails if the switches come back into `cli.help` of a locale file.
#[test]
fn the_help_names_no_switch_of_the_test_mode() {
    for locale in ["de", "en"] {
        let help = mimir_ui::text("cli.help", locale);
        assert!(help.contains("--render"), "{locale}: the help is there");
        assert!(!help.contains("--test-"), "{locale}: {help}");
    }
}
