//! The size of the text in the settings file.

use super::*;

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
            ..Settings::default()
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
