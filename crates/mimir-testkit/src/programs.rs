//! The programs the tests need and how each is found: one list
//! (`ci/test-programs.txt`), read here and by `ci/check.sh` (through
//! `ci/test-programs.sh`), with one rule.
//!
//! Before this module the check asked `command -v sshd` in the PATH of its
//! caller while the tests asked for `/usr/sbin/sshd`, and the check knew a
//! `python3` the tests would not take (finding TQ-2): it called a machine
//! complete on which whole test programs did nothing. Now a test asks
//! [`need`], which says a skip through [`crate::skip`] when the program is
//! not found, and the check asks the same list by the same rule. A test
//! below asks both and compares.

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock, PoisonError};

/// The list, as it stands in the repository when the tests are built.
const LIST: &str = include_str!("../../../ci/test-programs.txt");

/// One line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    /// How the tests call it: `sshd`, `python3`.
    pub name: &'static str,
    /// Whether a machine must have it for its check to count as whole.
    pub class: Class,
    /// The package of Debian 12 that brings it.
    pub package: &'static str,
    /// The absolute paths it is looked for at, in this order; empty when
    /// it is looked for in `PATH`.
    pub places: Vec<&'static str>,
    /// A line for `/bin/sh -c` that must end with 0 for a place to count;
    /// empty when being there is enough.
    pub check: &'static str,
}

/// What a missing program means for a check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// A test that misses it says a skip; the check is `partial`.
    Required,
    /// A test that misses it says "not proven"; the check stays `whole`
    /// and names it. The login shells a host may have.
    Extra,
}

/// Every program of the list.
///
/// # Panics
///
/// When a line of the list has another form than the head of the file
/// says.
pub fn list() -> Vec<Program> {
    LIST.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let fields: Vec<&str> = line.splitn(5, '|').map(str::trim).collect();
            let [name, class, package, places, check] = fields[..] else {
                panic!("ci/test-programs.txt: not five fields: {line}");
            };
            let class = match class {
                "required" => Class::Required,
                "extra" => Class::Extra,
                _ => panic!("ci/test-programs.txt: a class that is neither: {line}"),
            };
            assert!(
                !name.is_empty() && !package.is_empty() && !places.is_empty(),
                "ci/test-programs.txt: an empty field: {line}"
            );
            let places: Vec<&str> = if places == "PATH" {
                Vec::new()
            } else {
                places.split_whitespace().collect()
            };
            assert!(
                places.iter().all(|place| place.starts_with('/')),
                "ci/test-programs.txt: a place that is no absolute path: {line}"
            );
            Program {
                name,
                class,
                package,
                places,
                check,
            }
        })
        .collect()
}

/// The line of this program.
///
/// # Panics
///
/// When the list does not name it: a test may only need what the list
/// names, or the check and CI would not know of it.
pub fn named(name: &str) -> Program {
    list()
        .into_iter()
        .find(|program| program.name == name)
        .unwrap_or_else(|| panic!("ci/test-programs.txt does not name {name}: add it there"))
}

/// Where this program is on this machine, by the rule of the list; `None`
/// when it is not installed or its check fails. Asked once for each
/// program in a run.
///
/// # Panics
///
/// When the list does not name the program.
pub fn find(name: &str) -> Option<PathBuf> {
    static FOUND: OnceLock<Mutex<HashMap<String, Option<PathBuf>>>> = OnceLock::new();
    let found = FOUND.get_or_init(Mutex::default);
    let mut found = found.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(known) = found.get(name) {
        return known.clone();
    }
    let program = named(name);
    let at = candidates(&program)
        .into_iter()
        .find(|place| is_program(place, program.check));
    found.insert(name.to_owned(), at.clone());
    at
}

/// [`find`], and a skip said through [`crate::skip`] where the program is
/// missing ([`crate::skip::not_proven`] for one of the class `extra`): the
/// test that asked returns on `None`.
///
/// # Panics
///
/// As [`find`], and as [`crate::skip`] where a skip is a failure.
#[track_caller]
pub fn need(name: &str) -> Option<PathBuf> {
    let found = find(name);
    if found.is_none() {
        say_missing(name);
    }
    found
}

/// The skip of a missing program, by its class.
#[track_caller]
fn say_missing(name: &str) {
    match named(name).class {
        Class::Required => crate::skip(&missing(name)),
        Class::Extra => crate::skip::not_proven(&missing(name)),
    }
}

/// Whether all of these are there. Every missing one is said as a skip of
/// its own, so the log names each.
///
/// # Panics
///
/// As [`need`].
#[track_caller]
pub fn need_all(names: &[&str]) -> bool {
    let mut all = true;
    for name in names {
        if find(name).is_none() {
            say_missing(name);
            all = false;
        }
    }
    all
}

/// How many processes run with this word on their command line: for a test that
/// starts one with a word nobody else has.
///
/// # Panics
///
/// When `/proc` cannot be read.
pub fn running_with(word: &str) -> usize {
    std::fs::read_dir("/proc")
        .expect("/proc")
        .flatten()
        .filter_map(|entry| std::fs::read(entry.path().join("cmdline")).ok())
        .filter(|line| {
            line.split(|byte| *byte == 0)
                .any(|one| one == word.as_bytes())
        })
        .count()
}

/// The words of a skip for this program.
pub fn missing(name: &str) -> String {
    format!(
        "{name} is not installed (Debian package {})",
        named(name).package
    )
}

/// The places to look at, in order.
fn candidates(program: &Program) -> Vec<PathBuf> {
    if !program.places.is_empty() {
        return program.places.iter().map(PathBuf::from).collect();
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        // As ci/test-programs.sh: a directory that is not absolute means
        // another place for every caller, and counts for none.
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join(program.name))
        .collect()
}

/// Whether this file is the program: there, to be run, and its check (if
/// it has one) ends with 0.
fn is_program(place: &Path, check: &str) -> bool {
    let runs = std::fs::metadata(place)
        .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0);
    if !runs || check.is_empty() {
        return runs;
    }
    Command::new("/bin/sh")
        .args(["-c", check, "probe"])
        .arg(place)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list is read whole, and no program stands in it twice.
    ///
    /// Fails if a line is dropped silently: the floor is the number of
    /// programs the list had when this was written.
    #[test]
    fn the_list_is_read_and_names_every_program_once() {
        let programs = list();
        assert!(programs.len() >= 26, "{}", programs.len());
        let mut names: Vec<&str> = programs.iter().map(|program| program.name).collect();
        names.sort_unstable();
        let all = names.len();
        names.dedup();
        assert_eq!(names.len(), all, "a program stands in the list twice");
        let sshd = named("sshd");
        assert_eq!(sshd.package, "openssh-server");
        assert_eq!(sshd.class, Class::Required);
        // The login shells a machine need not have, and no other program.
        let extra: Vec<&str> = programs
            .iter()
            .filter(|program| program.class == Class::Extra)
            .map(|program| program.name)
            .collect();
        assert_eq!(extra, ["zsh", "fish", "csh", "tcsh", "ksh", "mksh"]);
        assert_eq!(sshd.places, ["/usr/sbin/sshd", "/usr/bin/sshd"]);
        assert!(named("ssh").places.is_empty());
        assert!(named("python3")
            .check
            .contains("import _signal, json, re, socket"));
    }

    /// CI installs `ci/debian12-packages.txt`: every package the list
    /// names stands there, so a machine set up from that file skips
    /// nothing (finding TQ-1).
    ///
    /// Fails if a program is added to the list and its package is not
    /// added to the packages of CI.
    #[test]
    fn every_package_of_the_list_is_installed_by_ci() {
        let installed: Vec<&str> = include_str!("../../../ci/debian12-packages.txt")
            .lines()
            .map(str::trim)
            .collect();
        for program in list() {
            assert!(
                installed.contains(&program.package),
                "ci/debian12-packages.txt lacks {} (for {})",
                program.package,
                program.name
            );
        }
    }

    /// The check and the tests find the same: `ci/test-programs.sh found`
    /// (what `ci/check.sh` sources) names for every program the path
    /// [`find`] gives, or nothing where it gives none (finding TQ-2).
    ///
    /// Fails if one side looks at another place or runs another check, for
    /// example with `command -v` back in the script.
    #[test]
    fn the_check_and_the_tests_find_the_same_programs() {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ci/test-programs.sh");
        let output = Command::new("/bin/bash")
            .arg("-p")
            .arg(script)
            .arg("found")
            .stdin(Stdio::null())
            .output()
            .expect("bash runs");
        assert!(output.status.success(), "{output:?}");
        let said = String::from_utf8(output.stdout).expect("text");
        let by_the_shell: Vec<(&str, &str)> = said
            .lines()
            .map(|line| line.split_once('\t').expect("a name and a path"))
            .collect();
        let by_the_tests: Vec<(String, String)> = list()
            .iter()
            .map(|program| {
                let at = find(program.name)
                    .map(|path| path.to_string_lossy().into_owned())
                    .unwrap_or_default();
                (program.name.to_owned(), at)
            })
            .collect();
        assert_eq!(by_the_shell.len(), by_the_tests.len());
        for ((name, path), (expected_name, expected_path)) in by_the_shell.iter().zip(&by_the_tests)
        {
            assert_eq!(
                (*name, *path),
                (expected_name.as_str(), expected_path.as_str())
            );
        }
    }
}
