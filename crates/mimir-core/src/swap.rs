//! Where memory that the system swaps out ends up (`docs/SPEC.md`, "Nach
//! der Prüfung des Tresors", V-M1).
//!
//! Mimir locks the page with the key of the open vault into memory where
//! the system lets it, and nothing else (`crate::secrets`, "What this does
//! not hold"): the memory Argon2id works in and secrets on their way to a
//! login are not. So a machine short of memory can write those to its swap,
//! where they stay after a lock and after the program ended; and a
//! hibernation writes all of memory there. What
//! Mimir can do is look, once at its start, and say on the page "Vault"
//! what it found: swap in clear on a disk is the one case that needs the
//! user.
//!
//! Only looked at, never changed: `/proc/swaps` names the swap areas, and
//! `/sys/dev/block` says what kind of device each one is on.
//!
//! - **zram** without a device behind it is compressed memory: nothing
//!   reaches a disk.
//! - **dm-crypt** (`/sys/dev/block/<n>/dm/uuid` starts with `CRYPT-`) is
//!   encrypted, also where it lies below other layers (LVM on LUKS): every
//!   device a swap area stands on has to be.
//! - Everything else counts as a disk in clear, also what cannot be told
//!   (a swap file on a file system that names no device). Wrong in the
//!   direction of the warning, never the other way.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// The file that names the swap areas in use.
const SWAPS: &str = "/proc/swaps";
/// Where the kernel describes block devices by their numbers.
const BLOCK_DEVICES: &str = "/sys/dev/block";
/// The largest `/proc/swaps` that is read, and the most areas looked at.
const MAX_SWAPS_BYTES: u64 = 64 * 1024;
const MAX_AREAS: usize = 64;
/// How deep the devices below a device are followed, and how many of them
/// at each step: a tree of the kernel's, which is small.
const MAX_DEPTH: usize = 8;
const MAX_BELOW: usize = 64;

/// How the swap of this machine stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Swap {
    /// No swap area is in use: nothing of memory reaches a disk this way,
    /// and the machine cannot hibernate.
    None,
    /// Every swap area is compressed memory or on an encrypted device.
    Kept,
    /// At least one swap area is on a disk in clear, or cannot be told to
    /// be encrypted: the key of an open vault can reach that disk.
    OnDisk,
    /// The areas could not be read: nothing can be said.
    Unknown,
}

/// The numbers of a block device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Device {
    pub(crate) major: u64,
    pub(crate) minor: u64,
}

impl Device {
    /// From the number the system gives for a device (`st_dev`, `st_rdev`),
    /// as glibc splits it.
    pub(crate) fn of(number: u64) -> Self {
        Self {
            major: ((number >> 32) & 0xffff_f000) | ((number >> 8) & 0x0000_0fff),
            minor: ((number >> 12) & 0xffff_ff00) | (number & 0x0000_00ff),
        }
    }

    fn directory(self, sys: &Path) -> PathBuf {
        sys.join(format!("{}:{}", self.major, self.minor))
    }
}

/// How the swap of this machine stands now.
pub fn state() -> Swap {
    let Some(swaps) = read_small(Path::new(SWAPS), MAX_SWAPS_BYTES) else {
        return Swap::Unknown;
    };
    judged(&swaps, Path::new(BLOCK_DEVICES), &device_of)
}

/// The device a swap area is on: the device itself for a partition, the
/// device of the file system for a file.
fn device_of(area: &Path, kind: AreaKind) -> Option<Device> {
    let found = fs::metadata(area).ok()?;
    Some(Device::of(match kind {
        AreaKind::Partition => found.rdev(),
        AreaKind::File => found.dev(),
    }))
}

/// What `/proc/swaps` calls an area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AreaKind {
    Partition,
    File,
}

/// What the text of `/proc/swaps` and the devices under `sys` say
/// together. `device_of` gives the device of an area; `None` where it
/// cannot be told.
pub(crate) fn judged(
    swaps: &str,
    sys: &Path,
    device_of: &dyn Fn(&Path, AreaKind) -> Option<Device>,
) -> Swap {
    let mut areas = 0;
    let mut all_kept = true;
    // The first line names the columns.
    for line in swaps.lines().skip(1) {
        let mut fields = line.split_whitespace();
        let (Some(name), Some(kind)) = (fields.next(), fields.next()) else {
            continue;
        };
        areas += 1;
        if areas > MAX_AREAS {
            return Swap::OnDisk;
        }
        let kind = match kind {
            "partition" => AreaKind::Partition,
            "file" => AreaKind::File,
            // A kind this does not know is not taken for a safe one.
            _ => {
                all_kept = false;
                continue;
            }
        };
        let kept = device_of(Path::new(&unescaped(name)), kind)
            .is_some_and(|device| is_kept(sys, device, MAX_DEPTH));
        all_kept &= kept;
    }
    match (areas, all_kept) {
        (0, _) => Swap::None,
        (_, true) => Swap::Kept,
        (_, false) => Swap::OnDisk,
    }
}

/// Whether nothing written to this device reaches a disk in clear: it is
/// zram without a device behind it, or dm-crypt, or stands on devices that
/// all are.
fn is_kept(sys: &Path, device: Device, depth: usize) -> bool {
    let directory = device.directory(sys);
    let said = |name: &str| read_small(&directory.join(name), 4096);
    if said("dm/uuid").is_some_and(|uuid| uuid.starts_with("CRYPT-")) {
        return true;
    }
    // Only zram has this file, and only where the kernel can write zram
    // out to a device at all; "none" means that nothing is written out.
    if let Some(behind) = said("backing_dev") {
        return behind.trim() == "none";
    }
    // zram on a kernel without that: it has no device behind it, and is
    // known by what only zram has (review of 25 December 2026, VH-L6).
    if said("comp_algorithm").is_some() && said("disksize").is_some() {
        return true;
    }
    if depth == 0 {
        return false;
    }
    let Ok(listing) = fs::read_dir(directory.join("slaves")) else {
        return false;
    };
    let mut below = 0;
    for found in listing {
        below += 1;
        if below > MAX_BELOW {
            return false;
        }
        let numbers = found
            .ok()
            .and_then(|found| read_small(&found.path().join("dev"), 64));
        let kept = numbers
            .as_deref()
            .and_then(numbers_of)
            .is_some_and(|device| is_kept(sys, device, depth - 1));
        if !kept {
            return false;
        }
    }
    below > 0
}

/// The device a file `dev` of the kernel names: `<major>:<minor>`.
fn numbers_of(text: &str) -> Option<Device> {
    let (major, minor) = text.trim().split_once(':')?;
    Some(Device {
        major: major.parse().ok()?,
        minor: minor.parse().ok()?,
    })
}

/// A name of `/proc/swaps` as it is: the kernel writes a space, a tab, a
/// line break and a backslash as a backslash and three octal digits.
fn unescaped(name: &str) -> String {
    let bytes = name.as_bytes();
    let mut plain = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let octal = (bytes[at] == b'\\')
            .then(|| bytes.get(at + 1..at + 4))
            .flatten()
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 8).ok());
        match octal {
            Some(byte) => {
                plain.push(byte);
                at += 4;
            }
            None => {
                plain.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&plain).into_owned()
}

/// The text of a small file of the kernel's; `None` if it is not there, is
/// larger than `limit` or is no text.
fn read_small(file: &Path, limit: u64) -> Option<String> {
    use std::io::Read;
    let mut text = String::new();
    let read = fs::File::open(file)
        .ok()?
        .take(limit + 1)
        .read_to_string(&mut text)
        .ok()?;
    (read as u64 <= limit).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n";

    /// A made-up `/sys/dev/block` in a directory of its own.
    struct Sys(tempfile::TempDir);

    impl Sys {
        fn new() -> Self {
            Self(tempfile::tempdir().unwrap())
        }

        fn path(&self) -> &Path {
            self.0.path()
        }

        fn write(&self, device: Device, name: &str, text: &str) {
            let file = device.directory(self.path()).join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }

        /// `device` stands on `below`.
        fn stands_on(&self, device: Device, name: &str, below: Device) {
            let slave = Path::new("slaves").join(name).join("dev");
            self.write(
                device,
                slave.to_str().unwrap(),
                &format!("{}:{}\n", below.major, below.minor),
            );
        }
    }

    const fn device(major: u64, minor: u64) -> Device {
        Device { major, minor }
    }

    /// The devices of the areas of a test, by their names.
    fn devices(
        known: &'static [(&'static str, Device)],
    ) -> impl Fn(&Path, AreaKind) -> Option<Device> {
        move |area, _| {
            known
                .iter()
                .find(|(name, _)| Path::new(name) == area)
                .map(|(_, device)| *device)
        }
    }

    #[test]
    fn no_area_is_no_swap() {
        let sys = Sys::new();
        let none = devices(&[]);
        assert_eq!(judged(HEAD, sys.path(), &none), Swap::None);
        assert_eq!(judged("", sys.path(), &none), Swap::None);
    }

    // Fails if `is_kept` takes a device without `dm/uuid` and without
    // `backing_dev` for a safe one (`return true` at its end).
    #[test]
    fn a_partition_or_a_file_on_a_plain_disk_is_on_disk() {
        let sys = Sys::new();
        let plain = device(179, 2);
        sys.write(plain, "partition", "2\n");
        static KNOWN: [(&str, Device); 2] = [
            ("/dev/mmcblk0p3", device(179, 3)),
            ("/var/swap", device(179, 2)),
        ];
        let known = devices(&KNOWN);
        let partition = format!("{HEAD}/dev/mmcblk0p3 partition\t1048572\t0\t-2\n");
        assert_eq!(judged(&partition, sys.path(), &known), Swap::OnDisk);
        let file = format!("{HEAD}/var/swap file\t204796\t0\t-2\n");
        assert_eq!(judged(&file, sys.path(), &known), Swap::OnDisk);
        // An area whose device cannot be told is not taken for a safe one.
        let unknown = format!("{HEAD}/somewhere/else file\t204796\t0\t-2\n");
        assert_eq!(judged(&unknown, sys.path(), &known), Swap::OnDisk);
        // Nor a kind of area this does not know.
        let odd = format!("{HEAD}/var/swap something\t204796\t0\t-2\n");
        assert_eq!(judged(&odd, sys.path(), &known), Swap::OnDisk);
    }

    #[test]
    fn zram_without_a_device_behind_it_and_dm_crypt_are_kept() {
        let sys = Sys::new();
        let zram = device(254, 0);
        sys.write(zram, "backing_dev", "none\n");
        let crypt = device(253, 1);
        sys.write(crypt, "dm/uuid", "CRYPT-PLAIN-swap\n");
        static KNOWN: [(&str, Device); 2] = [
            ("/dev/zram0", device(254, 0)),
            ("/dev/dm-1", device(253, 1)),
        ];
        let known = devices(&KNOWN);
        let both = format!(
            "{HEAD}/dev/zram0 partition\t1048572\t0\t100\n/dev/dm-1 partition\t1048572\t0\t-2\n"
        );
        assert_eq!(judged(&both, sys.path(), &known), Swap::Kept);

        // zram on a kernel that cannot write it out has no `backing_dev`:
        // known by its own files. Fails if `is_kept` knows zram only by
        // `backing_dev` (it then said "on disk" and advised zram).
        let plain_zram = device(254, 7);
        sys.write(plain_zram, "comp_algorithm", "lzo [lz4] zstd\n");
        sys.write(plain_zram, "disksize", "1073741824\n");
        static OTHER: [(&str, Device); 1] = [("/dev/zram7", device(254, 7))];
        let other = devices(&OTHER);
        let only_plain = format!("{HEAD}/dev/zram7 partition\t1048572\t0\t100\n");
        assert_eq!(judged(&only_plain, sys.path(), &other), Swap::Kept);

        // zram that writes out to a device is a disk.
        sys.write(zram, "backing_dev", "/dev/sda3\n");
        let only_zram = format!("{HEAD}/dev/zram0 partition\t1048572\t0\t100\n");
        assert_eq!(judged(&only_zram, sys.path(), &known), Swap::OnDisk);
    }

    // Fails if one kept area is enough (`all_kept |= kept`).
    #[test]
    fn one_area_in_clear_is_enough_for_the_warning() {
        let sys = Sys::new();
        sys.write(device(254, 0), "backing_dev", "none\n");
        static KNOWN: [(&str, Device); 2] =
            [("/dev/zram0", device(254, 0)), ("/dev/sda2", device(8, 2))];
        let known = devices(&KNOWN);
        let both = format!(
            "{HEAD}/dev/zram0 partition\t1048572\t0\t100\n/dev/sda2 partition\t1048572\t0\t-2\n"
        );
        assert_eq!(judged(&both, sys.path(), &known), Swap::OnDisk);
    }

    #[test]
    fn a_volume_is_kept_only_if_everything_below_it_is_encrypted() {
        let sys = Sys::new();
        // A logical volume on an encrypted device.
        let volume = device(253, 2);
        let crypt = device(253, 0);
        sys.write(volume, "dm/uuid", "LVM-made-up\n");
        sys.stands_on(volume, "dm-0", crypt);
        sys.write(crypt, "dm/uuid", "CRYPT-LUKS2-made-up\n");
        static KNOWN: [(&str, Device); 1] = [("/dev/dm-2", device(253, 2))];
        let known = devices(&KNOWN);
        let swaps = format!("{HEAD}/dev/dm-2 partition\t1048572\t0\t-2\n");
        assert_eq!(judged(&swaps, sys.path(), &known), Swap::Kept);

        // A second device below it that is not encrypted.
        sys.stands_on(volume, "sdb1", device(8, 17));
        assert_eq!(judged(&swaps, sys.path(), &known), Swap::OnDisk);
    }

    #[test]
    fn a_name_with_a_space_is_read_as_the_kernel_writes_it() {
        assert_eq!(unescaped("/mnt/my\\040swap"), "/mnt/my swap");
        assert_eq!(unescaped("/plain"), "/plain");
        assert_eq!(unescaped("/odd\\"), "/odd\\");
        assert_eq!(unescaped("/odd\\9zz"), "/odd\\9zz");
    }

    #[test]
    fn the_numbers_of_a_device_are_split_as_the_system_does() {
        // 8:2 (`/dev/sda2`) and 259:1 (an NVMe partition) as `st_rdev`.
        assert_eq!(Device::of(0x0802), device(8, 2));
        assert_eq!(Device::of(0x10301), device(259, 1));
        assert_eq!(numbers_of("253:0\n"), Some(device(253, 0)));
        assert_eq!(numbers_of("no numbers"), None);
    }
}
