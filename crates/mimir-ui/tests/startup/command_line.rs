//! The arguments of the program.

use super::*;

#[test]
fn without_arguments_the_program_just_runs() {
    assert_eq!(arguments(&[]), Ok(Command::Run(Options::default())));
}

#[test]
fn the_rendering_can_be_chosen_at_start() {
    for (value, rendering) in [
        ("software", Rendering::Software),
        ("gpu", Rendering::Gpu),
        ("auto", Rendering::Auto),
    ] {
        let expected = Options {
            rendering: Some(rendering),
            ..Options::default()
        };
        assert_eq!(
            arguments(&["--render", value]),
            Ok(Command::Run(expected.clone()))
        );
        assert_eq!(
            arguments(&[&format!("--render={value}")]),
            Ok(Command::Run(expected))
        );
    }
}

/// The words after `install-files` are read by its own module; only the
/// first word leads there, and no window opens for it.
#[test]
fn the_word_install_files_does_the_work_of_the_installation_script() {
    assert_eq!(
        arguments(&["install-files", "verify"]),
        Ok(Command::InstallFiles(Task::Verify))
    );
    assert!(arguments(&["install-files"]).is_err());
    assert!(arguments(&["install-files", "verify", "--render"]).is_err());
    assert_eq!(
        arguments(&["--version", "install-files"]),
        Err("install-files".to_owned())
    );
}

// Test mode: compiled and run only with the feature `test-mode`, like what
// it tests (docs/SPEC.md, "Testmodus"). `ci/check.sh` runs it with it.
#[cfg(feature = "test-mode")]
#[test]
fn the_test_socket_is_an_argument() {
    assert_eq!(
        arguments(&["--test-socket", "/run/user/1000/mimir-test.sock"]),
        Ok(Command::Run(Options {
            test_socket: Some(PathBuf::from("/run/user/1000/mimir-test.sock")),
            ..Options::default()
        }))
    );
}

// Test mode: compiled and run only with the feature `test-mode`, like what
// it tests (docs/SPEC.md, "Testmodus"). `ci/check.sh` runs it with it.
#[cfg(feature = "test-mode")]
#[test]
fn a_test_can_say_where_the_window_goes() {
    // A test that drags the pointer above the window needs room there.
    assert_eq!(
        arguments(&["--test-position", "0,240"]),
        Ok(Command::Run(Options {
            test_position: Some((0, 240)),
            ..Options::default()
        }))
    );
    for wrong in ["240", "a,b", "1,2,3", "-5,10", "", "1, 2"] {
        assert_eq!(
            arguments(&["--test-position", wrong]),
            Err(format!("--test-position {wrong}")),
            "{wrong:?}"
        );
    }
}

// Test mode: compiled and run only with the feature `test-mode`, like what
// it tests (docs/SPEC.md, "Testmodus"). `ci/check.sh` runs it with it.
#[cfg(feature = "test-mode")]
#[test]
fn a_test_can_say_how_large_the_window_is() {
    // A page arranges itself by the room it has: a test has to see it wide
    // and narrow.
    assert_eq!(
        arguments(&["--test-size", "1280,800"]),
        Ok(Command::Run(Options {
            test_size: Some((1280, 800)),
            ..Options::default()
        }))
    );
    for wrong in [
        "1280", "a,b", "1,2,3", "-5,10", "", "1, 2", "0,600", "800,0",
    ] {
        assert_eq!(
            arguments(&["--test-size", wrong]),
            Err(format!("--test-size {wrong}")),
            "{wrong:?}"
        );
    }
}

// Test mode: compiled and run only with the feature `test-mode`, like what
// it tests (docs/SPEC.md, "Testmodus"). `ci/check.sh` runs it with it.
#[cfg(feature = "test-mode")]
#[test]
fn what_a_test_says_about_the_window_counts_in_test_mode_only() {
    let said = Options {
        test_size: Some((1280, 800)),
        test_position: Some((0, 240)),
        ..Options::default()
    };
    // Without the socket of a test the window is the user's: it opens as
    // it was left, and what it is like then is remembered.
    assert_eq!(said.fixed_window(), Fixed::default());

    let socket = Some(PathBuf::from("/run/user/1000/mimir-test.sock"));
    let test = Options {
        test_socket: socket.clone(),
        ..said
    };
    assert_eq!(
        test.fixed_window(),
        Fixed {
            size: Some((1280, 800)),
            position: Some((0, 240)),
        }
    );

    // A test has to know where the window is, also when it does not say
    // so. How large it is, a test may leave to what is remembered.
    let silent = Options {
        test_socket: socket,
        ..Options::default()
    };
    assert_eq!(
        silent.fixed_window(),
        Fixed {
            size: None,
            position: Some((0, 0)),
        }
    );
}

#[test]
fn help_and_version_win_over_everything_else() {
    assert_eq!(arguments(&["--help"]), Ok(Command::Help));
    assert_eq!(arguments(&["-h"]), Ok(Command::Help));
    assert_eq!(arguments(&["--version"]), Ok(Command::Version));
    assert_eq!(arguments(&["--render", "gpu", "--help"]), Ok(Command::Help));
}

#[test]
fn wrong_arguments_are_refused_by_name() {
    assert_eq!(arguments(&["--frobnicate"]), Err("--frobnicate".to_owned()));
    assert_eq!(arguments(&["--render"]), Err("--render".to_owned()));
    assert_eq!(
        arguments(&["--render", "fast"]),
        Err("--render fast".to_owned())
    );
    assert_eq!(arguments(&["stray"]), Err("stray".to_owned()));
}

// Moved out of the test above without a change (the switch exists only in
// a program built with test mode).
#[cfg(feature = "test-mode")]
#[test]
fn the_test_socket_without_its_path_is_refused_by_name() {
    assert_eq!(
        arguments(&["--test-socket"]),
        Err("--test-socket".to_owned())
    );
}

/// Findings T4 and S1 of the audit of 25 December 2026: the switch for the
/// configuration of `ssh` used to count without the socket of a test, in
/// the program the user runs, and nothing in the window said so. It counts
/// only in a run a test drives.
///
/// Fails if `Options::ssh_config_of_a_test` in `src/startup.rs` stops
/// asking for the socket.
#[cfg(feature = "test-mode")]
#[test]
fn the_configuration_of_a_test_counts_only_with_the_socket_of_a_test() {
    let options = |list: &[&str]| match arguments(list) {
        Ok(Command::Run(options)) => options,
        other => panic!("{other:?}"),
    };
    let alone = options(&["--test-ssh-config", "/work/ssh/config"]);
    assert!(!alone.is_driven_by_a_test());
    assert_eq!(alone.ssh_config_of_a_test(), None);

    let driven = options(&[
        "--test-socket",
        "/run/user/1000/mimir-test.sock",
        "--test-ssh-config",
        "/work/ssh/config",
    ]);
    assert!(driven.is_driven_by_a_test());
    assert_eq!(
        driven.ssh_config_of_a_test(),
        Some(Path::new("/work/ssh/config"))
    );
}

/// Fails if a run that a test drives could start the browser of the user: with
/// `Starts::Browser` for one that names no program. And if the switch counts
/// in the program somebody works with.
#[cfg(feature = "test-mode")]
#[test]
fn a_run_that_a_test_drives_never_opens_the_browser_of_the_user() {
    use mimir_ui::link_opener::Starts;
    let starts = |list: &[&str]| match arguments(list) {
        Ok(Command::Run(options)) => Starts::in_run(&options),
        other => panic!("{other:?}"),
    };
    let socket = ["--test-socket", "/run/user/1000/mimir-test.sock"];
    let opener = ["--test-link-opener", "/work/bin/opener"];
    assert_eq!(starts(&socket), Starts::Nothing);
    assert_eq!(
        starts(&[socket, opener].concat()),
        Starts::Instead(PathBuf::from("/work/bin/opener"))
    );
    assert_eq!(starts(&opener), Starts::Browser);
    assert_eq!(starts(&[]), Starts::Browser);
}

#[test]
fn the_word_mcp_starts_the_server_for_agents_and_takes_nothing_else() {
    let mcp = |key_file: Option<&str>| {
        Ok(Command::Mcp {
            instance: None,
            key_file: key_file.map(Into::into),
        })
    };
    assert_eq!(arguments(&["mcp"]), mcp(None));
    // The file with the key of the client, by a path that means the same
    // file wherever the agent starts it.
    for given in [&["--key-file", "/k/key"][..], &["--key-file=/k/key"]] {
        let given: Vec<&str> = ["mcp"].iter().chain(given).copied().collect();
        assert_eq!(arguments(&given), mcp(Some("/k/key")));
    }
    for wrong in [&["--key-file", "key"][..], &["--key-file"]] {
        let given: Vec<&str> = ["mcp"].iter().chain(wrong).copied().collect();
        assert_eq!(arguments(&given), Err("--key-file".to_owned()));
    }
    // Never the key itself; and what was given is not repeated.
    assert_eq!(
        arguments(&["mcp", "--key=mimir_00"]),
        Err("--key".to_owned())
    );
    // It has no other options but the instance: what follows is wrong, not
    // ignored.
    assert_eq!(
        arguments(&["mcp", "--render", "gpu"]),
        Err("--render".to_owned())
    );
    assert_eq!(arguments(&["mcp", "more"]), Err("more".to_owned()));
    // It is a word of its own and the first one, not a value and not last.
    assert_eq!(
        arguments(&["--render", "gpu", "mcp"]),
        Err("mcp".to_owned())
    );
    // Whoever asks for help gets help.
    assert_eq!(arguments(&["mcp", "--help"]), Ok(Command::Help));
}

/// A name that is none never starts the user's own Mimir in its stead.
#[test]
fn an_instance_is_named_by_a_switch_and_a_wrong_name_is_a_wrong_argument() {
    let dev = Instance::named("dev").unwrap();
    for given in [&["--instance", "dev"][..], &["--instance=dev"]] {
        let Ok(Command::Run(options)) = arguments(given) else {
            panic!("{given:?}");
        };
        assert_eq!(options.instance, dev);
        let with_word: Vec<&str> = ["mcp"].iter().chain(given).copied().collect();
        let mcp = Command::Mcp {
            instance: Some(dev.clone()),
            key_file: None,
        };
        assert_eq!(arguments(&with_word), Ok(mcp));
    }
    let Ok(Command::Run(options)) = arguments(&[]) else {
        panic!("a run");
    };
    assert!(options.instance.is_production());
    for name in ["", "../x", "a/b", "Dev", "vault", "a-record"] {
        let wrong = Err(format!("--instance {name}"));
        assert_eq!(arguments(&["--instance", name]), wrong);
        assert_eq!(arguments(&["mcp", "--instance", name]), wrong);
    }
    assert_eq!(arguments(&["--instance"]), Err("--instance".to_owned()));
    assert_eq!(
        arguments(&["mcp", "--instance"]),
        Err("--instance".to_owned())
    );
}

// Test mode: compiled and run only with the feature `test-mode`, like what
// it tests (docs/SPEC.md, "Testmodus"). `ci/check.sh` runs it with it.
#[cfg(feature = "test-mode")]
#[test]
fn a_test_can_give_ssh_a_configuration_of_its_own() {
    let expected = Options {
        test_ssh_config: Some(PathBuf::from("/work/ssh/config")),
        ..Options::default()
    };
    assert_eq!(
        arguments(&["--test-ssh-config", "/work/ssh/config"]),
        Ok(Command::Run(expected.clone()))
    );
    assert_eq!(
        arguments(&["--test-ssh-config=/work/ssh/config"]),
        Ok(Command::Run(expected))
    );
    assert_eq!(
        arguments(&["--test-ssh-config"]),
        Err("--test-ssh-config".to_owned())
    );
}

// Test mode: compiled and run only with the feature `test-mode`, like what
// it tests (docs/SPEC.md, "Testmodus"). `ci/check.sh` runs it with it.
#[cfg(feature = "test-mode")]
#[test]
fn a_run_that_a_test_drives_does_not_reach_the_hardware_key_unless_the_test_says_so() {
    // A hardware key counts wrong PINs and locks for good. A test that
    // drives the program must never spend a try of a key that happens to
    // be plugged in: in test mode the program has no key to talk to, unless
    // the test asks for the real one by a switch of its own.
    let options = |list: &[&str]| match arguments(list) {
        Ok(Command::Run(options)) => options,
        other => panic!("{other:?}"),
    };
    // As the user starts it.
    assert!(options(&[]).reaches_hardware_key());
    // As a test starts it.
    let driven = options(&["--test-socket", "/tmp/mimir-test.sock"]);
    assert!(!driven.test_hardware_key);
    assert!(!driven.reaches_hardware_key());
    // As a test starts it that is about the key itself.
    let about_the_key = options(&[
        "--test-socket",
        "/tmp/mimir-test.sock",
        "--test-hardware-key",
    ]);
    assert!(about_the_key.test_hardware_key);
    assert!(about_the_key.reaches_hardware_key());
    // The switch takes no value, and without test mode it changes nothing.
    assert!(options(&["--test-hardware-key"]).reaches_hardware_key());
    assert_eq!(
        arguments(&["--test-hardware-key", "--version"]),
        Ok(Command::Version)
    );
}

// What the program is built from (docs/SPEC.md, "Bestandteile und
// Lizenzen"). Fails without the arm `"--third-party"` in
// `parse_arguments`: the switch would be a wrong argument.
#[test]
fn the_list_of_what_mimir_is_built_from_is_asked_for_by_a_switch() {
    assert_eq!(arguments(&["--third-party"]), Ok(Command::ThirdParty));
    // Help wins over it as over everything else, and it opens no window
    // whatever else is named.
    assert_eq!(arguments(&["--third-party", "--help"]), Ok(Command::Help));
    assert_eq!(
        arguments(&["--render", "gpu", "--third-party"]),
        Ok(Command::ThirdParty)
    );
    // The first of the two words that print something counts.
    assert_eq!(
        arguments(&["--version", "--third-party"]),
        Ok(Command::Version)
    );
}
