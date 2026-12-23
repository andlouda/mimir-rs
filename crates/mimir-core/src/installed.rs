//! What `ci/install-local.sh` installed for this user, and whether it is
//! still what is on the disk and what runs (`docs/SPEC.md`, "Installation
//! je Nutzer").
//!
//! The script writes a manifest: the commit, the time, and each file with
//! its SHA-256 and its rights. This module reads that manifest and never
//! writes it. It is data like any other file: read up to a bound, taken
//! only in the exact form the script writes, and nothing in it is started
//! or followed. The sums tell the user whether a file changed since it was
//! installed; they are no proof against somebody who may write the user's
//! files, because the manifest is one of them.

use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::secrets::hex;

/// The directory of the manifest and of the version before, in the user's
/// data directory: the same for every instance.
pub use crate::instance::INSTALLATION as DIRECTORY;
/// The manifest in that directory.
pub const MANIFEST: &str = "manifest.json";
/// The form of the manifest this module knows.
const VERSION: u32 = 1;
/// More than a manifest ever has.
const MOST_MANIFEST_BYTES: u64 = 64 * 1024;
/// More than a file of Mimir ever has: a sum is not made without end.
const MOST_FILE_BYTES: u64 = 1024 * 1024 * 1024;

/// Where the installation is written down, for this environment. `variable`
/// looks up an environment variable.
pub fn directory(variable: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    crate::instance::installation(variable)
}

/// The manifest as `ci/install-local.sh` writes it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: u32,
    /// The commit the files are from.
    pub commit: String,
    /// When they were installed, in seconds since the Unix epoch.
    pub installed_at: u64,
    pub files: Vec<ManifestFile>,
}

/// One installed file.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestFile {
    pub path: PathBuf,
    pub sha256: String,
    /// The rights as four octal digits, such as `0755`.
    pub mode: String,
}

/// Why a manifest is not taken.
#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("the file is too large")]
    TooLarge,
    #[error("the file belongs to another user")]
    NotYours,
    #[error("{0}")]
    Damaged(String),
}

/// Reads the manifest in `directory`; `None` if there is none.
pub fn read_manifest(directory: &Path) -> Result<Option<Manifest>, ManifestError> {
    let file = match open_regular(&directory.join(MANIFEST)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if file.metadata()?.uid() != rustix::process::getuid().as_raw() {
        return Err(ManifestError::NotYours);
    }
    let mut bytes = Vec::new();
    file.take(MOST_MANIFEST_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MOST_MANIFEST_BYTES {
        return Err(ManifestError::TooLarge);
    }
    parse(&bytes).map(Some)
}

/// Takes a manifest only if every part of it is what the script writes.
pub fn parse(bytes: &[u8]) -> Result<Manifest, ManifestError> {
    let damaged = |what: &str| ManifestError::Damaged(what.to_owned());
    let manifest: Manifest =
        serde_json::from_slice(bytes).map_err(|error| ManifestError::Damaged(error.to_string()))?;
    if manifest.version != VERSION {
        return Err(damaged(
            "the manifest has a version this Mimir does not know",
        ));
    }
    if !matches!(manifest.commit.len(), 40 | 64) || !is_hex(&manifest.commit) {
        return Err(damaged("the commit is no commit"));
    }
    if manifest.files.is_empty() {
        return Err(damaged("the manifest names no file"));
    }
    for (index, file) in manifest.files.iter().enumerate() {
        let plain = file.path.is_absolute()
            && !file
                .path
                .components()
                .any(|part| part == Component::ParentDir)
            && !file
                .path
                .to_string_lossy()
                .chars()
                .any(|character| character.is_control());
        if !plain {
            return Err(damaged("a path is not absolute and plain"));
        }
        if manifest.files[..index]
            .iter()
            .any(|other| other.path == file.path)
        {
            return Err(damaged("a file is named twice"));
        }
        if file.sha256.len() != 64 || !is_hex(&file.sha256) {
            return Err(damaged("a checksum is none"));
        }
        if mode_bits(&file.mode).is_none() {
            return Err(damaged("the rights of a file are none"));
        }
    }
    Ok(manifest)
}

fn is_hex(text: &str) -> bool {
    text.bytes()
        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Four octal digits as the bits of a mode.
fn mode_bits(text: &str) -> Option<u32> {
    let octal = text.len() == 4 && text.bytes().all(|byte| matches!(byte, b'0'..=b'7'));
    octal.then(|| u32::from_str_radix(text, 8).ok()).flatten()
}

/// Where to look for the installation, and what of this process to compare
/// it with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhereToLook {
    /// The directory of the manifest ([`directory`]).
    pub directory: PathBuf,
    /// The path this program was started from, if it is known.
    pub program: Option<PathBuf>,
    /// Where the content of the running program is read. After an update
    /// the path above leads to the new file; this one still leads to what
    /// runs.
    pub image: PathBuf,
}

impl WhereToLook {
    /// For this process. To be asked at the start of the program: later its
    /// path may no longer be known.
    pub fn of_this_process(directory: PathBuf) -> Self {
        Self {
            directory,
            program: std::env::current_exe().ok(),
            image: PathBuf::from("/proc/self/exe"),
        }
    }
}

/// What there is of an installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Installed {
    /// Nothing was installed for this user.
    Nothing,
    /// There is a manifest that is not taken, for this reason.
    Unreadable(String),
    Here(Installation),
}

/// An installation, as compared with the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installation {
    pub commit: String,
    /// In seconds since the Unix epoch.
    pub installed_at: u64,
    pub files: Vec<SeenFile>,
    pub running: RunningProgram,
}

/// An installed file and what became of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenFile {
    pub path: PathBuf,
    pub state: FileState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileState {
    /// Its checksum, its rights and its owner are those of the manifest.
    Fits,
    /// Its content is another one.
    Changed,
    /// Its content fits, its rights or its owner do not.
    OtherRights,
    /// It is not there.
    Missing,
    /// It is no regular file, or cannot be read.
    Unreadable,
}

impl FileState {
    pub const ALL: [FileState; 5] = [
        FileState::Fits,
        FileState::Changed,
        FileState::OtherRights,
        FileState::Missing,
        FileState::Unreadable,
    ];
}

/// How the program that runs relates to the installed one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunningProgram {
    /// It is the installed one.
    Installed,
    /// It was started from the installed place, and its content is not the
    /// one of the manifest: the installation changed since the start, or
    /// the file did before it.
    OtherContent,
    /// It was started from another place.
    Elsewhere,
    /// The system does not say.
    Unknown,
}

impl RunningProgram {
    pub const ALL: [RunningProgram; 4] = [
        RunningProgram::Installed,
        RunningProgram::OtherContent,
        RunningProgram::Elsewhere,
        RunningProgram::Unknown,
    ];
}

/// Reads the manifest and compares every file in it, and the running
/// program, with their checksums. This reads all of these files: never on
/// the thread of the interface.
pub fn look(place: &WhereToLook) -> Installed {
    let manifest = match read_manifest(&place.directory) {
        Ok(Some(manifest)) => manifest,
        Ok(None) => return Installed::Nothing,
        Err(error) => return Installed::Unreadable(error.to_string()),
    };
    let files = manifest
        .files
        .iter()
        .map(|file| SeenFile {
            path: file.path.clone(),
            state: state_of(file),
        })
        .collect();
    Installed::Here(Installation {
        running: running_program(place, &manifest),
        files,
        commit: manifest.commit,
        installed_at: manifest.installed_at,
    })
}

fn state_of(expected: &ManifestFile) -> FileState {
    let file = match open_regular(&expected.path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return FileState::Missing,
        Err(_) => return FileState::Unreadable,
    };
    let Ok(metadata) = file.metadata() else {
        return FileState::Unreadable;
    };
    match sha256_of(file) {
        Err(_) => FileState::Unreadable,
        Ok(sum) if sum != expected.sha256 => FileState::Changed,
        Ok(_) => {
            let rights = Some(metadata.mode() & 0o7777) == mode_bits(&expected.mode)
                && metadata.uid() == rustix::process::getuid().as_raw();
            if rights {
                FileState::Fits
            } else {
                FileState::OtherRights
            }
        }
    }
}

fn running_program(place: &WhereToLook, manifest: &Manifest) -> RunningProgram {
    let Some(program) = &place.program else {
        return RunningProgram::Unknown;
    };
    let Some(installed) = manifest.files.iter().find(|file| file.path == *program) else {
        return RunningProgram::Elsewhere;
    };
    // The link in /proc is followed: it leads to the running program itself,
    // also when its file was replaced.
    match File::open(&place.image).and_then(sha256_of) {
        Ok(sum) if sum == installed.sha256 => RunningProgram::Installed,
        Ok(_) => RunningProgram::OtherContent,
        Err(_) => RunningProgram::Unknown,
    }
}

/// Opens a regular file: no link is followed at its end, and a pipe or a
/// device in its place neither blocks nor is read.
fn open_regular(path: &Path) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags};
    let opened = rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let file = File::from(opened);
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("no regular file"));
    }
    Ok(file)
}

/// The SHA-256 of a file as hexadecimal digits, read piece by piece.
fn sha256_of(mut file: File) -> io::Result<String> {
    let mut hasher = Sha256::new();
    let mut piece = vec![0_u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let count = match file.read(&mut piece) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        total += count as u64;
        if total > MOST_FILE_BYTES {
            return Err(io::Error::other("the file is too large"));
        }
        hasher.update(&piece[..count]);
    }
    Ok(hex(hasher.finalize().as_slice()))
}
