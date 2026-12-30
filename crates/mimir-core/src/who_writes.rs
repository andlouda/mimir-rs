//! Whether the user could put another file at a path (`docs/SPEC.md`,
//! "Laufzeit eines Panes"; findings A1, A2 and A4 of the review of 30
//! December 2026). What Mimir starts from such a place is what some program
//! of the user laid there last.
//!
//! **Never judged by the mode of the moment** (finding N5): whoever owns a
//! file or a directory changes its mode whenever they like, also from inside
//! a box. An own directory that nobody may write into right now is one a
//! program of the user writes into in a moment.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use rustix::fs::Access;

/// Whether this user can make, rename and remove entries of a directory, now
/// or after a `chmod` of their own.
pub(crate) fn can_change(directory: &Path) -> bool {
    is_open_to_the_user(directory, Access::WRITE_OK | Access::EXEC_OK)
}

/// Whether the system lets the user do this with it, or it is theirs. The
/// system is asked, so rights beyond the mode count too. What is there and
/// cannot be looked at counts as theirs.
pub(crate) fn is_open_to_the_user(path: &Path, access: Access) -> bool {
    if rustix::fs::access(path, access).is_ok() {
        return true;
    }
    match std::fs::metadata(path) {
        Ok(about) => about.uid() == crate::own_user(),
        Err(error) => !matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory),
    }
}

/// Whether the user can put another file at this path: they can change the
/// file, or one of the directories above it. Judged for the path as it is;
/// whoever asks resolves its links first ([`user_can_replace`]).
fn replaceable(path: &Path, can_change: &dyn Fn(&Path) -> bool, file: bool) -> bool {
    file || path.ancestors().skip(1).any(can_change)
}

/// The same for a path on this machine, with its links resolved. The links
/// themselves count too: whoever can lay one elsewhere replaces what it leads
/// to. A path that leads nowhere can be anything: yes.
pub fn user_can_replace(path: &Path) -> bool {
    let Ok(whole) = std::fs::canonicalize(path) else {
        return true;
    };
    let file = is_open_to_the_user(&whole, Access::WRITE_OK);
    replaceable(&whole, &can_change, file) || replaceable(path, &can_change, false)
}

/// The most links that are followed on one way, as the kernel has it.
const MOST_LINKS: usize = 40;

/// Every link that is followed on the way to `path`, the last name among
/// them, in the order they are followed. Each is named by the directory it
/// really lies in: no link is left in front of it. What cannot be read is
/// taken for no link; whoever opens the place then fails at it.
pub(crate) fn links_to(path: &Path) -> Vec<PathBuf> {
    let mut links = Vec::new();
    let mut here = PathBuf::from("/");
    let mut left = names_of(path);
    while let Some(name) = left.pop_front() {
        if name == ".." {
            here.pop();
            continue;
        }
        let next = here.join(name);
        let Ok(target) = std::fs::read_link(&next) else {
            here = next;
            continue;
        };
        links.push(next);
        if links.len() == MOST_LINKS {
            break;
        }
        if target.is_absolute() {
            here = PathBuf::from("/");
        }
        let mut names = names_of(&target);
        names.append(&mut left);
        left = names;
    }
    links
}

/// The names of a path, one below the other; `..` is one of them.
fn names_of(path: &Path) -> VecDeque<OsString> {
    let named = |part: &Component<'_>| matches!(part, Component::Normal(_) | Component::ParentDir);
    path.components()
        .filter(named)
        .map(|part| part.as_os_str().to_owned())
        .collect()
}

/// The first link on the way to `path` that the user could lay somewhere else.
/// No box can hold one: a link is an entry of its directory, and that
/// directory stays the user's to write in (findings N2 and N6).
pub fn link_the_user_can_move(path: &Path) -> Option<PathBuf> {
    links_to(path)
        .into_iter()
        .find(|link| link.parent().is_some_and(can_change))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fails if a link behind another one is missed, if one is named by a
    /// path that leads over a link itself, or if a circle is walked for ever.
    #[test]
    fn every_link_on_the_way_is_found_where_it_really_lies() {
        use std::os::unix::fs::symlink;
        let place = tempfile::tempdir().unwrap();
        let place = std::fs::canonicalize(place.path()).unwrap();
        std::fs::create_dir_all(place.join("real/deep")).unwrap();
        symlink("real", place.join("first")).unwrap();
        symlink("../real/deep", place.join("real/second")).unwrap();
        let way = place.join("first/second/file");
        let links = [place.join("first"), place.join("real/second")];
        assert_eq!(links_to(&way), links);
        assert_eq!(link_the_user_can_move(&way), Some(links[0].clone()));
        assert!(links_to(&place.join("real/deep/nothing/there")).is_empty());
        symlink("circle", place.join("circle")).unwrap();
        assert_eq!(links_to(&place.join("circle/x")).len(), MOST_LINKS);
        // One that is not the user's is found, and is none they can move.
        let system = Path::new("/proc/self");
        assert_eq!(links_to(system), [system]);
        let root = crate::own_user() == 0;
        assert_eq!(link_the_user_can_move(system).is_some(), root);
    }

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
        assert!(replaceable(
            system,
            &|one: &Path| one == Path::new("/usr"),
            false
        ));
        // The file itself, in a directory of the administrator's.
        assert!(replaceable(system, &nothing, true));
        // That something can be made in the place itself says nothing of it.
        assert!(!replaceable(system, &|one: &Path| one == system, false));
    }

    /// Finding N5. Fails if the mode of the moment decides: a file or a
    /// directory of the user's own that is closed to writing now.
    #[test]
    fn what_the_user_owns_is_theirs_to_change_whatever_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        let place = tempfile::tempdir().unwrap();
        let own = place.path().join("own");
        std::fs::create_dir(&own).unwrap();
        let file = own.join("file");
        std::fs::write(&file, "x").unwrap();
        let mode = |path: &Path, mode: u32| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        mode(&file, 0o444);
        mode(&own, 0o500);
        let closed = can_change(&own) && is_open_to_the_user(&file, Access::WRITE_OK);
        mode(&own, 0o700);
        assert!(closed);
        // What is somebody else's stays so, and nothing is nobody's.
        assert_eq!(can_change(Path::new("/")), crate::own_user() == 0);
        assert!(!can_change(&own.join("nothing")));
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
