//! Files are written whole and beside each other's way (`docs/SPEC.md`,
//! "Zwei Mimir nebeneinander"): of two writers at the same moment each
//! leaves a whole file, and no code of the workspace writes a file in
//! another way.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};

use mimir_core::whole_file;

fn names_in(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn two_writes_of_one_file_never_share_the_file_beside_it() {
    let file = Path::new("/state/mimir/geometry.json");
    let one = whole_file::beside(file).unwrap();
    let two = whole_file::beside(file).unwrap();

    assert_ne!(one, two);
    for beside in [&one, &two] {
        assert_eq!(beside.parent(), file.parent());
        let name = beside.file_name().unwrap().to_str().unwrap();
        // The settings page counts it to the place of the file by this.
        assert!(name.starts_with("geometry.json."), "{name}");
        assert!(name.ends_with(whole_file::BESIDE_ENDING), "{name}");
    }
}

#[test]
fn writers_at_the_same_moment_all_succeed_and_leave_one_whole_file() {
    let place = tempfile::tempdir().unwrap();
    let file = place.path().join("geometry.json");
    let contents: Vec<Vec<u8>> = (0_u8..4).map(|n| vec![b'a' + n; 200_000]).collect();
    let start = Arc::new(Barrier::new(contents.len()));
    let writers: Vec<_> = contents
        .iter()
        .cloned()
        .map(|content| {
            let (file, start) = (file.clone(), Arc::clone(&start));
            std::thread::spawn(move || {
                start.wait();
                for _ in 0..10 {
                    // With one shared name a writer finds its file renamed
                    // away under it, and this fails.
                    whole_file::write(&file, &content).expect("written");
                }
            })
        })
        .collect();
    for writer in writers {
        writer.join().unwrap();
    }

    let left = std::fs::read(&file).unwrap();
    assert!(
        contents.contains(&left),
        "a mixture of {} bytes",
        left.len()
    );
    assert_eq!(names_in(place.path()), ["geometry.json"]);
    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn a_write_that_fails_leaves_the_place_as_it_was_and_nothing_beside_it() {
    let place = tempfile::tempdir().unwrap();
    // A directory with something in it: no file can be renamed over it.
    let file = place.path().join("taken");
    std::fs::create_dir(&file).unwrap();
    std::fs::write(file.join("inside"), b"x").unwrap();

    assert!(whole_file::write(&file, b"new").is_err());

    assert_eq!(names_in(place.path()), ["taken"]);
    assert_eq!(names_in(&file), ["inside"]);
}

/// Finding R28 of the seventh review: what a killed run left was never
/// removed. Fails if `sweep` does not reach the directories of the kinds, or
/// takes anything that is not such a leftover.
#[test]
fn what_a_killed_run_left_goes_and_nothing_else() {
    let place = tempfile::tempdir().unwrap();
    let root = place.path().join("data");
    let deep = root.join("kind").join("deeper");
    std::fs::create_dir_all(&deep).unwrap();
    let hex = "0a".repeat(16);
    let leftover = format!("a.json.{hex}.new");
    let stays = [
        "a.json".to_owned(),
        "a.json.new".to_owned(),
        format!("a.json.{hex}"),
        format!("a.json.{}.new", hex.to_uppercase()),
        format!(".{hex}.new"),
    ];
    for directory in [&root, &root.join("kind"), &deep] {
        for name in stays.iter().chain([&leftover]) {
            std::fs::write(directory.join(name), b"x").unwrap();
        }
    }
    // A link of such a name: neither followed nor removed.
    let link = root.join(format!("b.json.{hex}.new"));
    std::os::unix::fs::symlink(root.join("a.json"), &link).unwrap();

    // Somebody may be writing them right now.
    assert_eq!(whole_file::sweep(&root, whole_file::LEFTOVER_AGE), 0);
    assert_eq!(whole_file::sweep(&root, std::time::Duration::ZERO), 2);

    for directory in [&root, &root.join("kind")] {
        assert!(!directory.join(&leftover).exists());
        for name in &stays {
            assert!(directory.join(name).exists(), "{name}");
        }
    }
    assert!(deep.join(&leftover).exists(), "no deeper than the kinds");
    assert!(link.symlink_metadata().is_ok());
}

/// Every source file of the workspace, tests of their own left out.
fn sources() -> Vec<PathBuf> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut found = Vec::new();
    let mut waiting: Vec<PathBuf> = std::fs::read_dir(crates)
        .unwrap()
        .map(|entry| entry.unwrap().path().join("src"))
        .filter(|path| path.is_dir())
        .collect();
    while let Some(directory) = waiting.pop() {
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                waiting.push(path);
            } else if path.extension().is_some_and(|ending| ending == "rs") {
                found.push(path);
            }
        }
    }
    found
}

/// Whoever renames a file here either moves one that is whole (a log that
/// is rotated, an old file put aside) or writes several files in one step
/// with random names of its own. A new name on this list needs the same
/// reason; everything else writes with `whole_file::write`.
#[test]
fn no_source_writes_beside_and_renames_in_a_way_of_its_own() {
    const RENAME_FOR_A_REASON: [&str; 7] = [
        // The way itself.
        "whole_file.rs",
        // Rotates its files.
        "audit.rs",
        "record.rs",
        // Writes the backup and the new file with the log in between.
        "claude_hooks.rs",
        // The vault: names and leftovers are part of its format.
        "secrets.rs",
        // Puts a file of before aside once it was taken over.
        "session_list.rs",
        // The installer: between directories that are held open, several
        // files in one change (`installer/way.rs`).
        "way.rs",
    ];
    let mut others = Vec::new();
    for source in sources() {
        let name = source.file_name().unwrap().to_str().unwrap().to_owned();
        let text = std::fs::read_to_string(&source).unwrap();
        assert!(
            !text.contains("push(\".new\")"),
            "{name} makes a fixed name beside a file"
        );
        let renames = ["fs::rename(", "renameat(", "renameat_with("]
            .iter()
            .any(|call| text.contains(call));
        // A file of tests beside its module writes nothing of the user's.
        let of_tests = name.ends_with("_tests.rs");
        let has_a_reason = of_tests || RENAME_FOR_A_REASON.contains(&name.as_str());
        if renames && !has_a_reason {
            others.push(name);
        }
    }
    assert!(
        others.is_empty(),
        "these rename files themselves: {others:?}"
    );
}
