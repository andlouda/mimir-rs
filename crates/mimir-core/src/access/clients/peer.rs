//! The program at the other end of a connection, for a client the user pinned
//! to one (`docs/SPEC.md`, "Schlüssel je KI-Client").
//!
//! A pin raises the effort for somebody who has the key. It proves no
//! program: a process can become another one after it connected, or be the
//! child of the right one. What is checked is checked wholly, and what cannot
//! be told is refused.

use std::os::unix::fs::MetadataExt as _;

use crate::access::Gate;
use crate::client_keys::{is_program, PinnedProgram};
use crate::installed::sha256_of;
use crate::lineage::{self, ProcessId, ProgramFile};
use crate::plain_file;

/// How many digests of programs are kept in memory.
const MOST_DIGESTS: usize = 16;

/// The process at the other end of a connection, as the system named it when
/// the connection was taken, and the program it speaks for.
#[derive(Debug, Clone)]
pub struct Peer {
    process: ProcessId,
    /// The process whose program counts and the file it ran then.
    speaks: Option<(ProcessId, ProgramFile)>,
}

impl Peer {
    /// The peer of a socket; `None` where the system names no process.
    /// The process that made this connection: the one the system names, or,
    /// where the outer process of a box connected for one of its processes,
    /// that one (`lineage::number_of_connection`).
    pub(crate) fn of_connection(
        stream: &tokio::net::UnixStream,
        peer: &tokio::net::unix::UCred,
    ) -> Option<Self> {
        lineage::of_connection(stream, peer).map(Self::seen)
    }

    /// The process that has this number now. For tests: the server asks the
    /// socket.
    pub fn of_number(number: u32) -> Option<Self> {
        ProcessId::of(number).map(Self::seen)
    }

    /// Its number, while it is still this process's; `None` once it ended.
    pub(crate) fn number(&self) -> Option<u32> {
        self.process.still_runs().then_some(self.process.number)
    }

    fn seen(process: ProcessId) -> Self {
        Self {
            process,
            speaks: Self::speaks_now(process),
        }
    }

    fn speaks_now(process: ProcessId) -> Option<(ProcessId, ProgramFile)> {
        let own = std::env::current_exe().ok();
        let speaker = lineage::speaker(process, own.as_deref())?;
        let program = lineage::program_file_of(speaker)?;
        is_program(program.path.to_str()?).then_some((speaker, program))
    }

    /// The program that speaks: the same one, in the same process, when the
    /// connection was taken and now. `None` where that is not so or cannot be
    /// told.
    pub(super) fn program(&self) -> Option<ProgramFile> {
        let now = Self::speaks_now(self.process);
        let (_, program) = self
            .speaks
            .as_ref()
            .filter(|then| now.as_ref() == Some(*then))?;
        Some(program.clone())
    }
}

/// Whether this is the file of the pin. What is in it is asked by
/// [`Gate::runs_as_pinned`].
pub(super) fn is_file(program: &ProgramFile, pinned: &PinnedProgram) -> bool {
    program.path.to_str() == Some(pinned.path.as_str())
        && program.device == pinned.device
        && program.inode == pinned.inode
}

/// Which content of which file: any write to it changes the last times.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Version {
    device: u64,
    inode: u64,
    size: u64,
    written: (i64, i64),
    changed: (i64, i64),
}

impl Version {
    fn of(file: &std::fs::File) -> Option<Self> {
        let about = file.metadata().ok()?;
        about.is_file().then(|| Self {
            device: about.dev(),
            inode: about.ino(),
            size: about.size(),
            written: (about.mtime(), about.mtime_nsec()),
            changed: (about.ctime(), about.ctime_nsec()),
        })
    }
}

/// Digests that were made already: a program of an agent has hundreds of
/// megabytes.
#[derive(Debug, Default)]
pub(super) struct Digests(Vec<(Version, String)>);

impl Digests {
    fn known(&self, version: &Version) -> Option<String> {
        let found = self.0.iter().find(|(known, _)| known == version);
        found.map(|(_, digest)| digest.clone())
    }

    fn keep(&mut self, version: Version, digest: String) {
        if self.0.len() >= MOST_DIGESTS {
            self.0.remove(0);
        }
        self.0.push((version, digest));
    }
}

impl Gate {
    /// The digest of a program that is open, and which file it is. Reads the
    /// whole file: not for a thread of the runtime or of the window.
    fn digest_of_program(&self, file: std::fs::File) -> Option<(Version, String)> {
        let version = Version::of(&file)?;
        if let Some(known) = self.state().clients.digests.known(&version) {
            return Some((version, known));
        }
        let reads = file.try_clone().ok()?;
        let digest = sha256_of(reads).ok()?;
        // Not one that was written while it was read.
        (Version::of(&file)? == version).then_some((version, digest))
    }

    /// Whether the program of this process has the content it had when the
    /// user pinned it. Asked of the file that runs, not of the one at its
    /// path.
    pub(super) async fn runs_as_pinned(&self, peer: &Peer, pinned: &PinnedProgram) -> bool {
        let Some((speaker, _)) = &peer.speaks else {
            return false;
        };
        let Some(file) = lineage::open_program_of(*speaker) else {
            return false;
        };
        let known =
            Version::of(&file).and_then(|version| self.state().clients.digests.known(&version));
        let digest = match known {
            Some(digest) => Some(digest),
            None => {
                let made = tokio::task::spawn_blocking(move || {
                    let version = Version::of(&file)?;
                    let digest = sha256_of(file.try_clone().ok()?).ok()?;
                    (Version::of(&file)? == version).then_some((version, digest))
                });
                made.await.ok().flatten().map(|(version, digest)| {
                    let mut state = self.state();
                    state.clients.digests.keep(version, digest.clone());
                    digest
                })
            }
        };
        digest.is_some_and(|digest| digest == pinned.sha256)
    }

    /// The pin for the program that was seen: the file at its path, if it is
    /// that one still, with its digest. Reads the whole file.
    pub(super) fn pin_of(&self, seen: &ProgramFile) -> Option<PinnedProgram> {
        let file = plain_file::open(&seen.path, true).ok()?;
        let (version, sha256) = self.digest_of_program(file)?;
        if (version.device, version.inode) != (seen.device, seen.inode) {
            return None;
        }
        Some(PinnedProgram {
            path: seen.path.to_str()?.to_owned(),
            device: seen.device,
            inode: seen.inode,
            sha256,
        })
    }
}
