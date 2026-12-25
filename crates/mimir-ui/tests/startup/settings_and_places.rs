//! The settings file, and where Mimir keeps its data.

use super::*;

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
