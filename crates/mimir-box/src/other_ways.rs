//! Where else a place can be seen that is covered: the same file system may
//! be mounted a second time, or a part of it bound to another directory. A
//! cover lies on one name; the other one would lead past it.
//!
//! Read from `/proc/self/mountinfo`, once, before anything is covered. Only
//! names come from here; the caller looks whether the same directory is
//! really there (`walls::seen_elsewhere`).

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

/// One mount: which file system, which directory of it, and where it is seen.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mount {
    system: String,
    part: PathBuf,
    at: PathBuf,
}

/// Every mount of this process, in the order they were made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Mounts(Vec<Mount>);

impl Mounts {
    /// Reads the text of `mountinfo`. `None` if a line does not read: then
    /// nobody can say what is seen where.
    pub(crate) fn read(text: &str) -> Option<Self> {
        let mount = |line: &str| {
            let mut fields = line.split(' ').skip(2);
            Some(Mount {
                system: fields.next()?.to_owned(),
                part: path_of(fields.next()?)?,
                at: path_of(fields.next()?)?,
            })
        };
        let mounts: Vec<Mount> = text.lines().map(mount).collect::<Option<_>>()?;
        (!mounts.is_empty()).then_some(Self(mounts))
    }

    /// Whether a mount is at exactly this directory.
    pub(crate) fn begins_at(&self, name: &Path) -> bool {
        self.0.iter().any(|mount| mount.at == name)
    }

    /// Every other name `place` can have, or that a part of it has. `place`
    /// is a whole path without links.
    pub(crate) fn other_names(&self, place: &Path) -> Vec<PathBuf> {
        // The mount it is on: the longest that leads there, and of two at
        // one directory the later, which lies on top.
        let on = self
            .0
            .iter()
            .filter(|mount| place.starts_with(&mount.at))
            .max_by_key(|mount| mount.at.components().count());
        let Some((on, rest)) = on.and_then(|on| Some((on, place.strip_prefix(&on.at).ok()?)))
        else {
            return Vec::new();
        };
        let inside = joined(&on.part, rest);
        let mut names = Vec::new();
        for other in self.0.iter().filter(|other| other.system == on.system) {
            let name = if let Ok(rest) = inside.strip_prefix(&other.part) {
                joined(&other.at, rest)
            } else if other.part.starts_with(&inside) {
                other.at.clone()
            } else {
                continue;
            };
            if !name.starts_with(place) && !names.contains(&name) {
                names.push(name);
            }
        }
        names
    }
}

/// `join` puts a slash behind a path when nothing follows.
fn joined(path: &Path, rest: &Path) -> PathBuf {
    if rest.as_os_str().is_empty() {
        path.to_owned()
    } else {
        path.join(rest)
    }
}

/// A path as `mountinfo` writes it: blank, tab, line break and backslash
/// stand there as three octal digits behind a backslash.
fn path_of(field: &str) -> Option<PathBuf> {
    let mut bytes = Vec::with_capacity(field.len());
    let mut rest = field.as_bytes();
    while let Some((&byte, behind)) = rest.split_first() {
        rest = behind;
        if byte != b'\\' {
            bytes.push(byte);
            continue;
        }
        let digits = std::str::from_utf8(rest.get(..3)?).ok()?;
        bytes.push(u8::from_str_radix(digits, 8).ok()?);
        rest = &rest[3..];
    }
    Some(PathBuf::from(OsString::from_vec(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MACHINE: &str = "\
22 1 259:2 / / rw,relatime shared:1 - ext4 /dev/root rw
30 22 0:40 / /run/user/1000 rw,nosuid - tmpfs tmpfs rw
31 22 8:1 / /home rw - ext4 /dev/sda1 rw
40 22 8:1 / /mnt/disk\\040two rw - ext4 /dev/sda1 rw
41 22 8:1 /u/work /srv/work rw - ext4 /dev/sda1 rw
42 22 8:1 /u/.data/mimir/keys /srv/keys rw - ext4 /dev/sda1 rw
43 22 8:9 / /other rw - ext4 /dev/sdb1 rw
";

    fn names(place: &str) -> Vec<PathBuf> {
        let mounts = Mounts::read(MACHINE).expect("a machine");
        mounts.other_names(Path::new(place))
    }

    /// Fails if a second mount of the whole disk, or of a part of the place,
    /// is missed.
    #[test]
    fn a_place_is_found_under_every_mount_of_its_file_system() {
        assert_eq!(
            names("/home/u/.data/mimir"),
            [
                Path::new("/mnt/disk two/u/.data/mimir"),
                Path::new("/srv/keys")
            ]
        );
        assert_eq!(
            names("/home/u/work"),
            [Path::new("/mnt/disk two/u/work"), Path::new("/srv/work")]
        );
    }

    /// Fails if a place that is seen once has a second name, or if another
    /// file system counts.
    #[test]
    fn a_place_that_is_mounted_once_has_no_other_name() {
        assert!(names("/run/user/1000/bus").is_empty());
        assert!(names("/other/u/.data/mimir").is_empty());
        assert!(names("/tmp/x").is_empty());
    }

    /// Fails if a listing nobody can read counts as one without mounts.
    #[test]
    fn a_listing_that_does_not_read_is_none() {
        assert_eq!(Mounts::read(""), None);
        assert_eq!(Mounts::read("22 1 259:2 /"), None);
        assert_eq!(Mounts::read("22 1 259:2 / /a\\0 rw"), None);
    }
}
