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
//! **Five more things the comparison has to tell apart** (finding L9 of the
//! review of the third pass, 24 December 2026; all of them at the end of
//! this file, beside [`state`], which stays as it is):
//!
//! - *The record cannot be read, or is gone where there must be one*
//!   ([`Record::Unreadable`], [`Record::Absent`]) is not "no record". A
//!   record that was deleted or made unreadable before the next start made
//!   "changed" a "not compared", with a sentence that named a cause that was
//!   then untrue. It fails closed: [`HookProgram::RecordUnreadable`] does
//!   not check, and has its own sentence. "No record" is believed only for
//!   a Mimir that is evidently a build ([`evidently_a_build`]).
//! - *A sum that lies under a seal of a vault that is locked*
//!   ([`Record::Locked`]) is [`HookProgram::NotComparableYet`]: on, not
//!   compared, and said as that, until the vault is open
//!   ([`Tracked::learn`]).
//! - *The cheap look* ([`Sight`]) is at what stands at the path itself and
//!   at what it leads to: a link that now leads elsewhere, and a target
//!   that was written, both make the next look read the file again.
//! - *Replaced and put back* ([`Looked::put_back`]): a file that is another
//!   one than at the last look and has the recorded sum both times ran as
//!   something nobody compared in between. That is one line in the audit
//!   log ([`LOGGED_PUT_BACK`]), not nothing.
//! - *One state for each settings file of this machine* ([`Entries`]): each
//!   file may name a program of its own, and "checking on" is said for each
//!   file by the program its entry names.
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
//! # How it is wired
//!
//! 1. **The path** is the one Mimir expects, beside its own executable
//!    ([`crate::claude_hooks::hook_program_path`]). An entry that names any
//!    other program is not "checking on" at all
//!    ([`crate::claude_hooks::is_checking_on`] compares the whole command).
//! 2. **The record** is read once, at the start
//!    ([`crate::installed::recorded`]), and held in memory ([`Tracked`]). It
//!    is never read from the disk again to "confirm" a difference. It lies
//!    under no seal: whoever rewrites program and record while no Mimir
//!    runs is not found out this way (`docs/BLOCKED.md`).
//! 3. **When.** The window asks every few seconds ([`Tracked::look`]): the
//!    cheap look, and the sum again only when that differs.
//! 4. **What follows a difference:** checking counts as off on the page
//!    "Hooks", the window says it once in a notice, and the audit log gets
//!    a word ([`HookProgram::logged`]). No text for an AI says any of it.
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
    /// The record of the installation cannot be read, or is gone where the
    /// running `mimir` is no build: there is nothing to hold the program
    /// against, and that is not the same as "no installation recorded it".
    /// Fails closed, as [`HookProgram::Changed`] does, with a sentence of
    /// its own ([`Record::Unreadable`], [`Record::Absent`]).
    RecordUnreadable,
    /// The recorded sum lies under a seal of a vault that is locked: the
    /// program cannot be compared yet ([`Record::Locked`]).
    NotComparableYet,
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
            HookProgram::NotRecorded | HookProgram::NotComparableYet => Checks::NotCompared,
            HookProgram::Changed
            | HookProgram::Missing
            | HookProgram::Unreadable
            | HookProgram::RecordUnreadable => Checks::No,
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
            HookProgram::RecordUnreadable => "record_unreadable",
            HookProgram::NotComparableYet => "not_comparable_yet",
        }
    }

    /// What the audit log calls it when the program comes to be this
    /// (`crate::audit::CHECK_ACTIONS`). `None` for a program nobody can
    /// compare: nothing happened to it that Mimir knows of.
    pub fn logged(self) -> Option<&'static str> {
        match self {
            HookProgram::AsInstalled => Some("hook_program_as_installed"),
            HookProgram::Changed => Some("hook_program_changed"),
            HookProgram::Missing => Some("hook_program_missing"),
            HookProgram::Unreadable => Some("hook_program_unreadable"),
            HookProgram::RecordUnreadable => Some(LOGGED_RECORD_UNREADABLE),
            HookProgram::NotRecorded | HookProgram::NotComparableYet => None,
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

pub use more::{
    evidently_a_build, state_of, Entries, Looked, Record, Sight, Tracked, LOGGED_PUT_BACK,
    LOGGED_RECORD_UNREADABLE,
};

/// What finding L9 of the review of the third pass asked of the comparison
/// (see the head of the file). A module of its own, with its own imports,
/// so that it stands beside what was there and changes none of it.
mod more {
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, PoisonError};

    use super::{open_regular, sha256_of, HookProgram};

    /// What the audit log calls a program that was replaced and put back
    /// between two looks ([`Looked::put_back`]; one of
    /// `crate::audit::HOOK_PROGRAM_EVENTS`).
    pub const LOGGED_PUT_BACK: &str = "hook_program_put_back";
    /// What the audit log calls it when the program comes to be
    /// [`HookProgram::RecordUnreadable`].
    pub const LOGGED_RECORD_UNREADABLE: &str = "hook_program_record_unreadable";

    /// What the record of the installation says of one program, as it was
    /// read once at the start of Mimir. More than "a sum or none": why
    /// there is none decides what the program counts as.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Record {
        /// The installation recorded this SHA-256 (hexadecimal digits) for
        /// exactly this path.
        Sum(String),
        /// The record reads and has no line for this path.
        /// `mimir_is_recorded`: it has one for the running `mimir`; then a
        /// line was taken out, which is no "not compared".
        NoLine { mimir_is_recorded: bool },
        /// There is no record at all. `evidently_a_build`: the running
        /// `mimir` is one no installation put in place
        /// ([`evidently_a_build`]); only then is "no record" believed.
        Absent { evidently_a_build: bool },
        /// There is a record and it cannot be read: not this user's, a link,
        /// too large, no manifest, or one that names other files.
        Unreadable,
        /// The sum is kept under a seal of a vault that is locked, and was
        /// never read in this run: nothing can be compared yet.
        Locked,
    }

    /// Whether the running `mimir` is evidently a build that no installation
    /// put in place: one with debug assertions, or one whose own program
    /// does not lie where the installer puts it
    /// (`runs_from_an_installed_place`, which only the caller can say: it
    /// knows the layout of the installation). Only for such a Mimir is a
    /// record that is not there no news.
    pub fn evidently_a_build(runs_from_an_installed_place: bool) -> bool {
        cfg!(debug_assertions) || !runs_from_an_installed_place
    }

    /// [`super::state`] with every answer the record can give ([`Record`]).
    /// The file is opened once and read through that descriptor, and only
    /// where there is a sum to hold it against.
    pub fn state_of(program: &Path, record: &Record) -> HookProgram {
        let file = match open_regular(program) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return HookProgram::Missing
            }
            Err(_) => return HookProgram::Unreadable,
        };
        let recorded = match record {
            Record::Sum(recorded) => recorded,
            Record::NoLine {
                mimir_is_recorded: true,
            } => return HookProgram::Changed,
            Record::NoLine {
                mimir_is_recorded: false,
            }
            | Record::Absent {
                evidently_a_build: true,
            } => return HookProgram::NotRecorded,
            Record::Absent {
                evidently_a_build: false,
            }
            | Record::Unreadable => return HookProgram::RecordUnreadable,
            Record::Locked => return HookProgram::NotComparableYet,
        };
        match sha256_of(file) {
            Ok(sum) if sum.eq_ignore_ascii_case(recorded) => HookProgram::AsInstalled,
            Ok(_) => HookProgram::Changed,
            Err(_) => HookProgram::Unreadable,
        }
    }

    /// What tells one state of a file from another without reading it.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct Mark {
        device: u64,
        inode: u64,
        size: u64,
        modified: (i64, i64),
        changed: (i64, i64),
    }

    impl Mark {
        fn of(seen: &std::fs::Metadata) -> Self {
            Self {
                device: seen.dev(),
                inode: seen.ino(),
                size: seen.size(),
                modified: (seen.mtime(), seen.mtime_nsec()),
                changed: (seen.ctime(), seen.ctime_nsec()),
            }
        }
    }

    /// The cheap look at a path: what stands at the path itself, a link not
    /// followed, and the file it leads to, as [`open_regular`] follows it.
    /// A look at the target alone does not see a link that was put where
    /// the program was and taken away again; a look at the path alone does
    /// not see the target of a link being written.
    ///
    /// What it cannot see: a file replaced and put back within one step of
    /// the clock of the file system (a few milliseconds) by one that gets
    /// the same number, size and times, and a link among the directories
    /// above the path. The sum at the start of Mimir and after every other
    /// difference is what holds; this look only says when to read again.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Sight {
        own: Option<Mark>,
        target: Option<Mark>,
    }

    impl Sight {
        /// Of what is at this path now. Reads no content.
        pub fn of(path: &Path) -> Self {
            Self {
                own: std::fs::symlink_metadata(path).ok().as_ref().map(Mark::of),
                target: std::fs::metadata(path).ok().as_ref().map(Mark::of),
            }
        }

        /// Whether both could be told. Where one could not, nothing is
        /// taken for unchanged.
        pub fn is_whole(&self) -> bool {
            self.own.is_some() && self.target.is_some()
        }
    }

    /// What one look found.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Looked {
        pub program: HookProgram,
        /// The file is another one than at the last look, or was written
        /// since, and has the recorded sum now as it had then: it was
        /// replaced and put back in between, or written anew with the same
        /// content. What ran meanwhile nobody compared. One line in the
        /// audit log ([`LOGGED_PUT_BACK`]); checking stays on.
        pub put_back: bool,
    }

    /// One program, looked at again and again, held against the record as
    /// it was read at the start.
    #[derive(Debug)]
    pub struct Tracked {
        program: PathBuf,
        record: Record,
        /// What the last look found, with the sight just before it read.
        last: Option<(Sight, HookProgram)>,
    }

    impl Tracked {
        pub fn new(program: PathBuf, record: Record) -> Self {
            Self {
                program,
                record,
                last: None,
            }
        }

        pub fn program(&self) -> &Path {
            &self.program
        }

        /// The record that could not be read before ([`Record::Locked`]),
        /// now that the vault is open. The next look reads the file again.
        /// Not a way to read the record from the disk a second time: only a
        /// record that was locked is replaced.
        pub fn learn(&mut self, record: Record) {
            if self.record == Record::Locked {
                self.record = record;
                self.last = None;
            }
        }

        /// What the program is now. Reads it whole only where the sight of
        /// it is not that of the last look; never on the thread of the
        /// window.
        pub fn look(&mut self) -> Looked {
            // Asked before the file is read: a write that comes while it is
            // read makes the next look read it again.
            let sight = Sight::of(&self.program);
            if let Some((seen, found)) = self.last {
                if sight.is_whole() && seen == sight {
                    return Looked {
                        program: found,
                        put_back: false,
                    };
                }
            }
            let found = state_of(&self.program, &self.record);
            let was_installed = matches!(self.last, Some((_, HookProgram::AsInstalled)));
            let put_back = was_installed && found == HookProgram::AsInstalled;
            self.last = Some((sight, found));
            Looked {
                program: found,
                put_back,
            }
        }
    }

    /// The program of the checking entry of each settings file of this
    /// machine, each with a state of its own. `K` names a file (the caller
    /// has `crate::claude_hooks::Which`).
    #[derive(Debug)]
    pub struct Entries<K> {
        tracked: Mutex<Vec<(K, Tracked)>>,
    }

    impl<K> Default for Entries<K> {
        fn default() -> Self {
            Self {
                tracked: Mutex::new(Vec::new()),
            }
        }
    }

    impl<K: Copy + PartialEq> Entries<K> {
        /// Says which program the checking entry of this file names now
        /// (`None`: the file has no checking entry of Mimir's). `record`
        /// is asked only for a program this file did not name before, and
        /// answers from what was read at the start, never from the disk.
        /// An entry that names the program it named keeps what was seen of
        /// it.
        pub fn name(&self, file: K, program: Option<&Path>, record: impl FnOnce() -> Record) {
            let mut tracked = self.tracked.lock().unwrap_or_else(PoisonError::into_inner);
            let place = tracked.iter().position(|(known, _)| *known == file);
            match (place, program) {
                (Some(place), None) => {
                    tracked.remove(place);
                }
                (Some(place), Some(program)) if tracked[place].1.program() != program => {
                    tracked[place].1 = Tracked::new(program.to_owned(), record());
                }
                (None, Some(program)) => {
                    tracked.push((file, Tracked::new(program.to_owned(), record())));
                }
                (Some(_), Some(_)) | (None, None) => {}
            }
        }

        /// Hands a record that was locked to the entry of this file
        /// ([`Tracked::learn`]).
        pub fn learn(&self, file: K, record: Record) {
            let mut tracked = self.tracked.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((_, entry)) = tracked.iter_mut().find(|(known, _)| *known == file) {
                entry.learn(record);
            }
        }

        /// Looks at the program of every file that names one. May read
        /// whole programs: never on the thread of the window.
        pub fn look(&self) -> Vec<(K, Looked)> {
            let mut tracked = self.tracked.lock().unwrap_or_else(PoisonError::into_inner);
            tracked
                .iter_mut()
                .map(|(file, entry)| (*file, entry.look()))
                .collect()
        }
    }
}
