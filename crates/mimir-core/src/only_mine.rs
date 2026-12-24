//! Whether nobody but the user can change a file, on this machine: the one
//! rule for the settings of Claude Code (`docs/SPEC.md`, "Nur dort, wo
//! niemand sonst schreibt"; finding R12 of the seventh review). A host is
//! asked the same with [`ON_HOST`].
//!
//! The file, the directory it is in, and the directory above that one:
//!
//! - The file and its directory are the user's.
//! - No write bit for everybody. The directory above may have it where it is
//!   sticky (`/tmp`): there nobody can put another directory in the place of
//!   the user's.
//! - A write bit for the group only where the group provably has no other
//!   member ([`private_group`]). Its name says nothing: `git`, `deploy` and
//!   `www-data` are users with a group of the same name, and others in it.
//! - No access control list. It shows as bits of the group, and who is in it
//!   does not.

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// The same rule as functions of a shell on a host: `only_mine <path>` for a
/// file or a directory, `only_mine <path> above` for the directory above.
/// The owner is asked beside it (`[ -O … ]`), because it is refused with
/// other words. Globbing has to be off (`set -f`).
///
/// One line without a single quote or an exclamation mark, as every script
/// for a host. A `ls` of busybox or toybox does not show an access control
/// list, so a write bit of the group is never private there.
macro_rules! only_mine_on_host {
    () => {
        r#"private() { pg=$(printf "%s\n" "$pl" | tr -s " " | cut -d " " -f 4); [ "$pg" -ge 0 ] 2>/dev/null || return 1; case $(readlink -f "$(command -v ls)" 2>/dev/null) in ""|*busybox*|*toybox*) return 1;; esac; [ -r /etc/group ] && [ -r /etc/passwd ] || return 1; if [ -e /etc/nsswitch.conf ]; then [ -r /etc/nsswitch.conf ] || return 1; while read -r pk pr || [ -n "$pk" ]; do case $pk in passwd:*|group:*|initgroups:*) for pw in ${pk#*:} $pr; do case $pw in [#]*) break;; files|systemd|"["*) ;; *) return 1;; esac; done;; esac; done < /etc/nsswitch.conf; fi; pu=$(id -un); pi=$(id -u); pn=; while IFS=: read -r pa pb pc pe || [ -n "$pa" ]; do if [ "$pc" = "$pg" ]; then pn=1; case $pe in ""|"$pu") ;; *) return 1;; esac; fi; done < /etc/group; [ -n "$pn" ] || return 1; while IFS=: read -r pa pb pc pe pr || [ -n "$pa" ]; do if [ "$pe" = "$pg" ]; then [ "$pc" = "$pi" ] || return 1; fi; done < /etc/passwd; return 0; }; only_mine() { pl=$(LC_ALL=C ls -ldn -- "$1") || return 1; case ${pl%% *} in ??????????+*) return 1;; ?????????[tT]*) if [ "$2" = above ]; then return 0; fi;; esac; case ${pl%% *} in ????????w*) return 1;; ?????w*) private || return 1;; esac; return 0; }; "#
    };
}
pub(crate) use only_mine_on_host;

/// Who else could change it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The file or its directory belongs to another user.
    Foreign,
    /// Others may write to the file, its directory or the one above.
    OpenToOthers,
}

/// What says who is in a group on this system.
struct Accounts {
    /// `/etc/nsswitch.conf`; `None` on a system without one.
    nsswitch: Option<String>,
    group: String,
    passwd: String,
}

impl Accounts {
    fn read() -> io::Result<Self> {
        let nsswitch = match fs::read_to_string("/etc/nsswitch.conf") {
            Ok(text) => Some(text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        Ok(Self {
            nsswitch,
            group: fs::read_to_string("/etc/group")?,
            passwd: fs::read_to_string("/etc/passwd")?,
        })
    }

    /// Whether users and groups come from the two files alone. A directory
    /// service (`sss`, `ldap`, `winbind`) need not say who is in a group.
    fn in_files_alone(&self) -> bool {
        let Some(nsswitch) = &self.nsswitch else {
            return true;
        };
        nsswitch
            .lines()
            .filter_map(|line| line.split('#').next()?.split_once(':'))
            .filter(|(what, _)| ["passwd", "group", "initgroups"].contains(&what.trim()))
            .flat_map(|(_, sources)| sources.split_whitespace())
            .all(|source| source == "files" || source == "systemd" || source.starts_with('['))
    }

    /// Whether the group has nobody but this user, by its list and by the
    /// group each user has from the start.
    fn private_group(&self, group: u32, user: u32) -> bool {
        if !self.in_files_alone() {
            return false;
        }
        let number = |field: Option<&str>| field.and_then(|text| text.parse::<u32>().ok());
        let names: Vec<&str> = self
            .passwd
            .lines()
            .filter(|line| number(line.split(':').nth(2)) == Some(user))
            .filter_map(|line| line.split(':').next())
            .collect();
        let others_start_in_it = self.passwd.lines().any(|line| {
            number(line.split(':').nth(3)) == Some(group)
                && number(line.split(':').nth(2)) != Some(user)
        });
        let mut listed = self
            .group
            .lines()
            .filter(|line| number(line.split(':').nth(2)) == Some(group))
            .map(|line| line.split(':').nth(3).unwrap_or_default().trim())
            .peekable();
        // A group nobody lists is not known.
        listed.peek().is_some()
            && !others_start_in_it
            && listed.all(|members| {
                members
                    .split(',')
                    .all(|member| member.is_empty() || names.contains(&member))
            })
    }
}

/// Whether others may write to what has this mode and group.
fn open_to_others(mode: u32, group: u32, above: bool, private: impl Fn(u32) -> bool) -> bool {
    if above && mode & 0o1000 != 0 {
        return false;
    }
    mode & 0o002 != 0 || (mode & 0o020 != 0 && !private(group))
}

/// Whether the path has an access control list, or a directory gives one to
/// what is made in it. A file system that has none has none here; any other
/// failure counts as one.
fn has_list(path: &Path) -> bool {
    use rustix::io::Errno;
    ["system.posix_acl_access", "system.posix_acl_default"]
        .iter()
        .any(|name| {
            !matches!(
                rustix::fs::lgetxattr_query(path, *name),
                Err(failure) if [Errno::NODATA, Errno::NOTSUP, Errno::OPNOTSUPP].contains(&failure)
            )
        })
}

/// Whether nobody but the user can change this file, or the one that is to
/// be made there. What is not there does not count: Mimir makes it for the
/// user alone.
pub(crate) fn only_mine(file: &Path) -> io::Result<Result<(), Refused>> {
    let user = rustix::process::getuid().as_raw();
    let private =
        |group| Accounts::read().is_ok_and(|accounts| accounts.private_group(group, user));
    let directory = file.parent();
    let above = directory.and_then(Path::parent);
    for (path, is_above) in [(Some(file), false), (directory, false), (above, true)] {
        let Some(path) = path.filter(|path| !path.as_os_str().is_empty()) else {
            continue;
        };
        let found = match fs::symlink_metadata(path) {
            Ok(found) => found,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        // A link there is refused or followed by whoever asks; here counts
        // where it leads.
        let found = if found.file_type().is_symlink() {
            fs::metadata(path)?
        } else {
            found
        };
        if !is_above && found.uid() != user {
            return Ok(Err(Refused::Foreign));
        }
        if open_to_others(found.mode(), found.gid(), is_above, private) || has_list(path) {
            return Ok(Err(Refused::OpenToOthers));
        }
    }
    Ok(Ok(()))
}

#[cfg(test)]
#[path = "only_mine_tests.rs"]
mod tests;
