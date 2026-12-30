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
    system: Vec<u8>,
    part: PathBuf,
    at: PathBuf,
    /// What kind of file system it is, as the kernel names it.
    kind: Vec<u8>,
    /// The directories an overlay is made of; none for every other kind.
    layers: Layers,
}

/// The directories an overlay names.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Layers {
    /// Those that are named by a whole path.
    named: Vec<PathBuf>,
    /// The one that is written into is named so that its name leads nowhere
    /// from here: what lies in it cannot be covered.
    upper_is_lost: bool,
}

/// The kind of a mount that lays directories over each other.
const OVERLAY: &[u8] = b"overlay";

/// Every mount of this process, in the order they were made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Mounts(Vec<Mount>);

impl Mounts {
    /// Reads the text of `mountinfo`. `None` if a line does not read: then
    /// nobody can say what is seen where. As bytes: the kernel writes a name
    /// as it is, also one that is no text (finding M4).
    pub(crate) fn read(text: impl AsRef<[u8]>) -> Option<Self> {
        let text = text.as_ref();
        let text = text.strip_suffix(b"\n").unwrap_or(text);
        let mount = |line: &[u8]| {
            // Blanks in names are written as digits, so this stands only
            // between the two halves of a line.
            let between = line.windows(3).position(|part| part == b" - ")?;
            let (before, behind) = (&line[..between], &line[between + 3..]);
            let mut fields = before.split(|byte| *byte == b' ').skip(2);
            let mut about = behind.split(|byte| *byte == b' ');
            let kind = about.next().filter(|kind| !kind.is_empty())?.to_vec();
            // What it was mounted from; then its own settings.
            let settings = about.nth(1).unwrap_or_default();
            let layers = if kind == OVERLAY {
                layers_in(settings)
            } else {
                Layers::default()
            };
            Some(Mount {
                system: fields.next()?.to_vec(),
                part: path_of(fields.next()?)?,
                at: path_of(fields.next()?)?,
                kind,
                layers,
            })
        };
        let lines = text.split(|byte| *byte == b'\n');
        let mounts: Vec<Mount> = lines.map(mount).collect::<Option<_>>()?;
        (!mounts.is_empty()).then_some(Self(mounts))
    }

    /// Whether a mount is at exactly this directory.
    pub(crate) fn begins_at(&self, name: &Path) -> bool {
        self.0.iter().any(|mount| mount.at == name)
    }

    /// Where mounts of this kind are, in the order they were made.
    pub(crate) fn of_kind(&self, kind: &str) -> Vec<PathBuf> {
        let of_kind = self
            .0
            .iter()
            .filter(|mount| mount.kind == kind.as_bytes());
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
    /// shows, so it cannot be told by what it is. `None` where the layer that
    /// is written into has no name that leads there: the place is then seen
    /// under a name nobody can say (finding L1).
    pub(crate) fn layer_names(&self, place: &Path) -> Option<Vec<PathBuf>> {
        let Some((on, inside)) = self.on(place) else {
            return Some(Vec::new());
        };
        if on.layers.upper_is_lost {
            return None;
        }
        let below = inside.strip_prefix("/").unwrap_or(&inside);
        let mut names = Vec::new();
        for layer in &on.layers.named {
            let name = joined(layer, below);
            if !name.starts_with(place) && !names.contains(&name) {
                names.push(name);
            }
        }
        Some(names)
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
/// directory of whoever mounted it leads nowhere from here. Of those below
/// such a one is left out (`docs/SPEC.md` says so): nothing is written there.
fn layers_in(settings: &[u8]) -> Layers {
    let mut found = Layers::default();
    for setting in settings.split(|byte| *byte == b',') {
        let mut names: Vec<Vec<u8>> = Vec::new();
        if let Some(upper) = setting.strip_prefix(b"upperdir=") {
            match unescaped(upper).filter(|upper| upper.starts_with(b"/")) {
                Some(upper) => {
                    // Some kernels write a backslash before a colon here, and
                    // some take it for a part of the name: both are looked at.
                    names.extend(split_at_colons(&upper, false));
                    names.push(upper);
                }
                None => found.upper_is_lost = true,
            }
        } else if let Some(below) = setting.strip_prefix(b"lowerdir=") {
            let below = unescaped(below).unwrap_or_default();
            names.extend(split_at_colons(&below, true));
        } else if let Some(one) = setting
            .strip_prefix(b"lowerdir+=")
            .or_else(|| setting.strip_prefix(b"datadir+="))
        {
            names.extend(unescaped(one));
        }
        for name in names {
            let layer = PathBuf::from(OsString::from_vec(name));
            if layer.is_absolute() && !found.named.contains(&layer) {
                found.named.push(layer);
            }
        }
    }
    found
}

/// The names in a list of layers. A backslash takes the sign behind it as it
/// is, so a colon behind one is a part of the name. Without `split` only the
/// backslashes go.
fn split_at_colons(list: &[u8], split: bool) -> Vec<Vec<u8>> {
    let mut names = Vec::new();
    let mut name = Vec::new();
    let mut signs = list.iter().copied();
    while let Some(sign) = signs.next() {
        match sign {
            b'\\' => name.extend(signs.next()),
            b':' if split => names.push(std::mem::take(&mut name)),
            other => name.push(other),
        }
    }
    names.push(name);
    names
}

/// A path as `mountinfo` writes it ([`unescaped`]).
fn path_of(field: &[u8]) -> Option<PathBuf> {
    unescaped(field).map(|bytes| PathBuf::from(OsString::from_vec(bytes)))
}

/// What a field of `mountinfo` says: blank, tab, line break and backslash
/// stand there as three octal digits behind a backslash, and in the settings
/// of an overlay the comma as well.
fn unescaped(field: &[u8]) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(field.len());
    let mut rest = field;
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
    Some(bytes)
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
            Some(paths(&[
                "/run/live/rootfs/a.squashfs/home/u/.local/share/mimir",
                "/run/live/rootfs/b c/home/u/.local/share/mimir",
                "/run/live/overlay/rw/home/u/.local/share/mimir",
            ]))
        );
        // A part of an overlay that is mounted: the name inside it counts,
        // and a layer that is not named whole leads nowhere.
        assert_eq!(
            mounts.layer_names(Path::new("/mnt/part/x")),
            Some(paths(&["/low/sub/x", "/up/sub/x"]))
        );
        // On no overlay: no layer.
        assert_eq!(mounts.layer_names(Path::new("/run/x")), Some(Vec::new()));
        let machine = Mounts::read(MACHINE).expect("a machine");
        assert_eq!(machine.layer_names(Path::new("/home/u")), Some(Vec::new()));
    }

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    /// Finding L1. Fails if an overlay whose upper layer cannot be named
    /// counts as one without layers: a box would then claim to cover what is
    /// seen under another name. Take `upper_is_lost` out of `layer_names`.
    #[test]
    fn an_overlay_whose_upper_layer_has_no_name_here_is_no_overlay_without_layers() {
        for upper in ["upperdir=rw", "upperdir=/a\\0", "upperdir="] {
            let line = format!("22 1 0:30 / / rw - overlay overlay rw,lowerdir=/low,{upper}\n");
            let mounts = Mounts::read(&line).expect("a mount");
            assert_eq!(mounts.layer_names(Path::new("/home/u")), None, "{upper}");
        }
        // One that is only read has none, and nothing is lost.
        let only_read = "22 1 0:30 / / ro - overlay overlay ro,lowerdir=/low\n";
        let mounts = Mounts::read(only_read).expect("a mount");
        assert_eq!(
            mounts.layer_names(Path::new("/x")),
            Some(paths(&["/low/x"]))
        );
    }

    /// Finding L1. Fails if a layer with a colon or a comma in its name is cut
    /// there: split at every colon again, or before the digits are read.
    #[test]
    fn a_layer_with_a_colon_or_a_comma_in_its_name_is_found_whole() {
        // As the kernel writes them: a backslash and a comma as digits.
        let settings = "rw,lowerdir=/a\\134:b:/c\\054d,upperdir=/up:one";
        let line = format!("22 1 0:30 / / rw - overlay overlay {settings}\n");
        let mounts = Mounts::read(&line).expect("a mount");
        let names = mounts.layer_names(Path::new("/x")).expect("the layers");
        for whole in ["/a:b/x", "/c,d/x", "/up:one/x"] {
            assert!(names.contains(&PathBuf::from(whole)), "{whole}: {names:?}");
        }
        assert_eq!(names.len(), 3, "{names:?}");
    }

    /// Finding M4. Fails if a mount whose name is no text makes the whole
    /// listing one that does not read: any user can mount such a name (FUSE).
    #[test]
    fn a_mount_whose_name_is_no_text_is_read() {
        let mut listing = MACHINE.as_bytes().to_vec();
        listing.extend(b"44 22 8:1 /u /srv/a\xffb rw - ext4 /dev/sda1 rw\n");
        let mounts = Mounts::read(listing).expect("a machine");
        let name = PathBuf::from(OsString::from_vec(b"/srv/a\xffb/work".to_vec()));
        assert!(mounts.other_names(Path::new("/home/u/work")).contains(&name));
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
