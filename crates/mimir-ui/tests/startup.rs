//! What is decided before the window opens: the arguments, the settings
//! file, and whether the GPU or the CPU draws.

use std::fs;
use std::path::{Path, PathBuf};

use mimir_core::instance::Instance;
use mimir_ui::install_files::Task;
#[cfg(feature = "test-mode")]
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

/// Finding P7 of the audit of 25 December 2026: with the drivers of two
/// architectures installed (the 32-bit Mesa beside the 64-bit one, as on
/// every machine with Steam), the first file by name won:
/// `lvp_icd.i686.json`, whose library a 64-bit program cannot load.
///
/// Fails without `driver_for` in `src/startup.rs` (the first file by name
/// is then taken again).
#[test]
fn the_software_driver_is_the_one_of_the_architecture_of_the_program() {
    let both = root_with(&[
        "usr/share/vulkan/icd.d/lvp_icd.i686.json",
        "usr/share/vulkan/icd.d/lvp_icd.x86_64.json",
    ]);
    let found =
        |architecture: &str| Graphics::detect_for(both.path(), architecture).software_driver;
    assert_eq!(
        found("x86_64"),
        software(both.path(), "usr/share/vulkan/icd.d/lvp_icd.x86_64.json")
    );
    assert_eq!(
        found("x86"),
        software(both.path(), "usr/share/vulkan/icd.d/lvp_icd.i686.json")
    );
    // Neither is a driver for a program of a third architecture.
    assert_eq!(found("aarch64"), None);

    // The running program asks for its own.
    let own = format!(
        "usr/share/vulkan/icd.d/lvp_icd.{}.json",
        match std::env::consts::ARCH {
            "x86" => "i686",
            "arm" => "armv7l",
            other => other,
        }
    );
    let mine = root_with(&["usr/share/vulkan/icd.d/lvp_icd.i686.json", own.as_str()]);
    assert_eq!(
        Graphics::detect(mine.path()).software_driver,
        software(mine.path(), &own)
    );

    // A file that names no architecture is taken where none names this
    // one, a file of another architecture never.
    let plain = root_with(&[
        "usr/share/vulkan/icd.d/lvp_icd.i686.json",
        "usr/share/vulkan/icd.d/lvp_icd.json",
    ]);
    assert_eq!(
        Graphics::detect_for(plain.path(), "x86_64").software_driver,
        software(plain.path(), "usr/share/vulkan/icd.d/lvp_icd.json")
    );
    // A directory with only the wrong one does not hide the right one in
    // a later directory.
    let later = root_with(&[
        "etc/vulkan/icd.d/lvp_icd.i686.json",
        "usr/share/vulkan/icd.d/lvp_icd.x86_64.json",
    ]);
    assert_eq!(
        Graphics::detect_for(later.path(), "x86_64").software_driver,
        software(later.path(), "usr/share/vulkan/icd.d/lvp_icd.x86_64.json")
    );
}

#[test]
fn the_software_driver_is_found_where_vulkan_keeps_its_drivers() {
    let root = root_with(&[
        "usr/share/vulkan/icd.d/broadcom_icd.aarch64.json",
        "usr/share/vulkan/icd.d/lvp_icd.aarch64.json",
    ]);
    assert_eq!(
        Graphics::detect_for(root.path(), "aarch64").software_driver,
        software(root.path(), "usr/share/vulkan/icd.d/lvp_icd.aarch64.json")
    );

    // Asked for a program of that architecture (changed with finding P7 of
    // the audit of 25 December 2026: the file of another architecture is
    // no driver for this program; before, this passed on any machine).
    let root = root_with(&["etc/vulkan/icd.d/lvp_icd.x86_64.json"]);
    assert_eq!(
        Graphics::detect_for(root.path(), "x86_64").software_driver,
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
            ..Settings::default()
        })
    );
    let (_directory, path) = settings_file(r#"{"persistence": "screen"}"#);
    assert!(Settings::load(&path).is_err());
}

#[test]
fn the_word_mcp_starts_the_server_for_agents_and_takes_nothing_else() {
    assert_eq!(arguments(&["mcp"]), Ok(Command::Mcp(None)));
    // It has no options but the instance: what follows is wrong, not ignored.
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
        assert_eq!(arguments(&with_word), Ok(Command::Mcp(Some(dev.clone()))));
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

// The text size (docs/SPEC.md, "Schriftgröße").

use std::os::unix::fs::PermissionsExt;

use mimir_ui::theme::TextSize;

fn size(pixels: u32) -> TextSize {
    TextSize::from_pixels(pixels).expect("a step")
}

/// The names in a directory, sorted.
fn names_in(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn mode_of(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn the_text_size_comes_in_five_steps_and_fourteen_is_the_default() {
    let steps: Vec<u8> = TextSize::STEPS.iter().map(|step| step.pixels()).collect();
    assert_eq!(steps, [12, 14, 16, 18, 20]);
    assert_eq!(TextSize::DEFAULT.pixels(), 14);
    assert_eq!(TextSize::default(), TextSize::DEFAULT);
    // At the default nothing is scaled, not even by a rounding error.
    assert_eq!(TextSize::DEFAULT.scale(), 1.);
    for other in [11, 13, 15, 17, 19, 21, 0, 140] {
        assert_eq!(TextSize::from_pixels(other), None, "{other}");
    }
}

#[test]
fn the_settings_file_sets_the_text_size_to_any_step() {
    for pixels in [12, 14, 16, 18, 20] {
        let (_directory, path) = settings_file(&format!(r#"{{"text_size": {pixels}}}"#));
        assert_eq!(
            Settings::load(&path),
            Ok(Settings {
                text_size: size(pixels),
                ..Settings::default()
            }),
            "{pixels}"
        );
    }
}

#[test]
fn without_a_text_size_the_file_means_the_default_one() {
    assert_eq!(Settings::default().text_size, TextSize::DEFAULT);
    let (_directory, path) = settings_file(r#"{"rendering": "gpu"}"#);
    assert_eq!(Settings::load(&path).unwrap().text_size, TextSize::DEFAULT);
}

#[test]
fn a_text_size_that_is_no_step_makes_the_file_invalid() {
    for value in [
        "13", "0", "-14", "14.5", "14.0", r#""14""#, "null", "true", "70000",
    ] {
        let (_directory, path) = settings_file(&format!(r#"{{"text_size": {value}}}"#));
        match Settings::load(&path) {
            Err(SettingsError::Invalid { path: named, .. }) => assert_eq!(named, path),
            other => panic!("{value} gave {other:?}"),
        }
    }
}

#[test]
fn a_chosen_text_size_is_written_and_the_other_settings_stay_as_they_were() {
    let (directory, path) =
        settings_file(r#"{"rendering": "software", "persistence": "none", "text_size": 12}"#);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();

    Settings::save_text_size(&path, size(18)).unwrap();

    assert_eq!(
        Settings::load(&path),
        Ok(Settings {
            rendering: Rendering::Software,
            persistence: Persistence::None,
            text_size: size(18),
        })
    );
    let written: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        written,
        serde_json::json!({"rendering": "software", "persistence": "none", "text_size": 18})
    );
    // Only for the user, and nothing left beside it.
    assert_eq!(mode_of(&path), 0o600);
    assert_eq!(names_in(directory.path()), ["settings.json"]);

    // Again, with a file that has no text size yet.
    let (directory, path) = settings_file(r#"{"persistence": "tmux"}"#);
    Settings::save_text_size(&path, size(16)).unwrap();
    let written: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        written,
        serde_json::json!({"persistence": "tmux", "text_size": 16})
    );
    assert_eq!(names_in(directory.path()), ["settings.json"]);
}

#[test]
fn a_missing_settings_file_is_made_with_the_text_size_alone() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("mimir-rs").join("settings.json");

    Settings::save_text_size(&path, size(20)).unwrap();

    let written: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(written, serde_json::json!({"text_size": 20}));
    assert_eq!(mode_of(&path), 0o600);
    assert_eq!(mode_of(path.parent().unwrap()), 0o700);
    assert_eq!(names_in(path.parent().unwrap()), ["settings.json"]);
}

#[test]
fn an_invalid_settings_file_is_not_overwritten() {
    for content in [
        "not json",
        r#"{"rendering": "fast"}"#,
        r#"{"renderng": "gpu"}"#,
        "[]",
        r#"{"text_size": 15}"#,
    ] {
        let (directory, path) = settings_file(content);

        let result = Settings::save_text_size(&path, size(16));

        match result {
            Err(SettingsError::Invalid { path: named, .. }) => assert_eq!(named, path),
            other => panic!("{content:?} gave {other:?}"),
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), content);
        assert_eq!(names_in(directory.path()), ["settings.json"], "{content:?}");
    }
}

#[test]
fn what_an_earlier_run_left_beside_the_file_is_not_written_through() {
    // A link where the new file is made would let the write land
    // elsewhere. It is removed, and the new file is made afresh.
    let (directory, path) = settings_file(r#"{"persistence": "none"}"#);
    let elsewhere = directory.path().join("elsewhere");
    fs::write(&elsewhere, "untouched").unwrap();
    std::os::unix::fs::symlink(&elsewhere, directory.path().join("settings.json.new")).unwrap();

    Settings::save_text_size(&path, size(14)).unwrap();

    assert_eq!(fs::read_to_string(&elsewhere).unwrap(), "untouched");
    assert_eq!(Settings::load(&path).unwrap().text_size, size(14));
    assert_eq!(names_in(directory.path()), ["elsewhere", "settings.json"]);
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
