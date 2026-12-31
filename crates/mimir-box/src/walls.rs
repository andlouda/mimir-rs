//! The walls of the box: the namespaces, what a program finds in place of
//! what is outside, and a directory of terminals of its own.
//!
//! Everything here happens in the outer process, before anything is started
//! inside. Each step fails closed: the caller ends, and nothing runs.
//!
//! **Why the program cannot take the walls down.** To undo a mount it would
//! need `CAP_SYS_ADMIN` in the user namespace that owns the mounts. Whoever
//! is not root there loses every capability with `exec`, none is handed on
//! as an ambient one, and `no_new_privs` keeps it so. In a user namespace of
//! its own making a program has that capability, but the kernel locks the
//! mounts it takes along there (`MNT_LOCKED`): they come off together or not
//! at all. For root none of this holds, so there is no box for root.
//!
//! **Why it cannot move them away.** The kernel refuses to rename, remove or
//! replace a directory entry that is a mount point in the namespace of
//! whoever asks (`EBUSY`: `is_local_mountpoint`, asked in `vfs_rename`,
//! `vfs_rmdir` and `vfs_unlink`), under whatever name it is reached. A cover
//! is one; the directories above it are not by themselves. So every one of
//! them that the user could rename is bound onto itself ([`Plan::hold`]).

use std::ffi::CStr;
use std::io;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::path::{Component, Path, PathBuf};

use rustix::fs::{FileType, Mode, OFlags, StatVfsMountFlags};
use rustix::io::Errno;
use rustix::mount::{
    mount, mount_bind, mount_bind_recursive, mount_change, mount_remount, unmount, MountFlags,
    MountPropagationFlags, UnmountFlags,
};
use rustix::pty::OpenptFlags;
use rustix::rand::GetRandomFlags;
use rustix::thread::CapabilitySet;

use crate::other_ways::Mounts;
use crate::plan::{Hide, Laid, Laying, LetIn, Own, Plan};
use crate::{left_behind, sys, Refused, Step};

/// Where the terminals are.
const TERMINALS: &str = "/dev/pts";
/// Where the processes are. The outer process stands in the one of the
/// machine to the end; the first one inside gets its own over it
/// ([`enter`]).
const PROCESSES: &str = "/proc";
/// The kinds of mounts that show the terminals and the processes of the
/// machine. One of them at another name than the two above leads past what
/// a box has for itself: a build environment keeps such mounts.
const OF_THE_MACHINE: [&str; 2] = ["devpts", "proc"];
/// What the system says a file system is that makes copies of whole
/// directories for whoever owns them (btrfs).
const COPIES_WHOLE: i64 = 0x9123_683E;
/// The number of the directory such a copy can be made of: the first of a
/// part of the disk that is kept by itself (a subvolume).
const BEGINS_A_PART: u64 = 256;
/// The most links that are followed on one way, as the kernel has it.
const MOST_LINKS: usize = 40;
/// The device every program asks for a new terminal.
const NEW_TERMINAL: &str = "/dev/ptmx";
/// An empty file that lies over what is no directory, for the time it is
/// made: the directory of terminals is covered anyway.
const BLANK: &str = "/dev/pts/blank";
/// Where the system shows its groups of processes. A group that is the
/// user's can be ended and frozen by writing into it, with every process of
/// every pane in it; reading it stays, because programs look up their limits
/// there.
const CONTROL_GROUPS: [&str; 3] = [
    "/sys/fs/cgroup",
    "/sys/fs/cgroup/unified",
    "/sys/fs/cgroup/systemd",
];
/// How the directory begins that a box has in the place of a shared one.
pub const FRESH: &str = "mimir-box-";
/// What nobody needs on a mount that only covers something.
const INERT: MountFlags = MountFlags::NOSUID
    .union(MountFlags::NODEV)
    .union(MountFlags::NOEXEC);

/// What was built: a terminal inside the box, with the end this process holds
/// and the end the program gets.
pub(crate) struct Built {
    pub(crate) ours: OwnedFd,
    pub(crate) theirs: OwnedFd,
    /// Removed when this goes, so it has to outlive the box.
    pub(crate) fresh: Vec<Fresh>,
    pub(crate) laid: Laid,
}

/// Builds the box around this process and opens a terminal in it.
pub(crate) fn build(plan: &Plan) -> Result<Built, Refused> {
    let at = |step: Step| move |error: io::Error| Refused::at(step, error);
    // Before the namespaces are left: afterwards the numbers are not mapped
    // yet, and the system would name the one it has for nobody.
    let user = rustix::process::geteuid().as_raw();
    let group = rustix::process::getegid().as_raw();
    let (user, group) = numbers(user, group)?;
    sys::leave_the_namespaces().map_err(at(Step::Namespaces))?;
    // The kernel takes the group only from a process that has given up
    // changing its further groups. Those stay in force for access.
    say("/proc/self/setgroups", "deny").map_err(at(Step::Numbers))?;
    say("/proc/self/uid_map", &user).map_err(at(Step::Numbers))?;
    say("/proc/self/gid_map", &group).map_err(at(Step::Numbers))?;
    // Nothing mounted from here on is seen outside, and nothing mounted
    // outside comes in.
    let alone = MountPropagationFlags::PRIVATE | MountPropagationFlags::REC;
    mount_change("/", alone).map_err(|error| Refused::at(Step::Mounts, error.into()))?;
    let (fresh, laid) = lay_out(plan)?;
    let (ours, theirs) = open_terminal().map_err(at(Step::Terminal))?;
    Ok(Built {
        ours,
        theirs,
        fresh,
        laid,
    })
}

/// What the namespace is told of the numbers of the user and the group: each
/// stays what it is, and there is no other. Nothing for root, who would keep
/// every right in the box and could take the walls down (finding A9): without
/// these lines there is no way on.
pub(crate) fn numbers(user: u32, group: u32) -> Result<(String, String), Refused> {
    if user == 0 {
        let why = io::Error::other("root keeps every right in a box");
        return Err(Refused::at(Step::Root, why));
    }
    let only = |number: u32| format!("{number} {number} 1");
    Ok((only(user), only(group)))
}

/// Writes one of the small files that set a namespace up. The kernel wants
/// it whole, in one write.
fn say(file: &str, text: &str) -> io::Result<()> {
    let opened = rustix::fs::open(file, OFlags::WRONLY | OFlags::CLOEXEC, Mode::empty())?;
    let written = rustix::io::write(&opened, text.as_bytes())?;
    if written == text.len() {
        Ok(())
    } else {
        Err(io::ErrorKind::WriteZero.into())
    }
}

/// Does everything the plan says. Gives back the directories that were made
/// outside; where a step fails they are removed at once.
fn lay_out(plan: &Plan) -> Result<(Vec<Fresh>, Laid), Refused> {
    // Before anything is mounted here: only what was there leads to a place
    // under another name.
    let mounts = std::fs::read("/proc/self/mountinfo")
        .and_then(|text| Mounts::read(text).ok_or_else(|| io::ErrorKind::InvalidData.into()))
        .map_err(|error| Refused::at(Step::Mounts, error))?;
    let blank = make_blank().map_err(|error| Refused::at(Step::Mounts, error))?;
    // Before anything is covered: a place of which the user can have a copy
    // made is hidden by no cover.
    for place in &plan.hide {
        if !is_reached(&place.path).map_err(refused(&place.path))? {
            continue;
        }
        if copy_leads_past(&place.path).map_err(refused(&place.path))? {
            return Err(Refused {
                step: Step::Snapshot,
                error: io::Error::other("a snapshot of the directories above shows it"),
                path: Some(place.path.clone()),
            });
        }
    }
    // A cover that lies above a directory the box gets its own of is laid
    // first: its own one is then made in what the cover lets in, and comes
    // off again by the name it has there (`Fresh`).
    let lies_above = |place: &Hide| {
        let below = |own: &Own| own.path != place.path && own.path.starts_with(&place.path);
        plan.own.iter().any(below)
    };
    let mut laying = Laying::default();
    let hide = |place: &Hide, laying: &mut Laying| -> Result<(), Refused> {
        // Behind a directory of somebody else's that is closed to the user
        // there is nothing to cover: nobody in the box gets there either.
        if !is_reached(&place.path).map_err(refused(&place.path))? {
            return Ok(());
        }
        let elsewhere =
            seen_elsewhere(&place.path, &mounts, blank).map_err(refused(&place.path))?;
        cover(place, blank, laying).map_err(refused(&place.path))?;
        for other in elsewhere {
            cover_whole(&other, blank).map_err(refused(&other))?;
        }
        Ok(())
    };
    for place in plan.hide.iter().filter(|place| lies_above(place)) {
        hide(place, &mut laying)?;
    }
    let mut fresh = Vec::new();
    for own in &plan.own {
        let elsewhere = seen_elsewhere(&own.path, &mounts, blank).map_err(refused(&own.path))?;
        fresh.extend(replace(own, &mut laying).map_err(refused(&own.path))?);
        for other in elsewhere {
            cover_whole(&other, blank).map_err(refused(&other))?;
        }
    }
    for path in &plan.hold {
        hold(path).map_err(refused(path))?;
    }
    for path in &plan.read_only {
        let elsewhere = seen_elsewhere(path, &mounts, blank).map_err(refused(path))?;
        for path in std::iter::once(path).chain(&elsewhere) {
            close(path).map_err(refused(path))?;
        }
    }
    for place in plan.hide.iter().filter(|place| !lies_above(place)) {
        hide(place, &mut laying)?;
    }
    // The terminals and the processes of the machine under any other name.
    // Those at the two names every program uses get the box's own.
    for kind in OF_THE_MACHINE {
        for at in mounts.of_kind(kind) {
            let usual = [TERMINALS, PROCESSES]
                .iter()
                .any(|name| at == Path::new(name));
            if !usual && is_reached(&at).map_err(refused(&at))? {
                cover_whole(&at, blank).map_err(refused(&at))?;
            }
        }
    }
    for socket in &plan.sockets {
        // The second line: the guard judges a socket by its file, whatever
        // name leads there (`crate::files`). One that cannot be covered makes
        // no box fail, or any program could keep every box from being made
        // with a socket behind a directory it has closed.
        let _ = cover_socket(socket, &mounts, blank);
    }
    // Where the blank file was bound it stays.
    unmount(TERMINALS, UnmountFlags::DETACH)
        .map_err(|error| Refused::at(Step::Mounts, error.into()))?;
    for groups in CONTROL_GROUPS {
        let groups = Path::new(groups);
        only_read_mount(groups).map_err(refused(groups))?;
    }
    let laid = laying
        .finished(&plan.answers)
        .map_err(|error| Refused::at(Step::Mounts, error))?;
    Ok((fresh, laid))
}

/// That this place could not be hidden, for the error of the system.
fn refused(path: &Path) -> impl FnOnce(io::Error) -> Refused {
    let path = path.to_owned();
    move |error| Refused {
        step: Step::Hide,
        error,
        path: Some(path),
    }
}

/// Makes the empty file for what is no directory, and says which file it is.
fn make_blank() -> io::Result<(u64, u64)> {
    let settings = Some(c"mode=0700,size=64k");
    mount("tmpfs", TERMINALS, "tmpfs", INERT, settings)?;
    // For nobody to read or write; bound read-only below, so that its owner
    // cannot open it up either.
    let made = rustix::fs::open(
        BLANK,
        OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    identity(&made)
}

/// The path of an open descriptor of this process, which leads to exactly
/// what was opened, whatever has happened to its name since.
fn through(descriptor: &OwnedFd) -> String {
    format!("/proc/self/fd/{}", descriptor.as_raw_fd())
}

/// Opens a place without reading it. `None` where there is nothing. A place
/// behind a directory that is closed to the user is an error: if the
/// directory is the user's, a program inside could open it again.
pub(crate) fn look_at(path: &Path) -> io::Result<Option<OwnedFd>> {
    match rustix::fs::open(path, OFlags::PATH | OFlags::CLOEXEC, Mode::empty()) {
        Ok(opened) => Ok(Some(opened)),
        Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// Which file it is.
pub(crate) fn identity(of: &OwnedFd) -> io::Result<(u64, u64)> {
    let seen = rustix::fs::fstat(of)?;
    // The width of the device number is not the same on every platform.
    #[allow(clippy::unnecessary_cast, clippy::useless_conversion)]
    let identity = (seen.st_dev as u64, seen.st_ino as u64);
    Ok(identity)
}

fn is_directory(of: &OwnedFd) -> io::Result<bool> {
    let mode = rustix::fs::fstat(of)?.st_mode;
    Ok(FileType::from_raw_mode(mode) == FileType::Directory)
}

/// The other names under which this place, or a part of it, is seen right now
/// (`crate::other_ways`). They are covered as well, and nothing of them stays.
/// An error where one of them cannot be told or cannot be looked at and a
/// program in the box could get there (finding L1).
fn seen_elsewhere(path: &Path, mounts: &Mounts, blank: (u64, u64)) -> io::Result<Vec<PathBuf>> {
    let Some(under) = look_at(path)? else {
        return Ok(Vec::new());
    };
    if identity(&under)? == blank {
        return Ok(Vec::new());
    }
    let mut names: Vec<PathBuf> = Vec::new();
    // The place itself, and then each layer it is found in: a layer lies on
    // a file system that may be mounted a second time itself.
    let mut left = vec![under];
    while let Some(under) = left.pop() {
        let this = identity(&under)?;
        // Its own name, whatever links led to it.
        let whole = std::fs::read_link(through(&under))?;
        for name in mounts.other_names(&whole) {
            // One behind a closed directory of somebody else's is reached by
            // nobody (an engine for containers keeps such mounts).
            if !is_reached(&name)? {
                continue;
            }
            let Some(other) = look_at(&name)? else {
                continue;
            };
            // The same, or a part of it at a mount of its own. Anything else
            // at that name lies over it already.
            let is_it = identity(&other)? == this || mounts.begins_at(&name);
            if is_it && !names.contains(&name) {
                names.push(name);
            }
        }
        // In the layers of an overlay the same name is another file, with
        // what was written to it: whatever is there is covered.
        let layers = mounts
            .layer_names(&whole)
            .ok_or_else(|| io::Error::other("a layer it is written into has no name here"))?;
        for name in layers {
            if names.contains(&name) || !is_reached(&name)? {
                continue;
            }
            if let Some(layer) = look_at(&name)? {
                names.push(name);
                left.push(layer);
            }
        }
    }
    Ok(names)
}

/// Whether there is something at this name that a program in the box could
/// reach. Behind a directory that is closed to the user there is nothing for
/// them, unless the directory is their own: then it could be opened again
/// from inside, and that is an error.
fn is_reached(path: &Path) -> io::Result<bool> {
    match look_at(path) {
        Ok(found) => Ok(found.is_some()),
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            let user = rustix::process::geteuid().as_raw();
            match owner_of_what_is_closed(path, MOST_LINKS) {
                Some(owner) if owner != user => Ok(false),
                _ => Err(error),
            }
        }
        Err(error) => Err(error),
    }
}

/// Whose the directory is that keeps the user from this path: the nearest one
/// above it that can be asked about. A link on the way that leads behind the
/// closed directory is followed by hand: the directory the link lies in says
/// nothing of that one (finding L3). `None` where nobody can say.
fn owner_of_what_is_closed(path: &Path, links: usize) -> Option<u32> {
    for one in path.ancestors() {
        if let Ok(seen) = rustix::fs::stat(one) {
            return Some(seen.st_uid);
        }
        if let Ok(target) = std::fs::read_link(one) {
            let behind = one.parent()?.join(target);
            return owner_of_what_is_closed(&behind, links.checked_sub(1)?);
        }
    }
    None
}

/// Covers this name where a socket is there that can be reached, and every
/// other name it has over a second mount or in a layer (finding M3).
fn cover_socket(path: &Path, mounts: &Mounts, blank: (u64, u64)) -> io::Result<()> {
    if !is_socket(path)? {
        // Covered already, or the name is something else by now.
        return Ok(());
    }
    let elsewhere = seen_elsewhere(path, mounts, blank)?;
    for name in std::iter::once(path).chain(elsewhere.iter().map(PathBuf::as_path)) {
        cover_whole(name, blank)?;
    }
    Ok(())
}

/// Whether a socket is at this name that a program in the box could reach.
fn is_socket(path: &Path) -> io::Result<bool> {
    if !is_reached(path)? {
        return Ok(false);
    }
    let Some(under) = look_at(path)? else {
        return Ok(false);
    };
    let mode = rustix::fs::fstat(&under)?.st_mode;
    Ok(FileType::from_raw_mode(mode) == FileType::Socket)
}

/// Whether the user can have a copy made of the directories this place lies
/// in, which would show it without any cover: on btrfs whoever owns the first
/// directory of a subvolume can make a snapshot of all of it, also from inside
/// a box, and no mount is copied along. A place that is not there, or on
/// another kind of file system, has no such copy. Where the first directory
/// is not among those above (only a part of the subvolume is mounted there),
/// nobody can say whose it is: that counts as theirs (finding L2).
fn copy_leads_past(path: &Path) -> io::Result<bool> {
    let Some(under) = look_at(path)? else {
        return Ok(false);
    };
    // The width of the number is not the same on every platform.
    #[allow(clippy::useless_conversion, clippy::unnecessary_fallible_conversions)]
    let kind = i64::try_from(rustix::fs::fstatfs(&under)?.f_type).ok();
    if kind != Some(COPIES_WHOLE) {
        return Ok(false);
    }
    let user = rustix::process::geteuid().as_raw();
    let (device, mut number) = identity(&under)?;
    let mut owner = rustix::fs::fstat(&under)?.st_uid;
    let mut above = path.parent();
    // Upwards to the first directory of the subvolume: the copy is made of
    // that one. Where another file system begins, or the top is reached,
    // it is not to be seen here.
    while number != BEGINS_A_PART {
        let Some(directory) = above else {
            return Ok(true);
        };
        let seen = rustix::fs::stat(directory)?;
        #[allow(clippy::unnecessary_cast, clippy::useless_conversion)]
        let (on, this) = (seen.st_dev as u64, seen.st_ino as u64);
        if on != device {
            return Ok(true);
        }
        number = this;
        owner = seen.st_uid;
        above = directory.parent();
    }
    Ok(owner == user)
}

/// Whether a place now leads to something else than before.
fn has_changed(path: &Path, before: (u64, u64)) -> io::Result<()> {
    match look_at(path)? {
        Some(now) if identity(&now)? != before => Ok(()),
        // The name leads to what was to be covered: it was changed while
        // this ran, or the mount went somewhere else.
        _ => Err(io::Error::other("it can still be seen")),
    }
}

/// Covers all of a place.
fn cover_whole(path: &Path, blank: (u64, u64)) -> io::Result<()> {
    // Nothing is let in, so there is nothing to keep.
    cover(&Hide::whole(path), blank, &mut Laying::default())
}

/// Covers one place, and looks afterwards whether it is covered.
fn cover(place: &Hide, blank: (u64, u64), laying: &mut Laying) -> io::Result<()> {
    let Some(under) = look_at(&place.path)? else {
        return Ok(());
    };
    let before = identity(&under)?;
    // Covered under another name of it (`/run` and `/var/run`).
    if before == blank {
        return Ok(());
    }
    if is_directory(&under)? {
        // Opened before anything lies over them.
        let let_in = opened(&under, &place.let_in)?;
        let settings = Some(c"mode=0700,size=1m");
        mount("tmpfs", through(&under), "tmpfs", INERT, settings)?;
        put_in(&place.path, let_in, place.writable, laying)?;
        for (name, names) in &place.links {
            // One name in the directory itself, and never over what was put
            // in: the system refuses a name that is there.
            if name.components().count() != 1 || name.file_name().is_none() {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            rustix::fs::symlink(names, place.path.join(name))?;
        }
        if place.writable {
            laying.note_own(&place.path)?;
        } else {
            close_mount(&place.path, MountFlags::empty())?;
        }
    } else {
        mount_bind(BLANK, through(&under))?;
        close_mount(&place.path, MountFlags::empty())?;
    }
    has_changed(&place.path, before)
}

/// Opens what is let in of a place. A link is not followed: it could name
/// anything.
fn opened<'a>(under: &OwnedFd, let_in: &'a [LetIn]) -> io::Result<Vec<(&'a LetIn, OwnedFd)>> {
    let flags = OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut found = Vec::new();
    for one in let_in {
        let plain = one
            .name
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
        if !plain || one.name.as_os_str().is_empty() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        match rustix::fs::openat(under, &one.name, flags, Mode::empty()) {
            Ok(inside) => {
                let mode = rustix::fs::fstat(&inside)?.st_mode;
                if FileType::from_raw_mode(mode) != FileType::Symlink {
                    found.push((one, inside));
                }
            }
            Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP | Errno::ACCESS) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(found)
}

/// Binds what was opened to its name below `top`, which is empty. Where a
/// program can write below `top` the directories made on the way are held:
/// none of them is moved away, and nothing else is laid at a name that was
/// let in (finding H2).
fn put_in(
    top: &Path,
    let_in: Vec<(&LetIn, OwnedFd)>,
    is_written_in: bool,
    laying: &mut Laying,
) -> io::Result<()> {
    let make = |directory: &Path| match rustix::fs::mkdir(directory, Mode::RWXU) {
        Ok(()) => Ok(true),
        Err(Errno::EXIST) => Ok(false),
        Err(error) => Err(io::Error::from(error)),
    };
    for (one, inside) in let_in {
        let mut above = top.to_owned();
        for part in one.name.parent().into_iter().flat_map(Path::components) {
            above.push(part);
            if make(&above)? && is_written_in {
                hold(&above)?;
            }
        }
        let shown = top.join(&one.name);
        if is_directory(&inside)? {
            make(&shown)?;
        } else if look_at(&shown)?.is_none() {
            // Only where nothing is there: what lies in something that was put
            // in before is there with it, and a socket or a program that runs
            // cannot be opened to be written (finding N1).
            let flags = OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::CLOEXEC;
            rustix::fs::open(&shown, flags, Mode::RUSR | Mode::WUSR)?;
        }
        mount_bind_recursive(through(&inside), &shown)?;
        if one.read_only {
            close_mount(&shown, flags_of(&inside)?)?;
        }
        laying
            .let_in
            .push((shown, identity(&inside)?, one.read_only));
    }
    Ok(())
}

/// A directory of a box, made where the shared one is that it takes the place
/// of. Goes with this value.
pub(crate) struct Fresh {
    /// The shared directory itself, past what lies over it here.
    shared: OwnedFd,
    name: String,
    path: PathBuf,
    /// Says that its box is there (`crate::left_behind`).
    _held: Option<OwnedFd>,
}

impl Fresh {
    /// Its path past the mount on it.
    fn outside(&self) -> String {
        format!("{}/{}", through(&self.shared), self.name)
    }
}

impl Drop for Fresh {
    fn drop(&mut self) {
        // What was let in comes off first, or its files would be removed.
        // Where that is not certain nothing is touched, and the directory
        // stays.
        let is_bare = || -> io::Result<bool> {
            if self.path.as_os_str().is_empty() {
                return Ok(true);
            }
            unmount(&self.path, UnmountFlags::DETACH)?;
            let shared = identity(&self.shared)?;
            Ok(look_at(&self.path)?.is_some_and(|now| identity(&now).ok() == Some(shared)))
        };
        if is_bare().unwrap_or(false) {
            let _ = std::fs::remove_dir_all(self.outside());
        }
    }
}

/// Gives the box a directory of its own in the place of a shared one.
fn replace(own: &Own, laying: &mut Laying) -> io::Result<Option<Fresh>> {
    let Some(shared) = look_at(&own.path)? else {
        return Ok(None);
    };
    let before = identity(&shared)?;
    let let_in = opened(&shared, &own.let_in)?;
    let mut random = [0_u8; 8];
    if rustix::rand::getrandom(&mut random, GetRandomFlags::empty())? != random.len() {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    let name = format!("{FRESH}{:016x}", u64::from_ne_bytes(random));
    // For the user alone from the start, and never one that is there.
    rustix::fs::mkdirat(&shared, &name, Mode::RWXU)?;
    let mut fresh = Fresh {
        shared,
        name,
        // Nothing is mounted yet that would have to come off.
        path: PathBuf::new(),
        _held: None,
    };
    fresh._held = Some(left_behind::hold(&fresh.shared, &fresh.name)?);
    mount_bind(fresh.outside(), through(&fresh.shared))?;
    fresh.path = own.path.clone();
    laying.note_own(&own.path)?;
    put_in(&own.path, let_in, true, laying)?;
    has_changed(&own.path, before)?;
    Ok(Some(fresh))
}

/// Makes a directory one that cannot be renamed or removed in the box: a
/// mount point, with itself on it.
fn hold(path: &Path) -> io::Result<()> {
    if let Some(directory) = look_at(path)? {
        mount_bind_recursive(through(&directory), through(&directory))?;
    }
    Ok(())
}

/// The same for a file or a directory whose content is not to change either.
fn close(path: &Path) -> io::Result<()> {
    if let Some(place) = look_at(path)? {
        mount_bind_recursive(through(&place), through(&place))?;
        let flags = MountFlags::BIND | MountFlags::RDONLY | flags_of(&place)?;
        mount_remount(path, flags, c"")?;
    }
    Ok(())
}

/// Makes a mount that is there one that is only read. A place that is no
/// mount is left as it is.
fn only_read_mount(path: &Path) -> io::Result<()> {
    let Some(seen) = look_at(path)? else {
        return Ok(());
    };
    match close_mount(path, flags_of(&seen)?) {
        // Not a mount: nothing of the kind is there.
        Err(error) if error.raw_os_error() == Some(Errno::INVAL.raw_os_error()) => Ok(()),
        other => other,
    }
}

/// The flags of the mount something lies on that the kernel does not let go
/// in a new user namespace: whoever changes the mount has to say them again.
fn flags_of(inside: &OwnedFd) -> io::Result<MountFlags> {
    let seen = rustix::fs::fstatvfs(inside)?.f_flag;
    let mut flags = MountFlags::empty();
    for (has, flag) in [
        (StatVfsMountFlags::RDONLY, MountFlags::RDONLY),
        (StatVfsMountFlags::NOSUID, MountFlags::NOSUID),
        (StatVfsMountFlags::NODEV, MountFlags::NODEV),
        (StatVfsMountFlags::NOEXEC, MountFlags::NOEXEC),
        (StatVfsMountFlags::NOATIME, MountFlags::NOATIME),
        (StatVfsMountFlags::NODIRATIME, MountFlags::NODIRATIME),
        (StatVfsMountFlags::RELATIME, MountFlags::RELATIME),
    ] {
        if seen.contains(has) {
            flags |= flag;
        }
    }
    Ok(flags)
}

/// Makes the mount at `path` one that is only read, and nothing on it runs.
fn close_mount(path: &Path, with: MountFlags) -> io::Result<()> {
    let flags = MountFlags::BIND | MountFlags::RDONLY | INERT | with;
    mount_remount(path, flags, c"")?;
    Ok(())
}

/// Mounts a directory of terminals that only this box has and opens the
/// first one in it: our end, and the program's.
fn open_terminal() -> io::Result<(OwnedFd, OwnedFd)> {
    mount(
        "devpts",
        TERMINALS,
        "devpts",
        MountFlags::NOSUID | MountFlags::NOEXEC,
        Some(c"newinstance,ptmxmode=0666,mode=0600"),
    )?;
    let new_here = format!("{TERMINALS}/ptmx");
    // Where the name is a link, it leads into the directory of terminals and
    // so to the new one already.
    let is_link = rustix::fs::lstat(NEW_TERMINAL)
        .is_ok_and(|seen| FileType::from_raw_mode(seen.st_mode) == FileType::Symlink);
    if !is_link {
        mount_bind(new_here.as_str(), NEW_TERMINAL)?;
    }
    let ours = rustix::fs::open(
        new_here.as_str(),
        OFlags::RDWR | OFlags::NOCTTY | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    rustix::pty::unlockpt(&ours)?;
    // Asked of our end and not opened by a name: it is the other end of
    // this very terminal.
    let flags = OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC;
    let theirs = rustix::pty::ioctl_tiocgptpeer(ours.as_fd(), flags)?;
    Ok((ours, theirs))
}

/// What the first process inside does before it becomes one: it gets mounts
/// of its own and, over the `/proc` of outside, one that knows only the
/// processes of this box. From here on it gains no right, and it goes when
/// the outer process goes.
///
/// Of the rights it has over the box it keeps one over the `exec` that
/// follows ([`keep_one_right`]), for its hand. Every other one ends there, as
/// before.
///
/// Runs between `fork` and `exec`: system calls only. A failure says which
/// step it was.
pub(crate) fn enter() -> Result<(), (u8, Errno)> {
    let at = |step: Step| move |error: Errno| (step.number(), error);
    rustix::process::set_parent_process_death_signal(Some(rustix::process::Signal::KILL))
        .map_err(at(Step::Start))?;
    // Mounts of its own once more: the outer process keeps the `/proc` it
    // stands in.
    sys::leave_the_mounts().map_err(at(Step::Proc))?;
    mount(c"proc", c"/proc", c"proc", INERT, None::<&CStr>).map_err(at(Step::Proc))?;
    // Away from the terminal of the pane.
    rustix::process::setsid().map_err(at(Step::Start))?;
    rustix::thread::set_no_new_privs(true).map_err(at(Step::Start))?;
    keep_one_right().map_err(at(Step::Guard))
}

/// Keeps the right to name who sent a message (`CAP_SYS_ADMIN` over the
/// namespaces of the box, `unix(7)`) over the `exec` that follows: only what
/// a process hands on by itself outlasts one (`capabilities(7)`, the ambient
/// set). The first process inside leaves it to one thread, its hand, and
/// gives it up in the thread that starts the program before anything is
/// started (`crate::hand::begin_inside`).
///
/// System calls only.
fn keep_one_right() -> Result<(), Errno> {
    let mut sets = rustix::thread::capabilities(None)?;
    sets.inheritable |= CapabilitySet::SYS_ADMIN;
    rustix::thread::set_capabilities(None, sets)?;
    rustix::thread::configure_capability_in_ambient_set(CapabilitySet::SYS_ADMIN, true)
}
