//! What is decided before the window opens: the arguments, the settings
//! file, and whether the GPU or the CPU draws.

use std::fs;
use std::path::{Path, PathBuf};

use mimir_ui::layout::Fixed;
use mimir_ui::startup::{
    choose_render_path, data_path, parse_arguments, settings_path, tmux_socket, vault_path,
    Command, Graphics, Options, Persistence, RenderPath, Rendering, Settings, SettingsError,
};

fn arguments(list: &[&str]) -> Result<Command, String> {
    parse_arguments(list.iter().map(|argument| argument.to_string()))
}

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
    assert_eq!(
        arguments(&["--test-socket"]),
        Err("--test-socket".to_owned())
    );
    assert_eq!(arguments(&["stray"]), Err("stray".to_owned()));
}

#[test]
fn the_settings_file_is_in_the_configuration_directory() {
    let from = |pairs: &[(&str, &str)]| {
        settings_path(|name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        })
    };
    assert_eq!(
        from(&[("XDG_CONFIG_HOME", "/cfg"), ("HOME", "/home/u")]),
        Some(PathBuf::from("/cfg/mimir-rs/settings.json"))
    );
    assert_eq!(
        from(&[("HOME", "/home/u")]),
        Some(PathBuf::from("/home/u/.config/mimir-rs/settings.json"))
    );
    assert_eq!(
        from(&[("XDG_CONFIG_HOME", ""), ("HOME", "/home/u")]),
        Some(PathBuf::from("/home/u/.config/mimir-rs/settings.json"))
    );
    // A relative path there is ignored, as the XDG rules say.
    assert_eq!(
        from(&[("XDG_CONFIG_HOME", "cfg"), ("HOME", "/home/u")]),
        Some(PathBuf::from("/home/u/.config/mimir-rs/settings.json"))
    );
    assert_eq!(from(&[]), None);
}

fn settings_file(content: &str) -> (tempfile::TempDir, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.json");
    fs::write(&path, content).unwrap();
    (directory, path)
}

#[test]
fn a_missing_settings_file_means_the_defaults() {
    let directory = tempfile::tempdir().unwrap();

    let settings = Settings::load(&directory.path().join("settings.json"));

    assert_eq!(settings, Ok(Settings::default()));
    assert_eq!(Settings::default().rendering, Rendering::Auto);
}

#[test]
fn the_settings_file_sets_the_rendering() {
    let (_directory, path) = settings_file(r#"{"rendering": "software"}"#);
    assert_eq!(
        Settings::load(&path),
        Ok(Settings {
            rendering: Rendering::Software,
            ..Settings::default()
        })
    );

    let (_directory, path) = settings_file("{}");
    assert_eq!(Settings::load(&path), Ok(Settings::default()));
}

#[test]
fn a_broken_settings_file_is_an_error_that_names_the_file() {
    for content in [
        "not json",
        r#"{"rendering": "fast"}"#,
        r#"{"renderng": "gpu"}"#,
        "[]",
    ] {
        let (_directory, path) = settings_file(content);
        match Settings::load(&path) {
            Err(SettingsError::Invalid { path: named, .. }) => assert_eq!(named, path),
            other => panic!("{content:?} gave {other:?}"),
        }
    }
}

/// A fake file system root with the given files.
fn root_with(files: &[&str]) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    for file in files {
        let path = root.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "{}").unwrap();
    }
    root
}

fn software(root: &Path, file: &str) -> Option<PathBuf> {
    Some(root.join(file))
}

#[test]
fn the_software_driver_is_found_where_vulkan_keeps_its_drivers() {
    let root = root_with(&[
        "usr/share/vulkan/icd.d/broadcom_icd.aarch64.json",
        "usr/share/vulkan/icd.d/lvp_icd.aarch64.json",
    ]);
    assert_eq!(
        Graphics::detect(root.path()).software_driver,
        software(root.path(), "usr/share/vulkan/icd.d/lvp_icd.aarch64.json")
    );

    let root = root_with(&["etc/vulkan/icd.d/lvp_icd.x86_64.json"]);
    assert_eq!(
        Graphics::detect(root.path()).software_driver,
        software(root.path(), "etc/vulkan/icd.d/lvp_icd.x86_64.json")
    );

    let root = root_with(&["usr/share/vulkan/icd.d/radeon_icd.x86_64.json"]);
    assert_eq!(Graphics::detect(root.path()).software_driver, None);
    assert_eq!(
        Graphics::detect(Path::new("/nonexistent")).software_driver,
        None
    );
}

#[test]
fn the_gpu_of_the_raspberry_pi_is_known_to_draw_wrongly() {
    let pi = root_with(&["sys/module/v3d/version"]);
    assert!(Graphics::detect(pi.path()).gpu_draws_wrongly);

    let laptop = root_with(&["sys/module/i915/version"]);
    assert!(!Graphics::detect(laptop.path()).gpu_draws_wrongly);
}

fn graphics(software_driver: Option<&str>, gpu_draws_wrongly: bool) -> Graphics {
    Graphics {
        software_driver: software_driver.map(PathBuf::from),
        gpu_draws_wrongly,
    }
}

#[test]
fn auto_takes_the_gpu_unless_it_is_known_to_draw_wrongly() {
    let lvp = "/usr/share/vulkan/icd.d/lvp_icd.aarch64.json";
    assert_eq!(
        choose_render_path(Rendering::Auto, &graphics(Some(lvp), false)),
        Ok(RenderPath::Gpu)
    );
    assert_eq!(
        choose_render_path(Rendering::Auto, &graphics(Some(lvp), true)),
        Ok(RenderPath::Software {
            driver: PathBuf::from(lvp)
        })
    );
}

#[test]
fn auto_on_a_faulty_gpu_without_the_software_driver_says_so() {
    assert_eq!(
        choose_render_path(Rendering::Auto, &graphics(None, true)),
        Ok(RenderPath::FaultyGpu)
    );
}

#[test]
fn an_explicit_choice_is_kept() {
    let lvp = "/usr/share/vulkan/icd.d/lvp_icd.aarch64.json";
    assert_eq!(
        choose_render_path(Rendering::Gpu, &graphics(Some(lvp), true)),
        Ok(RenderPath::Gpu)
    );
    assert_eq!(
        choose_render_path(Rendering::Software, &graphics(Some(lvp), false)),
        Ok(RenderPath::Software {
            driver: PathBuf::from(lvp)
        })
    );
    assert!(
        choose_render_path(Rendering::Software, &graphics(None, false)).is_err(),
        "software rendering was asked for and is not there"
    );
}

#[test]
fn local_panes_are_kept_in_tmux_unless_the_settings_say_otherwise() {
    assert_eq!(Settings::default().persistence, Persistence::Tmux);

    let (_directory, path) = settings_file(r#"{"persistence": "none"}"#);
    assert_eq!(
        Settings::load(&path),
        Ok(Settings {
            persistence: Persistence::None,
            ..Settings::default()
        })
    );
    let (_directory, path) = settings_file(r#"{"persistence": "tmux", "rendering": "gpu"}"#);
    assert_eq!(
        Settings::load(&path),
        Ok(Settings {
            persistence: Persistence::Tmux,
            rendering: Rendering::Gpu,
        })
    );
    let (_directory, path) = settings_file(r#"{"persistence": "screen"}"#);
    assert!(Settings::load(&path).is_err());
}

#[test]
fn the_word_mcp_starts_the_server_for_agents_and_takes_nothing_else() {
    assert_eq!(arguments(&["mcp"]), Ok(Command::Mcp));
    // It has no options: what follows is wrong, not ignored.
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

#[test]
fn the_data_of_mimir_lives_where_the_system_keeps_the_data_of_programs() {
    let with = |pairs: &'static [(&'static str, &'static str)]| {
        move |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        }
    };
    assert_eq!(
        data_path(with(&[("XDG_DATA_HOME", "/data"), ("HOME", "/home/dev")])),
        Some(PathBuf::from("/data/mimir-rs"))
    );
    assert_eq!(
        data_path(with(&[("HOME", "/home/dev")])),
        Some(PathBuf::from("/home/dev/.local/share/mimir-rs"))
    );
    // A place that is not a full path is no place.
    assert_eq!(
        data_path(with(&[("XDG_DATA_HOME", "data"), ("HOME", "/home/dev")])),
        Some(PathBuf::from("/home/dev/.local/share/mimir-rs"))
    );
    assert_eq!(data_path(with(&[("HOME", "relative")])), None);
    assert_eq!(data_path(with(&[])), None);
}

#[test]
fn the_vault_has_a_place_of_its_own_beside_the_entries() {
    let with = |pairs: &'static [(&'static str, &'static str)]| {
        move |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        }
    };
    assert_eq!(
        vault_path(with(&[("XDG_DATA_HOME", "/data"), ("HOME", "/home/dev")])),
        Some(PathBuf::from("/data/mimir-rs-vault"))
    );
    assert_eq!(
        vault_path(with(&[("HOME", "/home/dev")])),
        Some(PathBuf::from("/home/dev/.local/share/mimir-rs-vault"))
    );
    // A place that is not a full path is no place: a vault never lands
    // where the program happened to be started.
    assert_eq!(
        vault_path(with(&[("XDG_DATA_HOME", "data"), ("HOME", "/home/dev")])),
        Some(PathBuf::from("/home/dev/.local/share/mimir-rs-vault"))
    );
    assert_eq!(vault_path(with(&[("HOME", "relative")])), None);
    assert_eq!(vault_path(with(&[])), None);
    // Secrets are never among the entries: whatever walks the directory of
    // the entries one day does not meet the vault.
    for pairs in [
        &[("XDG_DATA_HOME", "/data")][..],
        &[("HOME", "/home/dev")][..],
    ] {
        let variable = |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        };
        let (data, vault) = (data_path(variable).unwrap(), vault_path(variable).unwrap());
        assert!(!vault.starts_with(&data), "{vault:?} in {data:?}");
        assert!(!data.starts_with(&vault), "{data:?} in {vault:?}");
    }
}

#[test]
fn the_socket_of_mimirs_own_tmux_is_where_tmux_puts_it() {
    let nothing = |_: &str| None;
    assert_eq!(
        tmux_socket(nothing, 1000),
        PathBuf::from("/tmp/tmux-1000/mimir")
    );
    let elsewhere = |name: &str| (name == "TMUX_TMPDIR").then(|| "/run/user/1000".to_owned());
    assert_eq!(
        tmux_socket(elsewhere, 1000),
        PathBuf::from("/run/user/1000/tmux-1000/mimir")
    );
}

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
