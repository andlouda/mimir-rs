//! The directories a command can run in ([`super::Bases`]), counted by
//! what they are (finding K9 of the review of the second pass, 24
//! December 2026). The shared list `from_directory` holds every reader to
//! the commands themselves.

use super::*;

/// The directories known after these words, each command ended.
fn after(directory: &str, commands: &[&[&str]]) -> (Vec<String>, bool) {
    let mut bases = Bases::of(Some(directory));
    for words in commands {
        for word in *words {
            bases.read(word);
        }
        bases.end_of_command();
    }
    let known = bases.each().map(|(base, _)| base.to_owned()).collect();
    (known, bases.overflow)
}

/// The production change this fails for: comparing two directories by
/// how they are spelled (`normal`), letting `..` climb above the root or
/// take a home away, or taking `.` and empty parts for parts.
#[test]
fn a_path_is_read_as_cd_reads_it() {
    for (path, wanted) in [
        ("/a/b/../c", "/a/c"),
        ("/a/./b//c/", "/a/b/c"),
        ("/a/..", "/"),
        ("/..", "/"),
        ("/../../a", "/a"),
        ("/", "/"),
        ("~/.local/../x", "~/x"),
        ("~/..", "~/.."),
        ("~/../x", "~/../x"),
        ("$d/../x", "$d/../x"),
        ("/home/dev/project/../b", "/home/dev/b"),
    ] {
        assert_eq!(normal(path), wanted, "{path}");
    }
}

/// The production change this fails for: a new directory for every
/// spelling of one (four sibling directories ran over the bound), or a
/// relative `cd` no longer read from every directory known so far.
#[test]
fn sibling_directories_are_counted_once_each() {
    let (known, overflow) = after(
        "/p",
        &[
            &["cd", "a"],
            &["cd", "../b"],
            &["cd", "../c"],
            &["cd", "../d"],
        ],
    );
    assert!(!overflow, "{known:?}");
    assert_eq!(
        known,
        ["/p", "/p/a", "/b", "/p/b", "/c", "/p/c", "/d", "/p/d"]
    );
    // Each from every one before it: sixteen places, more than are kept.
    let (_, overflow) = after(
        "/p",
        &[&["cd", "a"], &["cd", "b"], &["cd", "c"], &["cd", "d"]],
    );
    assert!(overflow);
}

/// The production change this fails for: keeping the directory of `-C`
/// and its like beyond the command that names it, dropping one that `cd`
/// entered, or taking the number of `grep -C 3` for a directory.
#[test]
fn a_directory_behind_an_option_holds_for_its_own_command_only() {
    let mut bases = Bases::of(Some("/p"));
    for word in ["git", "-C", "a", "status"] {
        bases.read(word);
    }
    // While its command is read it is one the command runs in.
    assert_eq!(bases.each().count(), 2);
    bases.end_of_command();
    assert_eq!(
        bases.each().map(|(base, _)| base).collect::<Vec<_>>(),
        ["/p"]
    );

    let many: Vec<Vec<String>> = (0..12)
        .map(|number| vec!["make".to_owned(), format!("--directory=d{number}")])
        .collect();
    let mut bases = Bases::of(Some("/p"));
    for words in &many {
        for word in words {
            bases.read(word);
        }
        bases.end_of_command();
    }
    assert!(!bases.overflow);
    assert_eq!(bases.each().count(), 1);

    let (known, overflow) = after(
        "/p",
        &[
            &["grep", "-C", "3", "x", "src"],
            &["grep", "-C2", "x", "src"],
            &["cd", "a"],
            &["tar", "-C", "/t", "-xf", "x.tar"],
        ],
    );
    assert!(!overflow);
    assert_eq!(known, ["/p", "/p/a"]);
    // The directory of the event never goes, whoever names it again.
    let (known, _) = after("/p", &[&["git", "-C", "/p", "status"]]);
    assert_eq!(known, ["/p"]);
}
