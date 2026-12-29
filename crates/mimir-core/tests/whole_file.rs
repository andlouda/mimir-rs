//! Files are written whole and beside each other's way (`docs/SPEC.md`,
//! "Zwei Mimir nebeneinander"): of two writers at the same moment each
//! leaves a whole file, and no code of the workspace writes a file in
//! another way.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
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

/// Whoever renames a file here either moves one that is whole (a log that
/// is rotated, an old file put aside) or writes several files in one step
/// with random names of its own. A new name on this list needs the same
/// reason; everything else writes with `whole_file::write`.
///
/// The production code of every crate is read, and a module with a reason
/// is told by its place in its crate (its file, and the directory of its
/// name once it is split), not by the name of a file alone (finding TQ-5:
/// every `record.rs`, `way.rs` or `audit.rs` anywhere was let through,
/// and `mimir-hook/src/record.rs` is one). To see it fail: write
/// `std::fs::rename(&from, &to)?;` into `mimir-hook/src/record.rs`.
#[test]
fn no_source_writes_beside_and_renames_in_a_way_of_its_own() {
    use mimir_testkit::sources::{production_sources, program_crates, AtLeast};
    const RENAME_FOR_A_REASON: [&str; 9] = [
        // The way itself.
        "mimir-core/src/whole_file",
        // Puts the draft of a yes in the place of its entry: the rename has to
        // fail if a "no" took the draft away.
        "mimir-core/src/store/prepared",
        // Rotates its files.
        "mimir-core/src/audit",
        "mimir-core/src/record",
        // Writes the backup and the new file with the log in between.
        "mimir-core/src/claude_hooks",
        // The vault: names and leftovers are part of its format.
        "mimir-core/src/secrets",
        // Puts a file of before aside once it was taken over.
        "mimir-ui/src/session_list",
        // The empty file of a run, whose name is all it says: renamed while
        // it is held, also on a disk that is full.
        "mimir-core/src/isolated_panes/all_runs",
        // The installer: between directories that are held open, several
        // files in one change.
        "mimir-core/src/installer/way",
    ];
    let crates = program_crates();
    let crates: Vec<&str> = crates.iter().map(String::as_str).collect();
    let sources = production_sources(
        &crates,
        AtLeast {
            files: 190,
            bytes: 2_300_000,
        },
    );
    let mut others = Vec::new();
    let mut with_a_reason = 0;
    for source in &sources {
        assert!(
            !source.code.contains("push(\".new\")"),
            "{} makes a fixed name beside a file",
            source.name
        );
        let has_a_reason = RENAME_FOR_A_REASON.iter().any(|module| {
            source.name == format!("{module}.rs") || source.name.starts_with(&format!("{module}/"))
        });
        for (number, line) in source.lines() {
            let renames = ["fs::rename(", "renameat(", "renameat_with("]
                .iter()
                .any(|call| line.contains(call));
            if renames && has_a_reason {
                with_a_reason += 1;
            } else if renames {
                others.push(format!("{}:{number}", source.name));
            }
        }
    }
    assert!(
        others.is_empty(),
        "these rename files themselves: {others:?}"
    );
    // The words this looks for are still the ones the code uses: ten
    // renames with a reason when this was written.
    assert!(with_a_reason >= 7, "{with_a_reason}");
}
