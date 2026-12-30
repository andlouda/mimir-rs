//! The programs Mimir starts itself, outside every pane, by their whole path
//! (`docs/SPEC.md`, "Laufzeit eines Panes"; finding A2 of the review of 30
//! December 2026).
//!
//! `ps` and `git` are started again and again, and a name alone is looked up
//! on `PATH` each time: on many machines `~/.local/bin` stands there first,
//! and a file `ps` written into it, also from inside a box, would run without
//! a box within seconds. So each is looked up once in a run. Directories the
//! user cannot change come first, whatever `PATH` says about the order; one
//! that lies only in a directory of the user's is taken all the same, and the
//! page Settings names it.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use crate::who_writes::user_can_replace;

/// The helpers there are. A program with another name is not looked up here.
pub const NAMES: [&str; 7] = [
    "tmux",
    "ssh",
    "ssh-keygen",
    "git",
    "ps",
    // Open a link in the browser.
    "xdg-open",
    "gio",
];

/// Where a helper goes that was not found: a place only the administrator
/// writes. It cannot be started, and nobody can lay it there meanwhile.
const NOT_FOUND: &str = "/usr/bin";

static FOUND: Mutex<BTreeMap<String, PathBuf>> = Mutex::new(BTreeMap::new());

/// The whole path of a helper, as it was when it was first asked for.
pub fn path_of(name: &str) -> PathBuf {
    let mut found = FOUND.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(known) = found.get(name) {
        return known.clone();
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let here = look_up(name, &path, &is_a_program, &user_can_replace)
        .unwrap_or_else(|| Path::new(NOT_FOUND).join(name));
    found.insert(name.to_owned(), here.clone());
    here
}

/// Looks every helper up now: at the start, before a program runs in a pane.
/// Gives back those that are there and that the user could replace.
pub fn settle() -> Vec<PathBuf> {
    NAMES
        .iter()
        .map(|name| path_of(name))
        .filter(|path| path.exists() && user_can_replace(path))
        .collect()
}

/// The first place on `path` whose program the user cannot replace, else the
/// first place at all.
fn look_up(
    name: &str,
    path: &OsStr,
    is_a_program: &dyn Fn(&Path) -> bool,
    replaceable: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let all: Vec<PathBuf> = std::env::split_paths(path)
        // An empty or relative one is wherever Mimir happens to work.
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join(name))
        .filter(|program| is_a_program(program))
        .collect();
    let safe = all.iter().find(|program| !replaceable(program));
    safe.or(all.first()).cloned()
}

fn is_a_program(path: &Path) -> bool {
    path.is_file() && rustix::fs::access(path, rustix::fs::Access::EXEC_OK).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(path: &str, there: &[&str]) -> Option<PathBuf> {
        look_up(
            "ps",
            OsStr::new(path),
            &|program| there.iter().any(|one| Path::new(one) == program),
            &|program| program.starts_with("/home"),
        )
    }

    /// Fails if a program in a directory of the user's goes before one of the
    /// system, or if a relative directory is looked into.
    #[test]
    fn a_helper_of_the_system_goes_before_one_of_the_users() {
        let path = "/home/u/.local/bin:.::/usr/local/bin:/usr/bin";
        let both = ["/home/u/.local/bin/ps", "/usr/bin/ps", "./ps", "ps"];
        assert_eq!(found(path, &both), Some("/usr/bin/ps".into()));
        assert_eq!(
            found(path, &both[..1]),
            Some("/home/u/.local/bin/ps".into())
        );
        assert_eq!(found(path, &["./ps", "ps"]), None);
        assert_eq!(found("", &both), None);
    }

    /// Fails if a name is looked up anew each time, or if one that is nowhere
    /// is left to whoever lays it on `PATH` later.
    #[test]
    fn what_was_found_stays_and_what_was_not_cannot_be_laid_there() {
        assert_eq!(path_of("ps"), path_of("ps"));
        assert!(path_of("ps").is_absolute());
        let nowhere = path_of("mimir-test-no-such-program");
        assert_eq!(nowhere, Path::new("/usr/bin/mimir-test-no-such-program"));
    }

    /// Fails for a program that is started by its bare name in the core: write
    /// `let _ = tokio::process::Command::new("ps");` into `host.rs`.
    ///
    /// What it cannot see: a name in a variable. Those there are come from
    /// here (`TmuxServer`, `SshClient`, `CoreOptions::ssh_keygen`, the
    /// launchers of `open_link`), are the program of a pane, which runs in its
    /// box, or are started on a host (`TmuxCommand`).
    #[test]
    fn nothing_is_started_by_a_bare_name() {
        use mimir_testkit::sources::{production_sources, AtLeast};
        let floor = AtLeast {
            files: 90,
            bytes: 1_000_000,
        };
        let mut bare = Vec::new();
        for source in production_sources(&["mimir-core"], floor) {
            for (number, line) in source.lines() {
                for start in ["Command::new(\"", "PathBuf::from(\""] {
                    let Some((_, behind)) = line.split_once(start) else {
                        continue;
                    };
                    let name = behind.split('"').next().unwrap_or_default();
                    let started = start.starts_with("Command") && !name.starts_with('/');
                    if started || NAMES.contains(&name) {
                        bare.push(format!("{}:{number}: {line}", source.name));
                    }
                }
            }
        }
        assert!(bare.is_empty(), "{bare:#?}");
    }
}
