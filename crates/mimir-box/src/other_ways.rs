//! Where else a place can be seen that is covered: the same file system may
//! be mounted a second time, or a part of it bound to another directory. A
//! cover lies on one name; the other one would lead past it.
//!
//! Read from `/proc/self/mountinfo`, once, before anything is covered. Only
//! names come from here; the caller looks whether the same directory is
//! really there (`walls::seen_elsewhere`).
//!
//! Two more things are read from the same lines. An **overlay** shows the
//! files of its layers under the names of the layers as well, on another file
//! system than its own ([`Mounts::layer_names`]): a live system keeps what was
//! written since the start in such a layer. And the **kind** of each mount: a
//! second mount of the terminals or of the processes of the machine leads to
//! them past the ones a box has for itself ([`Mounts::of_kind`]).

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

/// One mount: which file system, which directory of it, and where it is seen.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mount {
    system: String,
    part: PathBuf,
    at: PathBuf,
    /// What kind of file system it is, as the kernel names it.
    kind: String,
    /// The directories an overlay is made of; none for every other kind.
    layers: Vec<PathBuf>,
}

/// The kind of a mount that lays directories over each other.
const OVERLAY: &str = "overlay";

/// Every mount of this process, in the order they were made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Mounts(Vec<Mount>);

impl Mounts {
    /// Reads the text of `mountinfo`. `None` if a line does not read: then
    /// nobody can say what is seen where.
    pub(crate) fn read(text: &str) -> Option<Self> {
        let mount = |line: &str| {
            // Blanks in names are written as digits, so this stands only
            // between the two halves of a line.
            let (before, behind) = line.split_once(" - ")?;
            let mut fields = before.split(' ').skip(2);
            let mut about = behind.split(' ');
            let kind = about.next().filter(|kind| !kind.is_empty())?.to_owned();
            // What it was mounted from; then its own settings.
            let settings = about.nth(1).unwrap_or_default();
            let layers = if kind == OVERLAY {
                layers_in(settings)
            } else {
                Vec::new()
            };
            Some(Mount {
                system: fields.next()?.to_owned(),
                part: path_of(fields.next()?)?,
                at: path_of(fields.next()?)?,
                kind,
                layers,
            })
        };
        let mounts: Vec<Mount> = text.lines().map(mount).collect::<Option<_>>()?;
        (!mounts.is_empty()).then_some(Self(mounts))
    }

    /// Whether a mount is at exactly this directory.
    pub(crate) fn begins_at(&self, name: &Path) -> bool {
        self.0.iter().any(|mount| mount.at == name)
    }

    /// Where mounts of this kind are, in the order they were made.
    pub(crate) fn of_kind(&self, kind: &str) -> Vec<PathBuf> {
        let of_kind = self.0.iter().filter(|mount| mount.kind == kind);
        of_kind.map(|mount| mount.at.clone()).collect()
    }

    /// The mount a place is on, and its name from there downwards: the
    /// longest that leads there, and of two at one directory the later, which
    /// lies on top.
    fn on(&self, place: &Path) -> Option<(&Mount, PathBuf)> {
        let on = self
            .0
            .iter()
            .filter(|mount| place.starts_with(&mount.at))
            .max_by_key(|mount| mount.at.components().count())?;
        let rest = place.strip_prefix(&on.at).ok()?;
        Some((on, joined(&on.part, rest)))
    }

    /// The names `place` has in the layers of the overlay it is on: none
    /// where it is on no overlay. Whether something is there under a name is
    /// the caller's to look; it is another file than the one the overlay
    /// shows, so it cannot be told by what it is.
    pub(crate) fn layer_names(&self, place: &Path) -> Vec<PathBuf> {
        let Some((on, inside)) = self.on(place) else {
            return Vec::new();
        };
        let below = inside.strip_prefix("/").unwrap_or(&inside);
        let mut names = Vec::new();
        for layer in &on.layers {
            let name = joined(layer, below);
            if !name.starts_with(place) && !names.contains(&name) {
                names.push(name);
            }
        }
        names
    }

    /// Every other name `place` can have, or that a part of it has. `place`
    /// is a whole path without links.
    pub(crate) fn other_names(&self, place: &Path) -> Vec<PathBuf> {
        let Some((on, inside)) = self.on(place) else {
            return Vec::new();
        };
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

/// The directories an overlay names in its settings: the one that is written
/// into and those below it. Only whole paths: one that is named from the
/// directory of whoever mounted it leads nowhere from here.
fn layers_in(settings: &str) -> Vec<PathBuf> {
    let mut layers = Vec::new();
    for setting in settings.split(',') {
        let named = ["upperdir=", "lowerdir=", "lowerdir+=", "datadir+="]
            .iter()
            .find_map(|start| setting.strip_prefix(start));
        for name in named.into_iter().flat_map(|named| named.split(':')) {
            let layer = path_of(name).filter(|layer| layer.is_absolute());
            if let Some(layer) = layer.filter(|layer| !layers.contains(layer)) {
                layers.push(layer);
            }
        }
    }
    layers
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
        assert_eq!(Mounts::read("22 1 259:2 / /a\\0 rw - ext4 /dev/x rw"), None);
        // Without the half that says what kind of mount it is.
        assert_eq!(Mounts::read("22 1 259:2 / /a rw shared:1"), None);
        assert_eq!(Mounts::read("22 1 259:2 / /a rw - "), None);
    }

    const LIVE: &str = "\
20 1 0:20 / /run rw - tmpfs tmpfs rw
21 20 0:21 / /run/live/overlay rw - tmpfs tmpfs rw
22 1 0:30 / / rw - overlay overlay rw,lowerdir=/run/live/rootfs/a.squashfs:/run/live/rootfs/b\\040c,upperdir=/run/live/overlay/rw,workdir=/run/live/overlay/work
23 22 0:31 / /proc rw - proc proc rw
24 22 0:32 / /dev/pts rw - devpts devpts rw,gid=5
25 22 0:31 / /srv/root/proc rw - proc proc rw
26 22 0:32 / /srv/root/dev/pts rw - devpts devpts rw,gid=5
27 22 0:33 /sub /mnt/part rw - overlay overlay rw,lowerdir=relative:/low,upperdir=/up
";

    /// The first gap of "Warum die Box ab Werk noch aus ist". Fails if the
    /// files of a live system are not found in the layers of its overlay,
    /// where everything lies that was written since it started: take the
    /// layers out of `Mounts::read`.
    #[test]
    fn a_place_on_an_overlay_is_found_in_each_of_its_layers() {
        let mounts = Mounts::read(LIVE).expect("a live system");
        assert_eq!(
            mounts.layer_names(Path::new("/home/u/.local/share/mimir")),
            [
                Path::new("/run/live/rootfs/a.squashfs/home/u/.local/share/mimir"),
                Path::new("/run/live/rootfs/b c/home/u/.local/share/mimir"),
                Path::new("/run/live/overlay/rw/home/u/.local/share/mimir"),
            ]
        );
        // A part of an overlay that is mounted: the name inside it counts,
        // and a layer that is not named whole leads nowhere.
        assert_eq!(
            mounts.layer_names(Path::new("/mnt/part/x")),
            [Path::new("/low/sub/x"), Path::new("/up/sub/x")]
        );
        // On no overlay: no layer.
        assert!(mounts.layer_names(Path::new("/run/x")).is_empty());
        let machine = Mounts::read(MACHINE).expect("a machine");
        assert!(machine.layer_names(Path::new("/home/u")).is_empty());
    }

    /// Fails if a second mount of the terminals or of the processes of the
    /// machine is not found: take `kind` out of `Mounts::read`.
    #[test]
    fn every_mount_of_a_kind_is_found() {
        let mounts = Mounts::read(LIVE).expect("a live system");
        assert_eq!(
            mounts.of_kind("devpts"),
            [Path::new("/dev/pts"), Path::new("/srv/root/dev/pts")]
        );
        assert_eq!(
            mounts.of_kind("proc"),
            [Path::new("/proc"), Path::new("/srv/root/proc")]
        );
        assert!(mounts.of_kind("ext4").is_empty());
    }
}
