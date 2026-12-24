//! Directories that are held open, and the files in them.
//!
//! Every step below the home starts at a directory that is open already and
//! goes to one name in it, without following a link. What was looked at is
//! what is used: whoever swaps a directory for a link afterwards changes
//! nothing about where a file goes (finding R14 of the seventh review).
//!
//! The way is walked name by name and not with one `openat2`: each
//! directory on it has to be looked at anyway, a walk that never follows a
//! link is as strict as `RESOLVE_NO_SYMLINKS`, and it works on kernels
//! before 5.6 and in containers that bar `openat2`.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags};
use rustix::io::Errno;

use super::message::{Code, Message, Said};
use crate::installed::sha256_of;
use crate::secrets::hex;

/// Who may write besides the owner. Access lists are in these bits too: for
/// a directory with one, the bits of the group are its mask, the most that
/// any named user or group gets (`man 5 acl`, "Correspondence between ACL
/// entries and file permission bits"). So `chmod go-w` takes the right from
/// all of them.
const OTHERS_WRITE: u32 = 0o022;
/// The rights of a directory that is made here.
const OWN_DIRECTORY: Mode = Mode::RWXU;
/// No text file of the installer is larger.
const MOST_TEXT_BYTES: u64 = 64 * 1024;
/// How deep a tree may be that is removed. Mimir's own is far below.
const MOST_LEVELS: usize = 64;

/// A directory that is held open. It is a plain directory of the user that
/// nobody else may write into, as it was when it was opened.
#[derive(Debug)]
pub(super) struct Directory {
    file: File,
    pub path: PathBuf,
}

/// A file as it was found.
#[derive(Debug)]
pub(super) struct Seen {
    pub sha256: String,
    pub mode: u32,
    pub file: File,
}

fn directory_flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}

/// Neither a link nor a pipe holds up whoever opens with these.
fn file_flags() -> OFlags {
    OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC
}

/// A name nobody can know before it is there.
pub(super) fn random_name(start: &str) -> io::Result<OsString> {
    let mut random = [0_u8; 16];
    File::open("/dev/urandom")?.read_exact(&mut random)?;
    Ok(OsString::from(format!("{start}{}", hex(&random))))
}

/// Opens a regular file by its path, for reading: a source of the
/// installation. No link is followed at its end.
pub(super) fn open_source(path: &Path) -> Said<File> {
    let file = match rustix::fs::open(path, file_flags(), Mode::empty()) {
        Ok(opened) => File::from(opened),
        Err(Errno::LOOP) => return Err(Message::about(Code::IsALink, path)),
        Err(Errno::NOENT) => return Err(Message::about(Code::Missing, path)),
        Err(errno) => return Err(Message::system(&errno.into(), path)),
    };
    let metadata = file
        .metadata()
        .map_err(|error| Message::system(&error, path))?;
    if !metadata.is_file() {
        return Err(Message::about(Code::NotAFile, path));
    }
    Ok(file)
}

impl Directory {
    /// The user's home. What is above it belongs to the system, as for
    /// `sshd` (`StrictModes`): links there are followed.
    pub fn home(path: &Path) -> Said<Self> {
        match rustix::fs::open(path, directory_flags(), Mode::empty()) {
            Ok(opened) => Self::checked(File::from(opened), path.to_owned()),
            Err(Errno::LOOP | Errno::NOTDIR) => {
                let link = path
                    .symlink_metadata()
                    .is_ok_and(|found| found.file_type().is_symlink());
                let code = if link {
                    Code::IsALink
                } else {
                    Code::NotADirectory
                };
                Err(Message::about(code, path))
            }
            Err(Errno::NOENT) => Err(Message::about(Code::NoHome, path)),
            Err(errno) => Err(Message::system(&errno.into(), path)),
        }
    }

    fn checked(file: File, path: PathBuf) -> Said<Self> {
        let metadata = file
            .metadata()
            .map_err(|error| Message::system(&error, &path))?;
        if metadata.uid() != rustix::process::getuid().as_raw() {
            return Err(Message::about(Code::NotYours, &path));
        }
        if metadata.mode() & OTHERS_WRITE != 0 {
            return Err(Message::about(Code::OthersMayWrite, &path));
        }
        Ok(Self { file, path })
    }

    fn failed(&self, error: impl Into<io::Error>, name: &OsStr) -> Message {
        Message::system(&error.into(), &self.path.join(name))
    }

    /// The kind of what has this name, without following a link; `None` if
    /// nothing has it.
    pub fn kind(&self, name: &OsStr) -> Said<Option<FileType>> {
        match rustix::fs::statat(&self.file, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(found) => Ok(Some(FileType::from_raw_mode(found.st_mode))),
            Err(Errno::NOENT) => Ok(None),
            Err(errno) => Err(self.failed(errno, name)),
        }
    }

    pub fn has(&self, name: impl AsRef<OsStr>) -> Said<bool> {
        Ok(self.kind(name.as_ref())?.is_some())
    }

    /// The directory of this name, checked; `None` if nothing has the name.
    pub fn step(&self, name: impl AsRef<OsStr>) -> Said<Option<Self>> {
        let name = name.as_ref();
        let path = self.path.join(name);
        match rustix::fs::openat(&self.file, name, directory_flags(), Mode::empty()) {
            Ok(opened) => Self::checked(File::from(opened), path).map(Some),
            Err(Errno::NOENT) => Ok(None),
            Err(Errno::LOOP | Errno::NOTDIR) => {
                let link = self.kind(name)? == Some(FileType::Symlink);
                let code = if link {
                    Code::IsALink
                } else {
                    Code::NotADirectory
                };
                Err(Message::about(code, &path))
            }
            Err(errno) => Err(self.failed(errno, name)),
        }
    }

    /// The directory of this name, made for the user alone if it is not
    /// there. Says whether it was made.
    pub fn step_or_make(&self, name: impl AsRef<OsStr>) -> Said<(Self, bool)> {
        let name = name.as_ref();
        if let Some(found) = self.step(name)? {
            return Ok((found, false));
        }
        let made = match rustix::fs::mkdirat(&self.file, name, OWN_DIRECTORY) {
            Ok(()) => true,
            // Somebody was faster: what is there now is looked at like
            // anything else.
            Err(Errno::EXIST) => false,
            Err(errno) => return Err(self.failed(errno, name)),
        };
        self.sync()?;
        let found = self
            .step(name)?
            .ok_or_else(|| Message::about(Code::WayChanged, &self.path.join(name)))?;
        Ok((found, made))
    }

    /// The names from here to a place below.
    fn names_to(&self, place: &Path) -> Said<Vec<OsString>> {
        let outside = || Message::about(Code::OutsideHome, place);
        place
            .strip_prefix(&self.path)
            .map_err(|_| outside())?
            .components()
            .map(|part| match part {
                Component::Normal(name) => Ok(name.to_owned()),
                _ => Err(outside()),
            })
            .collect()
    }

    /// The same directory, held once more.
    pub fn again(&self) -> Said<Self> {
        let file = self
            .file
            .try_clone()
            .map_err(|error| Message::system(&error, &self.path))?;
        Ok(Self {
            file,
            path: self.path.clone(),
        })
    }

    /// Walks from here down to `place`. `None` where a part of the way is
    /// not there.
    pub fn find(&self, place: &Path) -> Said<Option<Self>> {
        let mut at = self.again()?;
        for name in self.names_to(place)? {
            match at.step(&name)? {
                Some(next) => at = next,
                None => return Ok(None),
            }
        }
        Ok(Some(at))
    }

    /// Walks from here down to `place` and makes what is missing. The paths
    /// of what it made go to `made`, also if it fails afterwards.
    pub fn make_way(&self, place: &Path, made: &mut Vec<PathBuf>) -> Said<Self> {
        let mut at = self.again()?;
        for name in self.names_to(place)? {
            let (next, new) = at.step_or_make(&name)?;
            if new {
                made.push(next.path.clone());
            }
            at = next;
        }
        Ok(at)
    }

    /// Whether this and the other are the same directory of the disk.
    pub fn is_same(&self, other: &Self) -> Said<bool> {
        let of = |directory: &Self| {
            directory
                .file
                .metadata()
                .map(|found| (found.dev(), found.ino()))
                .map_err(|error| Message::system(&error, &directory.path))
        };
        Ok(of(self)? == of(other)?)
    }

    /// Lets nobody but the user into this directory.
    pub fn for_the_user_alone(&self) -> Said<()> {
        rustix::fs::fchmod(&self.file, OWN_DIRECTORY)
            .map_err(|errno| Message::system(&errno.into(), &self.path))
    }

    /// Brings the names in this directory to the disk.
    pub fn sync(&self) -> Said<()> {
        self.file
            .sync_all()
            .map_err(|error| Message::system(&error, &self.path))
    }

    /// The names in this directory.
    pub fn names(&self) -> Said<Vec<OsString>> {
        names_in(&self.file).map_err(|error| Message::system(&error, &self.path))
    }

    /// Opens the file of this name; `None` if nothing has the name. Only a
    /// regular file of the user is one.
    pub fn open(&self, name: &OsStr) -> Said<Option<File>> {
        let path = self.path.join(name);
        let file = match rustix::fs::openat(&self.file, name, file_flags(), Mode::empty()) {
            Ok(opened) => File::from(opened),
            Err(Errno::NOENT) => return Ok(None),
            Err(Errno::LOOP) => return Err(Message::about(Code::IsALink, &path)),
            // What a socket answers.
            Err(Errno::NXIO) => return Err(Message::about(Code::NotAFile, &path)),
            Err(errno) => return Err(self.failed(errno, name)),
        };
        let metadata = file
            .metadata()
            .map_err(|error| Message::system(&error, &path))?;
        if !metadata.is_file() {
            return Err(Message::about(Code::NotAFile, &path));
        }
        if metadata.uid() != rustix::process::getuid().as_raw() {
            return Err(Message::about(Code::NotYours, &path));
        }
        Ok(Some(file))
    }

    /// Looks at the file of this name: its content and its rights.
    pub fn look(&self, name: &OsStr) -> Said<Option<Seen>> {
        let Some(file) = self.open(name)? else {
            return Ok(None);
        };
        let failed = |error: io::Error| Message::system(&error, &self.path.join(name));
        let sha256 = sha256_of(&file).map_err(failed)?;
        let mode = file.metadata().map_err(failed)?.mode() & 0o7777;
        Ok(Some(Seen { sha256, mode, file }))
    }

    /// A small file whole; `None` if nothing has the name.
    pub fn read(&self, name: &str) -> Said<Option<Vec<u8>>> {
        let name = OsStr::new(name);
        let Some(file) = self.open(name)? else {
            return Ok(None);
        };
        let mut bytes = Vec::new();
        file.take(MOST_TEXT_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| self.failed(error, name))?;
        if bytes.len() as u64 > MOST_TEXT_BYTES {
            return Err(Message::about(
                Code::ManifestDamaged,
                &self.path.join(name),
            ));
        }
        Ok(Some(bytes))
    }

    /// The file `name`, opened to be locked, made if it is not there. A pipe
    /// in its place does not hold up the run.
    pub fn open_lock(&self, name: &str) -> Said<File> {
        let name = OsStr::new(name);
        let path = self.path.join(name);
        let flags = OFlags::RDWR
            | OFlags::CREATE
            | OFlags::NOFOLLOW
            | OFlags::NONBLOCK
            | OFlags::NOCTTY
            | OFlags::CLOEXEC;
        let file = match rustix::fs::openat(&self.file, name, flags, Mode::RUSR | Mode::WUSR) {
            Ok(opened) => File::from(opened),
            Err(Errno::LOOP) => return Err(Message::about(Code::IsALink, &path)),
            Err(Errno::ISDIR | Errno::NXIO) => return Err(Message::about(Code::NotAFile, &path)),
            Err(errno) => return Err(self.failed(errno, name)),
        };
        let metadata = file
            .metadata()
            .map_err(|error| Message::system(&error, &path))?;
        if !metadata.is_file() {
            return Err(Message::about(Code::NotAFile, &path));
        }
        Ok(file)
    }

    /// Whether `file` is what has this name now.
    pub fn still_has(&self, name: &str, file: &File) -> Said<bool> {
        let name = OsStr::new(name);
        let Some(now) = self.open(name)? else {
            return Ok(false);
        };
        let of = |file: &File| file.metadata().map(|found| (found.dev(), found.ino()));
        let same = of(&now).and_then(|now| Ok(now == of(file)?));
        same.map_err(|error| self.failed(error, name))
    }

    /// A new file for the user alone. Fails if anything has the name.
    fn new_file(&self, name: &OsStr) -> Said<File> {
        let flags = OFlags::WRONLY
            | OFlags::CREATE
            | OFlags::EXCL
            | OFlags::NOFOLLOW
            | OFlags::NOCTTY
            | OFlags::CLOEXEC;
        rustix::fs::openat(&self.file, name, flags, Mode::RUSR | Mode::WUSR)
            .map(File::from)
            .map_err(|errno| self.failed(errno, name))
    }

    /// Writes a new file and brings its content to the disk.
    pub fn write(&self, name: &str, bytes: &[u8]) -> Said<()> {
        let name = OsStr::new(name);
        let mut file = self.new_file(name)?;
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|error| self.failed(error, name))
    }

    /// Copies `source` from its start into a new file, gives it its rights
    /// and brings it to the disk. What was written has to have the checksum
    /// `sha256`: it is made of the bytes as they are written, so that a
    /// source that changes meanwhile is not taken.
    pub fn copy_in(&self, source: &File, name: &OsStr, sha256: &str, mode: u32) -> Said<()> {
        use sha2::{Digest, Sha256};

        let failed = |error: io::Error| self.failed(error, name);
        let mut source = source;
        source.seek(SeekFrom::Start(0)).map_err(failed)?;
        let mut file = self.new_file(name)?;
        let mut hasher = Sha256::new();
        let mut piece = vec![0_u8; 64 * 1024];
        loop {
            let count = match source.read(&mut piece) {
                Ok(0) => break,
                Ok(count) => count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(failed(error)),
            };
            hasher.update(&piece[..count]);
            file.write_all(&piece[..count]).map_err(failed)?;
        }
        if hex(hasher.finalize().as_slice()) != sha256 {
            return Err(Message::about(Code::SourceChanged, &self.path.join(name)));
        }
        rustix::fs::fchmod(&file, Mode::from_raw_mode(mode)).map_err(|errno| failed(errno.into()))?;
        file.sync_all().map_err(failed)
    }

    /// Gives the file `from_name` of another directory a second name here:
    /// no content is copied, so this works on a full disk as well. `false`
    /// where the two directories cannot share a file.
    fn link_in(&self, from: &Self, from_name: &OsStr, name: &OsStr) -> Said<bool> {
        // Without `SYMLINK_FOLLOW`: of a link the link itself is taken, and
        // whoever looks at the new name sees that.
        let none = AtFlags::empty();
        match rustix::fs::linkat(&from.file, from_name, &self.file, name, none) {
            Ok(()) => Ok(true),
            Err(Errno::XDEV | Errno::PERM | Errno::MLINK | Errno::OPNOTSUPP | Errno::NOSYS) => {
                Ok(false)
            }
            Err(errno) => Err(self.failed(errno, name)),
        }
    }

    /// Has the file `from_name` of another directory here as well, under a
    /// new name: as a second name of the same file if `share` allows it and
    /// the file system can, else as a copy. What is here afterwards has the
    /// checksum `sha256` and the rights `mode`.
    pub fn take_in(
        &self,
        from: &Self,
        from_name: &OsStr,
        name: &OsStr,
        (sha256, mode): (&str, u32),
        share: bool,
    ) -> Said<()> {
        if !(share && self.link_in(from, from_name, name)?) {
            let source = from
                .open(from_name)?
                .ok_or_else(|| Message::about(Code::Missing, &from.path.join(from_name)))?;
            return self.copy_in(&source, name, sha256, mode);
        }
        let changed = || Message::about(Code::ChangesNow, &from.path.join(from_name));
        let seen = self.look(name)?.ok_or_else(changed)?;
        if seen.sha256 != sha256 {
            return Err(changed());
        }
        if seen.mode != mode {
            rustix::fs::fchmod(&seen.file, Mode::from_raw_mode(mode))
                .map_err(|errno| self.failed(errno, name))?;
        }
        seen.file
            .sync_all()
            .map_err(|error| self.failed(error, name))
    }

    /// Puts what has the name `from` in the place of `to`, in one step, and
    /// brings the names to the disk.
    pub fn rename(&self, from: &OsStr, to: &OsStr) -> Said<()> {
        rustix::fs::renameat(&self.file, from, &self.file, to)
            .map_err(|errno| self.failed(errno, to))?;
        // Two names of one file: then the call above does nothing and says
        // that all is well (`man 2 rename`).
        self.remove(from)?;
        self.sync()
    }

    /// Removes a file or a link; that there is none is as good.
    pub fn remove(&self, name: &OsStr) -> Said<()> {
        match rustix::fs::unlinkat(&self.file, name, AtFlags::empty()) {
            Ok(()) | Err(Errno::NOENT) => Ok(()),
            Err(errno) => Err(self.failed(errno, name)),
        }
    }

    /// Removes a directory if it is empty. What does not go stays.
    pub fn remove_if_empty(&self, name: &OsStr) {
        let _ = rustix::fs::unlinkat(&self.file, name, AtFlags::REMOVEDIR);
    }

    /// Removes a file or a whole directory, without following a link and
    /// without going into another file system. That there is none is as
    /// good.
    pub fn remove_tree(&self, name: impl AsRef<OsStr>) -> Said<()> {
        remove_below(&self.file, &self.path, name.as_ref(), None, MOST_LEVELS)
    }
}

fn names_in(directory: &File) -> io::Result<Vec<OsString>> {
    let mut names = Vec::new();
    for entry in Dir::read_from(directory)? {
        let entry = entry?;
        let name = OsStr::from_bytes(entry.file_name().to_bytes());
        if name != "." && name != ".." {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}

/// Removes `name` in the open directory `parent`. `device` is the file
/// system the removal began in; `None` at its first directory.
fn remove_below(
    parent: &File,
    parent_path: &Path,
    name: &OsStr,
    device: Option<u64>,
    levels: usize,
) -> Said<()> {
    let path = parent_path.join(name);
    let failed = |error: io::Error| Message::system(&error, &path);
    match rustix::fs::unlinkat(parent, name, AtFlags::empty()) {
        Ok(()) | Err(Errno::NOENT) => return Ok(()),
        // What Linux and what POSIX say of a directory.
        Err(Errno::ISDIR | Errno::PERM) => {}
        Err(errno) => return Err(failed(errno.into())),
    }
    let Some(levels) = levels.checked_sub(1) else {
        return Err(Message::about(Code::TooDeep, &path));
    };
    let opened = rustix::fs::openat(parent, name, directory_flags(), Mode::empty())
        .map_err(|errno| failed(errno.into()))?;
    let directory = File::from(opened);
    let own = directory.metadata().map_err(failed)?.dev();
    if device.is_some_and(|device| device != own) {
        return Err(Message::about(Code::OtherFileSystem, &path));
    }
    for inner in names_in(&directory).map_err(failed)? {
        remove_below(&directory, &path, &inner, Some(own), levels)?;
    }
    rustix::fs::unlinkat(parent, name, AtFlags::REMOVEDIR).map_err(|errno| failed(errno.into()))
}
