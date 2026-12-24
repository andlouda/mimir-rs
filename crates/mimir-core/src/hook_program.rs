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
//! entry names, by its descriptor, and says whether it is that file. A
//! link at the path is followed: the sum is over the content that is
//! read, so a link to the right program is the right program, and one to
//! another is another (`~/.local/bin/mimir-hook -> target/preview/…` is a
//! setup an owner may use, and no alarm).
//!
//! **Three answers, not two** ([`HookProgram::checks`]; finding K6 of the
//! review of the second pass): the program was compared and is what was
//! installed; it could not be compared, because no installation recorded
//! it; or it does not check. The page shows the middle one for what it
//! is: "on, program not compared", with the path.
//!
//! **What this holds against, said plainly:** a program that was changed
//! by anything that did not also rewrite the record of the installation.
//! The record is a file of the same user. Whoever compares must therefore
//! hold the recorded sum from where an agent cannot write it: read once at
//! the start of Mimir and kept in memory for the run, and under a seal
//! where there is a vault. A program run from a build directory has no
//! record; that is said as it is ([`HookProgram::NotRecorded`]), not
//! counted as a difference. But it is believed only where the running
//! `mimir` has no record either: if Mimir itself is in the record and the
//! hook beside it is not, that is no build, and somebody took a line out
//! of the record ([`state`] says `Changed`).
//!
//! # What whoever wires this must do
//!
//! Nothing calls this module yet. The page Hooks and the start of Mimir
//! are files of other topics; whoever has them wires it, exactly so:
//!
//! 1. **The path.** The program the entry of this machine names, parsed
//!    from the entry, and the same path Mimir expects (beside its own
//!    executable). An entry that names any other program is not "checking
//!    on" at all, whatever [`state`] says for that program.
//! 2. **The sum.** From `installed.rs` for exactly that path, read once
//!    at start and held in memory (under the seal where there is a
//!    vault), together with whether the running `mimir` itself is
//!    recorded. Never read from disk again to "confirm" a difference: the
//!    record is a file of the same user.
//! 3. **When.** At start, whenever the page Hooks is shown, and on a
//!    timer or a watch in between. Start and page alone leave a replaced
//!    program unseen for as long as nobody opens the page, and a program
//!    that prints `none` sends Mimir nothing it could notice. The cheap
//!    form: `stat` (device, inode, size, mtime, ctime) every few seconds,
//!    and the sum again when one of them differs.
//! 4. **What follows a difference.** The state of checking for this
//!    machine is "off" everywhere it is shown (status bar, page, the
//!    tools of `mimir mcp`), and the audit log gets an entry with the
//!    word ([`HookProgram::word`]) and the path; never the sum of the
//!    stranger's file in a text for an AI. After an update of Mimir under
//!    a running Mimir the sum in memory is the old one: the text for
//!    `changed` says "restart Mimir if you just updated it".
//! 5. **Off the UI thread.** The sum reads up to 1 GiB.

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
    /// The file has another content than the installation recorded, or
    /// the installation that recorded the running `mimir` has no line for
    /// it.
    Changed,
    /// No installation recorded this path, nor the running `mimir`: there
    /// is nothing to hold it against (a build that runs from its own
    /// directory).
    NotRecorded,
    /// Nothing at the path.
    Missing,
    /// There, but no regular file, or it cannot be read.
    Unreadable,
}

/// Whether an entry that names a program can count as "checking on", by
/// what the program is. One yes or no cannot say "on, and nobody could
/// compare the program": the page would either raise a false alarm for a
/// build that runs from its own directory or count it as compared without
/// a word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Checks {
    /// The program was compared and is what was installed.
    Compared,
    /// The program is there and no installation recorded it: checking is
    /// on, and the program is not compared. Shown as that, with the path.
    NotCompared,
    /// The program differs, is gone or cannot be read: it does not
    /// check, whatever the entry says.
    No,
}

impl Checks {
    /// Whether checking counts as on at all, compared or not.
    pub fn is_on(self) -> bool {
        !matches!(self, Checks::No)
    }
}

impl HookProgram {
    /// What an entry that names this program counts as.
    pub fn checks(self) -> Checks {
        match self {
            HookProgram::AsInstalled => Checks::Compared,
            HookProgram::NotRecorded => Checks::NotCompared,
            HookProgram::Changed | HookProgram::Missing | HookProgram::Unreadable => Checks::No,
        }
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

/// Opens a regular file, through a link if one stands at the path: what
/// is read is what is summed, wherever it lies. A pipe or a device in its
/// place neither blocks nor is read.
fn open_regular(path: &Path) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags};
    let opened = rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC,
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
///
/// `mimir_is_recorded`: the installation has a line for the running
/// `mimir` itself. Then a hook without a line is no build from its own
/// directory, where neither has one: a line was taken out of the record,
/// which is a file of the same user, and "changed" must not become "not
/// compared" that way.
pub fn state(program: &Path, recorded: Option<&str>, mimir_is_recorded: bool) -> HookProgram {
    let file = match open_regular(program) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return HookProgram::Missing,
        Err(_) => return HookProgram::Unreadable,
    };
    let Some(recorded) = recorded else {
        return if mimir_is_recorded {
            HookProgram::Changed
        } else {
            HookProgram::NotRecorded
        };
    };
    match sha256_of(file) {
        Ok(sum) if sum.eq_ignore_ascii_case(recorded) => HookProgram::AsInstalled,
        Ok(_) => HookProgram::Changed,
        Err(_) => HookProgram::Unreadable,
    }
}
