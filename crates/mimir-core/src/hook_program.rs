//! Whether the program the checking hook names is still the file that was
//! installed (finding J5 of the review of 24 December 2026; `docs/SPEC.md`,
//! "Hooks prüfen (PreToolUse)", "Das Programm des Hooks").
//!
//! On this machine the checking hook is a program beside Mimir, and the
//! agent it checks is the same user and may write it. The judge asks
//! before a command that names that file ([`mimir_judge`]), but that is a
//! net: a script the agent writes and starts needs no name. A `mimir-hook`
//! that was replaced by one that prints `none` switches every check off,
//! without a sound.
//!
//! So Mimir compares. The installer records the SHA-256 of every file it
//! puts in place ([`crate::installed`]); this module reads the program the
//! entry names, by its descriptor and without following a link at its end,
//! and says whether it is that file. Mimir asks at its start and whenever
//! the page Hooks is shown; a program that differs is shown plainly and
//! does not count as "checking on" ([`HookProgram::checks`]).
//!
//! **What this holds against, said plainly:** a program that was changed
//! by anything that did not also rewrite the record of the installation.
//! The record is a file of the same user. Whoever compares must therefore
//! hold the recorded sum from where an agent cannot write it: read once at
//! the start of Mimir and kept in memory for the run, and under a seal
//! where there is a vault. A program run from a build directory has no
//! record; that is said as it is ([`HookProgram::NotRecorded`]), not
//! counted as a difference.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::secrets::hex;

/// More than a program of Mimir ever has: a sum is not made without end.
const MOST_PROGRAM_BYTES: u64 = 1024 * 1024 * 1024;

/// What the program of the checking hook is, held against what was
/// installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HookProgram {
    /// The file has the sum the installation recorded.
    AsInstalled,
    /// The file has another content than the installation recorded.
    Changed,
    /// No installation recorded this path: there is nothing to hold it
    /// against (a build that runs from its own directory).
    NotRecorded,
    /// Nothing at the path.
    Missing,
    /// There, but no regular file, or it cannot be read.
    Unreadable,
}

impl HookProgram {
    /// Whether an entry that names this program can count as "checking
    /// on": the program is what was installed, or there is no record to
    /// hold it against. A program that differs, is gone or cannot be read
    /// does not check, whatever the entry says.
    pub fn checks(self) -> bool {
        matches!(self, HookProgram::AsInstalled | HookProgram::NotRecorded)
    }

    /// The state as one fixed word, for the page, the translations
    /// (`hooks.installed_program_<word>`) and the log.
    pub fn word(self) -> &'static str {
        match self {
            HookProgram::AsInstalled => "as_installed",
            HookProgram::Changed => "changed",
            HookProgram::NotRecorded => "not_recorded",
            HookProgram::Missing => "missing",
            HookProgram::Unreadable => "unreadable",
        }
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

/// The SHA-256 of a file that is open, as hexadecimal digits.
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
        if total > MOST_PROGRAM_BYTES {
            return Err(io::Error::other("the file is too large"));
        }
        hasher.update(&piece[..count]);
    }
    Ok(hex(hasher.finalize().as_slice()))
}

/// What the program at `program` is, held against the sum the installation
/// recorded for exactly this path (`recorded`: SHA-256 as hexadecimal
/// digits; `None` where no installation names the path). The file is
/// opened once and read through that descriptor: what is compared is what
/// was opened, whatever is put at the path meanwhile.
pub fn state(program: &Path, recorded: Option<&str>) -> HookProgram {
    let file = match open_regular(program) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return HookProgram::Missing,
        Err(_) => return HookProgram::Unreadable,
    };
    let Some(recorded) = recorded else {
        return HookProgram::NotRecorded;
    };
    match sha256_of(file) {
        Ok(sum) if sum.eq_ignore_ascii_case(recorded) => HookProgram::AsInstalled,
        Ok(_) => HookProgram::Changed,
        Err(_) => HookProgram::Unreadable,
    }
}
