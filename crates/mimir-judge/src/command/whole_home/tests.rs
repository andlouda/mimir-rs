//! What the shared lists cannot say about a whole home: a home no spelling
//! tells, and the forms with a variable, which a script asks about by
//! another rule while Mimir is away. The rest is held by `whole_home` and
//! `not_whole_home` (`mimir-core/tests/data/ssh_file_forms.json`), read by
//! `mimir-judge/tests/shared_forms.rs`.

use super::*;

fn taken(command: &str, directory: Option<&str>, homes: &[&str]) -> bool {
    is_taken(
        command,
        &Place {
            directory,
            homes,
            hook: None,
        },
    )
}

/// The production change this fails for: `named_from` or `is_taken` no
/// longer writing the home of the account database as `~`.
#[test]
fn a_home_no_spelling_tells_is_taken_like_any_other() {
    let homes = ["/srv/agent"];
    for (command, directory) in [
        ("tar cf /tmp/x.tar /srv/agent", None),
        ("tar cf /tmp/x.tar \"/srv/agent/\"", None),
        ("cd /srv/agent && rg KEY", None),
        ("rg KEY", Some("/srv/agent")),
        ("tar cf /tmp/x.tar ..", Some("/srv/agent/work")),
    ] {
        assert!(taken(command, directory, &homes), "{command}");
        assert!(!taken(command, directory, &[]), "{command}");
    }
    for (command, directory) in [
        ("tar cf /tmp/x.tar /srv/agent/work", None),
        ("tar cf /tmp/x.tar /srv/agent2", None),
        ("rg KEY", Some("/srv/agent/work")),
    ] {
        assert!(!taken(command, directory, &homes), "{command}");
    }
}

/// The production change this fails for: reading the line without its
/// variables as well, as the other rules do (`~/$name` becomes `~/`, and
/// `cd "$dir"` becomes `cd`, which goes home).
#[test]
fn a_variable_is_not_read_as_if_it_were_empty() {
    for command in [
        "cp -r src ~/$name",
        "rsync -a src/ \"$HOME/$name\"",
        "cd \"$dir\" && grep -r x .",
        "cd $(git rev-parse --show-toplevel) && rg x",
        "grep -r TODO $HOME/work",
    ] {
        assert!(!taken(command, None, &[]), "{command}");
    }
    assert!(taken("cd \"$HOME\" && grep -r x .", None, &[]));
}

/// The production change this fails for: a `cd` replacing the directory
/// behind `;` as behind `&&` (`stands_after`), a `cd` in parentheses, a pipe
/// or the background holding behind it, or `cd -` going nowhere.
#[test]
fn a_command_stands_where_the_directory_changes_before_it_can_have_led() {
    let home = Some("/home/dev");
    for command in [
        "cd work; rg x",
        "cd work || true; rg x",
        "(cd work && make); rg x",
        "cd work | cat; rg x",
        "cd work & rg x",
        "cd work && cd - && rg x",
        "cd work && popd; rg x",
        "cd work && (cd .. && rg x)",
    ] {
        assert!(taken(command, home, &[]), "{command}");
    }
    for command in [
        "cd work && rg x",
        "cd work && make; rg x",
        "(cd work && make && rg x)",
        "cd work && (make; rg x)",
        "cd work && sh -c 'rg x'",
    ] {
        assert!(!taken(command, home, &[]), "{command}");
    }
}

/// The production change this fails for: `operands` taking the value of an
/// option for a place, or the pattern of a search for one.
#[test]
fn a_program_stands_in_a_home_where_no_word_of_it_is_a_place() {
    for (program, words, alone) in [
        ("rg", vec!["KEY"], true),
        ("rg", vec!["-t", "rust", "KEY"], true),
        ("rg", vec!["-e", "KEY"], true),
        ("rg", vec!["--files"], true),
        ("rg", vec!["-e", "KEY", "src"], false),
        ("rg", vec!["--files", "src"], false),
        ("grep", vec!["-r", "KEY", "src"], false),
        ("grep", vec!["-rA3", "KEY"], true),
        ("grep", vec!["-rA", "3", "KEY"], true),
        ("find", vec!["-L", "-name", "x"], true),
        ("find", vec!["src", "-name", "x"], false),
        ("fd", vec!["KEY", "-x", "cat", "{}"], true),
        ("du", vec!["-d", "1"], true),
        ("tar", vec!["xf", "x.tar"], false),
        ("mv", vec!["a", "b"], false),
    ] {
        assert_eq!(operands(program, &words).1, alone, "{program} {words:?}");
    }
    // The pattern is no place, nor is the value of an option; behind an
    // option that gives the pattern the first word is one.
    assert_eq!(operands("rg", &["/", "src"]).0, [1]);
    assert_eq!(operands("rg", &["/home"]), (vec![], true));
    assert_eq!(operands("grep", &["-r", "-e", "/", "src"]).0, [3]);
    assert_eq!(operands("rg", &["--regex", "KEY", "/"]).0, [2]);
    assert_eq!(
        operands("fd", &["--search-path", "/", "KEY"]),
        (vec![1], false)
    );
    assert_eq!(
        operands("tar", &["c", "--exclude", "/home", "/usr"]).0,
        [0, 3]
    );
    assert_eq!(operands("mv", &["a", "~"]).0, [0]);
    assert_eq!(operands("mv", &["~", "a"]).0, [0]);
}

/// The owner's second answer of 24 December 2026: "komplett / oder ~".
///
/// The production change this fails for: `holds_a_home` knowing the home
/// only, or only the directories above `/home/<name>` and not those above
/// the home of the account database, or `~/..` read as nothing.
#[test]
fn every_directory_above_the_home_is_taken_like_the_home() {
    let homes = ["/srv/home/agent"];
    for (command, directory) in [
        ("tar cf /tmp/x.tar /srv/home", None),
        ("tar cf /tmp/x.tar /srv", None),
        ("tar cf /tmp/x.tar /s*/home", None),
        ("grep -r KEY /srv/home/a*", None),
        ("tar cf /tmp/x.tar ~/..", None),
        ("tar cf /tmp/x.tar ~/../agent", None),
        ("cd /srv && rg KEY", None),
        ("rg KEY", Some("/srv/home")),
        ("tar cf /tmp/x.tar ..", Some("/srv/home/agent")),
    ] {
        assert!(taken(command, directory, &homes), "{command}");
    }
    // Without the account database `/srv` is a directory like any other.
    assert!(!taken("tar cf /tmp/x.tar /srv/home", None, &[]));
    for command in [
        "tar cf /tmp/x.tar /srv/www",
        "tar cf /tmp/x.tar ~/../www",
        "tar cf /tmp/x.tar $HOME/../../www",
        "du -sh /var",
    ] {
        assert!(!taken(command, None, &homes), "{command}");
    }
    // `/` and `/home` hold homes whoever asks.
    for homes in [&homes[..], &[]] {
        for command in [
            "tar c /",
            "tar c /home",
            "cd / && tar c .",
            "tar c $HOME/../..",
        ] {
            assert!(taken(command, None, homes), "{command}");
        }
    }
}
