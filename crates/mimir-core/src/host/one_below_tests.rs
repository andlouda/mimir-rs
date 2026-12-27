//! The files one directory below a directory of this machine, against
//! directories on the disk made for each test. Above each test stands the
//! line of `one_below.rs` to revert to see it fail.

use std::collections::BTreeSet;
use std::os::unix::fs::symlink;
use std::path::Path;

use super::*;

fn names(path: &[&str]) -> Vec<String> {
    path.iter().map(|name| (*name).to_owned()).collect()
}

/// What was listed, as `directory/file`, sorted.
fn listed(home: &Path, path: &[&str]) -> BTreeSet<String> {
    list_one_below(home, &names(path))
        .expect("a listing")
        .into_iter()
        .map(|found| format!("{}/{}", found.directory, found.file.name))
        .collect()
}

fn set(entries: &[&str]) -> BTreeSet<String> {
    entries.iter().map(|entry| (*entry).to_owned()).collect()
}

// Fails if the inner loop of `list_one_below` is taken away (nothing is
// listed), or if `FileBelow::directory` is filled with anything but the
// name of the directory the file is in.
#[test]
fn the_files_of_every_directory_below_are_listed_with_their_directory() {
    let home = tempfile::tempdir().unwrap();
    let projects = home.path().join(".claude/projects");
    std::fs::create_dir_all(projects.join("-srv-work")).unwrap();
    std::fs::create_dir_all(projects.join("-home-u-proj")).unwrap();
    std::fs::create_dir_all(projects.join("empty")).unwrap();
    std::fs::write(projects.join("-srv-work/one.jsonl"), b"12345").unwrap();
    std::fs::write(projects.join("-srv-work/two.jsonl"), b"").unwrap();
    std::fs::write(projects.join("-home-u-proj/three.jsonl"), b"x").unwrap();

    let found = list_one_below(home.path(), &names(&[".claude", "projects"])).unwrap();

    assert_eq!(found.len(), 3, "{found:?}");
    let one = found
        .iter()
        .find(|found| found.file.name == "one.jsonl")
        .expect("one.jsonl");
    assert_eq!(one.directory, "-srv-work");
    assert_eq!(one.file.size, 5);
    assert!(one.file.modified_ms > 0);
    assert_eq!(
        listed(home.path(), &[".claude", "projects"]),
        set(&[
            "-home-u-proj/three.jsonl",
            "-srv-work/one.jsonl",
            "-srv-work/two.jsonl",
        ])
    );
}

// Fails if `list_one_below` lists what `metadata.is_dir()` or
// `metadata.is_file()` keeps out (drop either check), or goes deeper than
// one directory.
#[test]
fn only_regular_files_exactly_one_directory_below_are_listed() {
    let home = tempfile::tempdir().unwrap();
    let projects = home.path().join("projects");
    std::fs::create_dir_all(projects.join("a/deeper")).unwrap();
    // A file beside the directories, one a level too deep, and a directory
    // that has the name of a session.
    std::fs::write(projects.join("top.jsonl"), b"x").unwrap();
    std::fs::write(projects.join("a/deeper/deep.jsonl"), b"x").unwrap();
    std::fs::create_dir_all(projects.join("a/directory.jsonl")).unwrap();
    std::fs::write(projects.join("a/real.jsonl"), b"x").unwrap();

    assert_eq!(listed(home.path(), &["projects"]), set(&["a/real.jsonl"]));
}

// Fails if `list_one_below` reads `std::fs::metadata(entry.path())` instead
// of `entry.metadata()` (which follows a link), for the directories or for
// the files.
#[test]
fn no_link_is_followed_out_of_the_directory() {
    let home = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    // A place outside the home with a file that is nobody's to list
    // through Mimir.
    std::fs::create_dir_all(outside.path().join("project")).unwrap();
    std::fs::write(outside.path().join("project/secret.jsonl"), b"x").unwrap();
    std::fs::write(outside.path().join("lone.jsonl"), b"x").unwrap();

    let projects = home.path().join("projects");
    std::fs::create_dir_all(projects.join("real")).unwrap();
    std::fs::write(projects.join("real/mine.jsonl"), b"x").unwrap();
    // A project directory that is a link, and a file that is one.
    symlink(outside.path().join("project"), projects.join("linked")).unwrap();
    symlink(
        outside.path().join("lone.jsonl"),
        projects.join("real/link.jsonl"),
    )
    .unwrap();

    assert_eq!(
        listed(home.path(), &["projects"]),
        set(&["real/mine.jsonl"])
    );

    // The directory itself is a link, or lies below one: it leads nowhere.
    symlink(outside.path(), home.path().join("elsewhere")).unwrap();
    assert_eq!(listed(home.path(), &["elsewhere"]), set(&[]));
    symlink(&projects, home.path().join("again")).unwrap();
    assert_eq!(listed(home.path(), &["again"]), set(&[]));
}

// Fails if `list_one_below` drops either `plain_name` check: a name that
// means something to a shell or leads out of a directory would go on as
// data to whoever shows or asks for it.
#[test]
fn a_name_that_is_not_plain_is_not_listed() {
    let home = tempfile::tempdir().unwrap();
    let projects = home.path().join("projects");
    std::fs::create_dir_all(projects.join("plain")).unwrap();
    std::fs::write(projects.join("plain/good.jsonl"), b"x").unwrap();
    for hostile in [
        "a b.jsonl",
        "a;reboot.jsonl",
        "$(id).jsonl",
        "`id`.jsonl",
        "a\nb.jsonl",
        "a'b.jsonl",
        "ü.jsonl",
    ] {
        std::fs::write(projects.join("plain").join(hostile), b"x").unwrap();
    }
    for hostile in ["with blank", "a;b", "$(id)", "line\nbreak"] {
        std::fs::create_dir_all(projects.join(hostile)).unwrap();
        std::fs::write(projects.join(hostile).join("inside.jsonl"), b"x").unwrap();
    }

    assert_eq!(
        listed(home.path(), &["projects"]),
        set(&["plain/good.jsonl"])
    );
}

// Fails if `below(home, names)?` is replaced by joining the names, or if
// the check `found.is_dir()` goes.
#[test]
fn a_path_that_leads_to_no_directory_lists_nothing() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("file"), b"x").unwrap();

    assert_eq!(listed(home.path(), &["missing"]), set(&[]));
    assert_eq!(listed(home.path(), &["missing", "below"]), set(&[]));
    assert_eq!(listed(home.path(), &["file"]), set(&[]));
    assert_eq!(listed(home.path(), &["file", "below"]), set(&[]));
}

// Fails if `list_one_below` loses `files.truncate(MAX_LISTED_FILES)` (a
// directory tree of any size would be handed on whole), or cuts before it
// puts the files in order (put the `truncate` before the `sort_by_key`, or
// stop at the bound inside the loop): the newest files would be among the
// ones lost (finding RS-7).
#[test]
fn the_newest_files_are_the_ones_listed_however_many_there_are() {
    let home = tempfile::tempdir().unwrap();
    let projects = home.path().join("projects");
    let half = MAX_LISTED_FILES / 2 + 3;
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
    for project in ["a", "b"] {
        std::fs::create_dir_all(projects.join(project)).unwrap();
        for number in 0..half {
            let path = projects.join(project).join(format!("{number}.jsonl"));
            let file = std::fs::File::create(&path).unwrap();
            file.set_modified(old).unwrap();
        }
    }
    // Made last and changed last, in a directory of its own: whichever
    // order the system lists in, it is found after the bound would have
    // been reached, or before; it has to be the first either way.
    for project in ["0-newest", "z-newest"] {
        std::fs::create_dir_all(projects.join(project)).unwrap();
        std::fs::write(projects.join(project).join("new.jsonl"), b"x").unwrap();
    }

    let found = list_one_below(home.path(), &names(&["projects"])).unwrap();

    assert_eq!(found.len(), MAX_LISTED_FILES);
    let first: BTreeSet<&str> = found[..2]
        .iter()
        .map(|found| found.directory.as_str())
        .collect();
    assert_eq!(first, ["0-newest", "z-newest"].into_iter().collect());
    assert!(found
        .windows(2)
        .all(|pair| pair[0].file.modified_ms >= pair[1].file.modified_ms));
}

// Fails if `same_directory` in `one_below.rs` takes a link for the
// directory (use `std::fs::metadata` in the place of `symlink_metadata`),
// or stops comparing device and number (finding RS-12).
#[test]
fn a_name_that_stands_for_another_directory_by_now_is_not_the_same() {
    let home = tempfile::tempdir().unwrap();
    let real = home.path().join("real");
    let other = home.path().join("other");
    std::fs::create_dir(&real).unwrap();
    std::fs::create_dir(&other).unwrap();
    let looked_at = std::fs::symlink_metadata(&real).unwrap();

    assert!(same_directory(&real, &looked_at));
    // Another directory, a link to the very directory, a name that is gone.
    assert!(!same_directory(&other, &looked_at));
    let link = home.path().join("link");
    symlink(&real, &link).unwrap();
    assert!(!same_directory(&link, &looked_at));
    assert!(!same_directory(&home.path().join("gone"), &looked_at));
}
