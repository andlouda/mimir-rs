//! What this machine lets one program of the user do to another one
//! (`mimir_core::between_programs`), read from settings a test wrote.

use std::path::Path;

use mimir_core::between_programs::{BetweenPrograms, MadeKeys, Memory};

/// The two settings below a directory, as the kernel shows them; `None`
/// where a kernel has none.
fn settings(ptrace_scope: Option<&str>, legacy_tiocsti: Option<&str>) -> tempfile::TempDir {
    let place = tempfile::tempdir().unwrap();
    for (file, text) in [
        ("kernel/yama/ptrace_scope", ptrace_scope),
        ("dev/tty/legacy_tiocsti", legacy_tiocsti),
    ] {
        let Some(text) = text else {
            continue;
        };
        let file = place.path().join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    place
}

/// Fails if a word of the kernel is taken for another one, if a missing or
/// strange `ptrace_scope` is told as known (`BetweenPrograms::below`), or if a
/// kernel without `legacy_tiocsti`, which allows it, is told as one that
/// does not.
#[test]
fn each_word_of_the_kernel_is_told_as_what_it_means_and_no_other_as_known() {
    for (said, memory) in [
        (Some("0\n"), Memory::OfAny),
        (Some("1\n"), Memory::OfItsChildren),
        (Some("2\n"), Memory::WithAdminRights),
        (Some("3\n"), Memory::OfNone),
        (Some("4\n"), Memory::NotKnown),
        (Some(""), Memory::NotKnown),
        (Some("no number\n"), Memory::NotKnown),
        (None, Memory::NotKnown),
    ] {
        let place = settings(said, Some("0\n"));
        let told = BetweenPrograms::below(place.path());
        assert_eq!(told.memory, memory, "{said:?}");
        assert_eq!(told.made_keys, MadeKeys::WithAdminRights);
    }
    for (said, made_keys) in [
        (Some("0\n"), MadeKeys::WithAdminRights),
        (Some("1\n"), MadeKeys::IntoItsOwn),
        (None, MadeKeys::IntoItsOwn),
        (Some("2\n"), MadeKeys::NotKnown),
        (Some(""), MadeKeys::NotKnown),
    ] {
        let place = settings(Some("1\n"), said);
        let told = BetweenPrograms::below(place.path());
        assert_eq!(told.made_keys, made_keys, "{said:?}");
        assert_eq!(told.memory, Memory::OfItsChildren);
    }
}

/// Fails if a machine that shows no settings at all is told as one without
/// the second one: nothing is known of it.
#[test]
fn where_the_kernel_shows_no_settings_nothing_is_known() {
    let nowhere = BetweenPrograms::below(Path::new("/nonexistent/mimir-test/sys"));
    assert_eq!(nowhere, BetweenPrograms::default());
    assert_eq!(nowhere.memory, Memory::NotKnown);
    assert_eq!(nowhere.made_keys, MadeKeys::NotKnown);
}
