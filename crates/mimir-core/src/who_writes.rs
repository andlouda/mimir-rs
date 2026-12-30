//! Whether the user could put another file at a path (`docs/SPEC.md`,
//! "Laufzeit eines Panes"; findings A1, A2 and A4 of the review of 30
//! December 2026). What Mimir starts from such a place is what some program
//! of the user laid there last.

use std::path::Path;

use rustix::fs::Access;

/// Whether this user makes, renames and removes entries of a directory: the
/// system is asked, so rights beyond the mode count too.
pub(crate) fn can_write(directory: &Path) -> bool {
    rustix::fs::access(directory, Access::WRITE_OK | Access::EXEC_OK).is_ok()
}

/// Whether the user can put another file at this path: they can write the
/// file, or into one of the directories above it. Judged for the path as it
/// is; whoever asks resolves its links first ([`user_can_replace`]).
fn replaceable(path: &Path, can_write: &dyn Fn(&Path) -> bool, file: bool) -> bool {
    file || path.ancestors().skip(1).any(can_write)
}

/// The same for a path on this machine, with its links resolved. The links
/// themselves count too: whoever can lay one elsewhere replaces what it leads
/// to. A path that leads nowhere can be anything: yes.
pub fn user_can_replace(path: &Path) -> bool {
    let Ok(whole) = std::fs::canonicalize(path) else {
        return true;
    };
    let file = rustix::fs::access(&whole, Access::WRITE_OK).is_ok();
    replaceable(&whole, &can_write, file) || replaceable(path, &can_write, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fails if only the directory of the file is looked at: whoever can
    /// write higher up moves that directory away.
    #[test]
    fn a_path_is_the_users_if_any_directory_above_it_is() {
        let home = |directory: &Path| directory.starts_with("/home/u");
        let nothing = |_: &Path| false;
        let mimir = Path::new("/home/u/.local/bin/mimir");
        assert!(replaceable(mimir, &home, false));
        let system = Path::new("/usr/bin/tmux");
        assert!(!replaceable(system, &home, false));
        assert!(replaceable(system, &|one: &Path| one == Path::new("/usr"), false));
        // The file itself, in a directory of the administrator's.
        assert!(replaceable(system, &nothing, true));
        // That something can be made in the place itself says nothing of it.
        assert!(!replaceable(system, &|one: &Path| one == system, false));
    }

    /// Fails if a path that is not there counts as safe, or a link that can be
    /// laid elsewhere.
    #[test]
    fn what_is_not_there_and_what_a_link_leads_to_can_be_replaced() {
        let place = tempfile::tempdir().unwrap();
        assert!(user_can_replace(&place.path().join("nothing")));
        let link = place.path().join("sh");
        std::os::unix::fs::symlink("/bin/sh", &link).unwrap();
        assert!(user_can_replace(&link));
    }
}
