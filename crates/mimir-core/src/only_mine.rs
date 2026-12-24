//! Whether nobody but the user can change a file, on this machine: the one
//! rule for the settings of Claude Code (`docs/SPEC.md`, "Nur dort, wo
//! niemand sonst schreibt"; finding R12 of the seventh review, and S4 of the
//! review of its patch). A host is asked the same with
//! [`only_mine_on_host`].
//!
//! The file, the directory it is in, and the directory above that one:
//!
//! - The file and its directory are the user's.
//! - The directory above is the user's or root's, as OpenSSH asks of the
//!   directories above `authorized_keys` (`StrictModes`): its owner can
//!   rename the user's directory away and put another in its place,
//!   whatever its mode says.
//! - No write bit for everybody. The directory above may have it where it is
//!   sticky (`/tmp`): there nobody can put another directory in the place of
//!   the user's.
//! - A write bit for the group only where the group provably has no other
//!   member ([`Accounts::private_group`]). Its name says nothing: `git`,
//!   `deploy` and `www-data` are users with a group of the same name, and
//!   others in it.
//! - No access control list. It shows as bits of the group, and who is in it
//!   does not.
//!
//! Whoever is refused is told which of the three places it is and why
//! ([`OpenPlace`]): "cannot prove who is in the group" is not "somebody else
//! is in it", and the user has to know which `chmod` helps.
//!
//! Where the path leads through a link (a `~/.claude` linked into a tree of
//! dotfiles), the real directories count, and the directory the link stands
//! in as well: whoever writes there puts another link in its place.

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use mimir_proto::{OpenPart, OpenPlace, OpenWhy};

/// The same rule as functions of a shell on a host: `only_mine <path>` for a
/// file or a directory, `only_mine <path> above` for the directory above.
/// Where it fails, `$pw` says why, with the words of [`OpenWhy::word`]. The
/// owner of a file or its directory is asked beside it (`[ -O … ]`), because
/// it is refused with other words. Globbing has to be off (`set -f`).
///
/// One line without a single quote or an exclamation mark, as every script
/// for a host. A `ls` of busybox or toybox does not show an access control
/// list, so a write bit of the group is never private there.
///
/// Who is in a group is known only where users and groups come from the
/// files of the host alone (`files`, `systemd`), or through `compat` where
/// no line of the two files starts with `+` or `-`: without such a line
/// `compat` reads the files and nothing else.
macro_rules! only_mine_on_host {
    () => {
        r#"private() { pg=$(printf "%s\n" "$pl" | tr -s " " | cut -d " " -f 4); [ "$pg" -ge 0 ] 2>/dev/null || return 1; case $(readlink -f "$(command -v ls)" 2>/dev/null) in ""|*busybox*|*toybox*) return 1;; esac; [ -r /etc/group ] && [ -r /etc/passwd ] || return 1; pq=; if [ -e /etc/nsswitch.conf ]; then [ -r /etc/nsswitch.conf ] || return 1; while read -r pk pr || [ -n "$pk" ]; do case $pk in passwd:*|group:*|initgroups:*) for ps in ${pk#*:} $pr; do case $ps in [#]*) break;; files|systemd|"["*) ;; compat) pq=1;; *) return 1;; esac; done;; esac; done < /etc/nsswitch.conf; fi; if [ -n "$pq" ]; then for pf in /etc/group /etc/passwd; do while read -r pa || [ -n "$pa" ]; do case $pa in [+-]*) return 1;; esac; done < "$pf"; done; fi; pu=$(id -un); pi=$(id -u); pn=; while IFS=: read -r pa pb pc pe || [ -n "$pa" ]; do if [ "$pc" = "$pg" ]; then pn=1; case $pe in ""|"$pu") ;; *) return 1;; esac; fi; done < /etc/group; [ -n "$pn" ] || return 1; while IFS=: read -r pa pb pc pe pr || [ -n "$pa" ]; do if [ "$pe" = "$pg" ]; then [ "$pc" = "$pi" ] || return 1; fi; done < /etc/passwd; return 0; }; only_mine() { pw=not_read; pl=$(LC_ALL=C ls -ldn -- "$1") || return 1; if [ "$2" = above ]; then pw=owner; case $(printf "%s\n" "$pl" | tr -s " " | cut -d " " -f 3) in 0|"$(id -u)") ;; *) return 1;; esac; fi; pw=access_list; case ${pl%% *} in ??????????+*) return 1;; ?????????[tT]*) if [ "$2" = above ]; then return 0; fi;; esac; pw=everybody; case ${pl%% *} in ????????w*) return 1;; esac; pw=group; case ${pl%% *} in ?????w*) private || return 1;; esac; return 0; }; "#
    };
}
pub(crate) use only_mine_on_host;

/// The first exit code of a script on a host for a place that is open to
/// others: this, plus five for each part before it ([`OpenPart::ALL`]), plus
/// the number of the reason ([`OpenWhy::ALL`]).
pub(crate) const FIRST_OPEN_CODE: i32 = 60;

/// What a script on a host exits with for this place.
#[cfg(test)]
pub(crate) fn code_of(place: OpenPlace) -> i32 {
    let at = |found: Option<usize>| i32::try_from(found.expect("listed")).expect("small");
    let part = at(OpenPart::ALL.iter().position(|part| *part == place.part));
    let why = at(OpenWhy::ALL.iter().position(|why| *why == place.why));
    FIRST_OPEN_CODE + part * 5 + why
}

/// The place an exit code of a script on a host names; `None` for any other
/// code.
pub(crate) fn place_of_code(code: i32) -> Option<OpenPlace> {
    let number = usize::try_from(code.checked_sub(FIRST_OPEN_CODE)?).ok()?;
    Some(OpenPlace {
        part: *OpenPart::ALL.get(number / OpenWhy::ALL.len())?,
        why: *OpenWhy::ALL.get(number % OpenWhy::ALL.len())?,
    })
}

/// The place a script on a host names as `open-<part>-<why>`; `None` for
/// anything else: what a host says is data and is not taken in part.
pub(crate) fn place_of_kind(kind: &str) -> Option<OpenPlace> {
    let (part, why) = kind.strip_prefix("open-")?.split_once('-')?;
    Some(OpenPlace {
        part: OpenPart::ALL
            .into_iter()
            .find(|known| known.word() == part)?,
        why: OpenWhy::ALL.into_iter().find(|known| known.word() == why)?,
    })
}

/// Who else could change it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The file or its directory belongs to another user.
    Foreign,
    /// Others may change the file, its directory or the one above: which of
    /// them, and how that is known.
    OpenToOthers(OpenPlace),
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

    /// Whether a line of the two files hands over to a directory service,
    /// as `compat` reads a line that starts with `+` or `-` (NIS).
    fn hands_over(&self) -> bool {
        [&self.group, &self.passwd]
            .iter()
            .any(|text| text.lines().any(|line| line.starts_with(['+', '-'])))
    }

    /// Whether users and groups come from the two files alone. A directory
    /// service (`sss`, `ldap`, `winbind`) need not say who is in a group.
    /// `compat` is the two files where neither hands over
    /// ([`Accounts::hands_over`]).
    fn in_files_alone(&self) -> bool {
        let Some(nsswitch) = &self.nsswitch else {
            return true;
        };
        let mut compat = false;
        let known = nsswitch
            .lines()
            .filter_map(|line| line.split('#').next()?.split_once(':'))
            .filter(|(what, _)| ["passwd", "group", "initgroups"].contains(&what.trim()))
            .flat_map(|(_, sources)| sources.split_whitespace())
            .all(|source| {
                compat |= source == "compat";
                ["files", "systemd", "compat"].contains(&source) || source.starts_with('[')
            });
        known && !(compat && self.hands_over())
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

/// Why others may write to what has this mode and group, if they may.
fn others_write(
    mode: u32,
    group: u32,
    above: bool,
    private: impl Fn(u32) -> bool,
) -> Option<OpenWhy> {
    if above && mode & 0o1000 != 0 {
        return None;
    }
    if mode & 0o002 != 0 {
        Some(OpenWhy::Everybody)
    } else if mode & 0o020 != 0 && !private(group) {
        Some(OpenWhy::Group)
    } else {
        None
    }
}

/// Whether the owner of the directory above can exchange what is below it
/// against the will of this user: anybody but the user and root.
fn owner_exchanges(owner: u32, user: u32) -> bool {
    owner != user && owner != 0
}

/// Whether the path has an access control list, or a directory gives one to
/// what is made in it. A file system that has none has none here; any other
/// failure counts as one. A link is followed: the places looked at are the
/// real ones.
fn has_list(path: &Path) -> bool {
    use rustix::io::Errno;
    ["system.posix_acl_access", "system.posix_acl_default"]
        .iter()
        .any(|name| {
            !matches!(
                rustix::fs::getxattr_query(path, *name),
                Err(failure) if [Errno::NODATA, Errno::NOTSUP, Errno::OPNOTSUPP].contains(&failure)
            )
        })
}

/// The path with every link on it followed. What is not there yet keeps its
/// name below the last directory that is.
fn resolved(path: &Path) -> io::Result<PathBuf> {
    match fs::canonicalize(path) {
        Ok(real) => Ok(real),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            match (path.parent(), path.file_name()) {
                (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => {
                    Ok(resolved(parent)?.join(name))
                }
                _ => Ok(path.to_owned()),
            }
        }
        Err(error) => Err(error),
    }
}

/// The places that count for a file, each with the part it is: the real
/// file, its real directory and the one above; and, where a link led there,
/// the directory the file is named in and the one above that.
fn places(file: &Path) -> io::Result<Vec<(PathBuf, OpenPart)>> {
    let some = |path: Option<&Path>| {
        path.filter(|path| !path.as_os_str().is_empty())
            .map(Path::to_owned)
    };
    let real = resolved(file)?;
    let directory = some(real.parent());
    let above = some(directory.as_deref().and_then(Path::parent));
    let named = some(file.parent());
    let mut places = vec![(real, OpenPart::File)];
    places.extend(directory.clone().map(|path| (path, OpenPart::Directory)));
    places.extend(above.map(|path| (path, OpenPart::Above)));
    if let Some(named) = named.filter(|named| Some(named) != directory.as_ref()) {
        let named_above = some(named.parent());
        places.push((named, OpenPart::Directory));
        places.extend(named_above.map(|path| (path, OpenPart::Above)));
    }
    Ok(places)
}

/// Whether nobody but the user can change this file, or the one that is to
/// be made there. What is not there does not count: Mimir makes it for the
/// user alone.
pub(crate) fn only_mine(file: &Path) -> io::Result<Result<(), Refused>> {
    let user = rustix::process::getuid().as_raw();
    let private =
        |group| Accounts::read().is_ok_and(|accounts| accounts.private_group(group, user));
    for (path, part) in places(file)? {
        // Followed: a place that is named by a link counts as where it
        // leads, and the directory the link stands in is a place of its own.
        let found = match fs::metadata(&path) {
            Ok(found) => found,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        let is_above = part == OpenPart::Above;
        let open = |why| Ok(Err(Refused::OpenToOthers(OpenPlace { part, why })));
        if is_above {
            if owner_exchanges(found.uid(), user) {
                return open(OpenWhy::Owner);
            }
        } else if found.uid() != user {
            return Ok(Err(Refused::Foreign));
        }
        if has_list(&path) {
            return open(OpenWhy::AccessList);
        }
        if let Some(why) = others_write(found.mode(), found.gid(), is_above, private) {
            return open(why);
        }
    }
    Ok(Ok(()))
}

#[cfg(test)]
#[path = "only_mine_tests.rs"]
mod tests;
