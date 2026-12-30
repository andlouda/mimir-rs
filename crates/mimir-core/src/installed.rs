//! What `ci/install-local.sh` installed for this user, and whether it is
//! still what is on the disk and what runs (`docs/SPEC.md`, "Installation
//! je Nutzer").
//!
//! The installer ([`crate::installer`]) writes a manifest: the commit, the
//! time, and each file with its SHA-256 and its rights. This module knows
//! the form of that manifest, reads it and never writes it. It is data like
//! any other file: read up to a bound, taken only in the form the installer
//! writes and only with the files an installation has, and nothing in it is
//! started or followed. The sums tell the user whether a file changed since it was
//! installed; they are no proof against somebody who may write the user's
//! files, because the manifest is one of them.

use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::closed_codes::closed_codes;
use crate::hook_program::{evidently_a_build, Record};
use crate::instance::Instance;
use crate::secrets::hex;

/// The directory of the manifest and of the version before, in the user's
/// data directory: the same for every instance.
pub use crate::instance::INSTALLATION as DIRECTORY;
/// The manifest in that directory.
pub const MANIFEST: &str = "manifest.json";
/// The version of the form of the manifest.
const VERSION: u32 = 1;
/// How many files an installation of before 27 December 2026 has: the first
/// of [`Layout::targets`], without the licence texts. Such a manifest is
/// still taken, so that it can be brought up to date or removed.
const FIRST_FILES: usize = 5;

/// Whether a manifest or journal of `count` files can be of an installation
/// that has `all` files.
pub(crate) fn is_form(count: usize, all: usize) -> bool {
    count == all || (count == FIRST_FILES && all > FIRST_FILES)
}
/// More than a manifest ever has.
const MOST_MANIFEST_BYTES: u64 = 64 * 1024;
/// More than a file of Mimir ever has: a sum is not made without end.
const MOST_FILE_BYTES: u64 = 1024 * 1024 * 1024;

/// Where the installation is written down, for this environment. `variable`
/// looks up an environment variable.
pub fn directory(variable: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    crate::instance::installation(variable)
}

/// The places of the installation of one user: which files there are, and
/// where. The one list of them: the installer writes these and no others,
/// and a manifest that names another file is not taken by anybody.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub home: PathBuf,
    /// The user's directory for data (`$XDG_DATA_HOME`).
    pub data: PathBuf,
}

/// A file that is installed, and its rights.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub path: PathBuf,
    pub mode: u32,
}

impl Layout {
    /// The places in this environment. `variable` looks up an environment
    /// variable; `None` where it names no home or no place for data.
    pub fn of(variable: impl Fn(&str) -> Option<String>) -> Option<Self> {
        let home = variable("HOME")
            .map(PathBuf::from)
            .filter(|home| home.is_absolute())?;
        let directory = directory(&variable)?;
        Some(Self {
            home,
            data: directory.parent()?.to_owned(),
        })
    }

    /// The directory of the manifest.
    pub fn directory(&self) -> PathBuf {
        self.data.join(DIRECTORY)
    }

    /// The two programs, `mimir` and `mimir-hook`. They are in the one place
    /// for a user's own programs that systemd's file hierarchy and the XDG
    /// specification name; it cannot be chosen.
    pub fn programs(&self) -> [PathBuf; 2] {
        let programs = self.home.join(".local").join("bin");
        ["mimir", "mimir-hook"].map(|name| programs.join(name))
    }

    /// Every installed file, in the order of the manifest.
    pub fn targets(&self) -> [Target; 8] {
        let id = Instance::PRODUCTION.app_id();
        let [mimir, hook] = self.programs();
        let icons = ["icons", "hicolor", "scalable", "apps"]
            .iter()
            .fold(self.data.clone(), |path, part| path.join(part));
        let documents = self.data.join("doc").join("mimir");
        let target = |path: PathBuf, mode: u32| Target { path, mode };
        [
            target(mimir, 0o755),
            target(hook, 0o755),
            target(
                self.data.join("applications").join(format!("{id}.desktop")),
                0o644,
            ),
            target(icons.join(format!("{id}.svg")), 0o644),
            target(
                self.data
                    .join("metainfo")
                    .join(format!("{id}.metainfo.xml")),
                0o644,
            ),
            // New files go at the end: an older manifest is the beginning
            // of this list.
            target(documents.join("LICENSE"), 0o644),
            target(documents.join("NOTICE"), 0o644),
            target(documents.join("THIRD-PARTY-LICENSES"), 0o644),
        ]
    }
}

/// The manifest as the installer writes it.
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

closed_codes! {
    /// Why a manifest is not taken. The interface has the sentences
    /// (finding R17 of the seventh review).
    pub enum ManifestProblem {
        /// The system did not let it be read, or it is a link.
        CannotBeRead = "cannot_be_read",
        TooLarge = "too_large",
        /// It belongs to another user.
        NotYours = "not_yours",
        /// It does not have the form of a manifest.
        NotTheForm = "not_the_form",
        /// Its version is one this Mimir does not know.
        OtherVersion = "other_version",
        NoCommit = "no_commit",
        /// It names no file.
        NoFiles = "no_files",
        /// A path is not absolute and plain.
        PathNotPlain = "path_not_plain",
        FileTwice = "file_twice",
        NoChecksum = "no_checksum",
        /// The rights of a file are none.
        NoRights = "no_rights",
        /// It names other files than an installation has.
        OtherFiles = "other_files",
    }
}

/// Reads the manifest in `directory`; `None` if there is none.
pub fn read_manifest(directory: &Path) -> Result<Option<Manifest>, ManifestProblem> {
    let file = match open_regular(&directory.join(MANIFEST)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(ManifestProblem::CannotBeRead),
    };
    let metadata = file.metadata().map_err(|_| ManifestProblem::CannotBeRead)?;
    if metadata.uid() != rustix::process::getuid().as_raw() {
        return Err(ManifestProblem::NotYours);
    }
    let mut bytes = Vec::new();
    file.take(MOST_MANIFEST_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ManifestProblem::CannotBeRead)?;
    if bytes.len() as u64 > MOST_MANIFEST_BYTES {
        return Err(ManifestProblem::TooLarge);
    }
    parse(&bytes).map(Some)
}

/// Takes a manifest only if every part of it is what the script writes.
pub fn parse(bytes: &[u8]) -> Result<Manifest, ManifestProblem> {
    let manifest: Manifest =
        serde_json::from_slice(bytes).map_err(|_| ManifestProblem::NotTheForm)?;
    if manifest.version != VERSION {
        return Err(ManifestProblem::OtherVersion);
    }
    if !is_commit(&manifest.commit) {
        return Err(ManifestProblem::NoCommit);
    }
    if manifest.files.is_empty() {
        return Err(ManifestProblem::NoFiles);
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
            return Err(ManifestProblem::PathNotPlain);
        }
        if manifest.files[..index]
            .iter()
            .any(|other| other.path == file.path)
        {
            return Err(ManifestProblem::FileTwice);
        }
        if !is_sum(&file.sha256) {
            return Err(ManifestProblem::NoChecksum);
        }
        if mode_bits(&file.mode).is_none() {
            return Err(ManifestProblem::NoRights);
        }
    }
    Ok(manifest)
}

impl Manifest {
    /// The manifest as text, in the one form the installer writes it. Its
    /// paths hold nothing that JSON would need escaped: the installer takes
    /// no others ([`crate::installer`]).
    pub fn text(&self) -> String {
        let files: Vec<String> = self
            .files
            .iter()
            .map(|file| {
                format!(
                    "    {{\"path\": \"{}\", \"sha256\": \"{}\", \"mode\": \"{}\"}}",
                    file.path.display(),
                    file.sha256,
                    file.mode
                )
            })
            .collect();
        format!(
            "{{\n  \"version\": {VERSION},\n  \"commit\": \"{}\",\n  \"installed_at\": {},\n  \
             \"files\": [\n{}\n  ]\n}}\n",
            self.commit,
            self.installed_at,
            files.join(",\n")
        )
    }

    /// A manifest of the files of a layout, with these checksums in the
    /// order of [`Layout::targets`].
    pub fn of(layout: &Layout, commit: &str, installed_at: u64, sums: &[String]) -> Self {
        Self {
            version: VERSION,
            commit: commit.to_owned(),
            installed_at,
            files: layout
                .targets()
                .into_iter()
                .zip(sums)
                .map(|(target, sum)| ManifestFile {
                    path: target.path,
                    sha256: sum.clone(),
                    mode: format!("{:04o}", target.mode),
                })
                .collect(),
        }
    }

    /// Whether it names exactly these files, in this order; or the files of
    /// the first form, which are the first of them.
    fn names(&self, targets: &[PathBuf]) -> bool {
        let count = self.files.len();
        let named = self.files.iter().map(|file| &file.path);
        is_form(count, targets.len()) && named.eq(targets.iter().take(count))
    }
}

/// Whether this is the name of a commit as git writes it whole.
pub(crate) fn is_commit(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && is_hex(text)
}

/// Whether this is a SHA-256 as hexadecimal digits.
pub(crate) fn is_sum(text: &str) -> bool {
    text.len() == 64 && is_hex(text)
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
    /// The files an installation has, in the order of the manifest. A
    /// manifest that names others is not taken, and none of them is read:
    /// it could name any file of the user (finding R29 of the seventh
    /// review).
    pub targets: Vec<PathBuf>,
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
    pub fn of_this_process(layout: Layout) -> Self {
        Self {
            directory: layout.directory(),
            targets: layout.targets().map(|target| target.path).into(),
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
    Unreadable(ManifestProblem),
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

/// What the installation recorded for `program`, for the comparison of the
/// program of the checking hook ([`crate::hook_program`]). To be asked once,
/// at the start: the record is a file of the same user. No file but the
/// manifest is read.
pub fn recorded(place: &WhereToLook, program: &Path) -> Record {
    let runs = |path: &Path| {
        let running = place.program.as_deref();
        running.is_some_and(|running| leads_to(path, running))
    };
    let manifest = match read_manifest(&place.directory) {
        Ok(None) => {
            let installed = place.targets.iter().any(|target| runs(target));
            return Record::Absent {
                evidently_a_build: evidently_a_build(installed),
            };
        }
        Ok(Some(manifest)) if manifest.names(&place.targets) => manifest,
        // A record that does not read is no word that there was none.
        Ok(Some(_)) | Err(_) => return Record::Unreadable,
    };
    let mut files = manifest.files.iter();
    match files.find(|file| leads_to(&file.path, program)) {
        Some(file) => Record::Sum(file.sha256.clone()),
        None => Record::NoLine {
            mimir_is_recorded: manifest.files.iter().any(|file| runs(&file.path)),
        },
    }
}

/// Reads the manifest and compares every file in it, and the running
/// program, with their checksums. This reads all of these files: never on
/// the thread of the interface.
pub fn look(place: &WhereToLook) -> Installed {
    let manifest = match read_manifest(&place.directory) {
        Ok(Some(manifest)) => manifest,
        Ok(None) => return Installed::Nothing,
        Err(problem) => return Installed::Unreadable(problem),
    };
    if !manifest.names(&place.targets) {
        return Installed::Unreadable(ManifestProblem::OtherFiles);
    }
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
    match sha256_of(&file) {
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
    let Some(installed) = manifest
        .files
        .iter()
        .find(|file| leads_to(&file.path, program))
    else {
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

/// Whether an installed path is the one a program was started from. The
/// system names a program by its real path, the manifest names it as the
/// home of the user is written, which may lead through a link
/// (`/home/u` -> `/data/u`). The file itself is not followed: a link in its
/// place is not the installed file.
fn leads_to(installed: &Path, program: &Path) -> bool {
    if installed == program {
        return true;
    }
    let real = installed
        .parent()
        .and_then(|directory| directory.canonicalize().ok())
        .zip(installed.file_name())
        .map(|(directory, name)| directory.join(name));
    real.as_deref() == Some(program)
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
pub(crate) fn sha256_of(mut file: impl Read) -> io::Result<String> {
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
