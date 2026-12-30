//! What this machine lets one program of the user do to another one of the
//! same user (`docs/SPEC.md`, "Was Stufen und isolierte Panes begrenzen",
//! "Was dieser Rechner dazu sagt"): two words of the kernel, for the page "AI"
//! to say beside the rule of the isolated panes. Isolation bounds what Mimir
//! gives to an AI client; a command in another pane is a program of the user,
//! and this is a part of what it can do. The other part, tmux, is the same on
//! every machine.
//!
//! Read once, at the start, from `/proc/sys` of this machine, never from a
//! host. Only looked at: Mimir changes neither, and nothing is decided by
//! them. What is not one of the words the kernel documents is "not known".

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::sync::OnceLock;

/// Where the kernel shows its settings.
const SETTINGS: &str = "/proc/sys";
/// Who may attach to a running program and read its memory (Yama).
const PTRACE_SCOPE: &str = "kernel/yama/ptrace_scope";
/// Whether a program may put keys into the input of its terminal
/// (`TIOCSTI`). Kernels before 6.2 have no such setting: there it may.
const LEGACY_TIOCSTI: &str = "dev/tty/legacy_tiocsti";
/// The most bytes of a setting that are read: each is one number.
const MAX_BYTES: u64 = 16;

/// Which program may read and change the memory of another one of the same
/// user. Its environment and its open files are not covered by this.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Memory {
    /// `0`: any of them.
    OfAny,
    /// `1`: only of the programs it started.
    OfItsChildren,
    /// `2`: only with the rights of the administrator.
    WithAdminRights,
    /// `3`: none.
    OfNone,
    /// There is no such setting, or it says something else.
    #[default]
    NotKnown,
}

/// Whether a program can put keys into the input of a terminal, as if the
/// user had typed them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MadeKeys {
    /// `1`, or a kernel without the setting: into the terminal it runs in
    /// itself. The kernel refuses it for any other terminal.
    IntoItsOwn,
    /// `0`: only with the rights of the administrator.
    WithAdminRights,
    /// The setting is there and does not read, or says something else.
    #[default]
    NotKnown,
}

/// Both.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BetweenPrograms {
    pub memory: Memory,
    pub made_keys: MadeKeys,
}

impl BetweenPrograms {
    /// As this machine said when it was asked first in this run.
    pub fn here() -> Self {
        static HERE: OnceLock<BetweenPrograms> = OnceLock::new();
        *HERE.get_or_init(|| Self::below(Path::new(SETTINGS)))
    }

    /// From the settings below this directory.
    pub fn below(settings: &Path) -> Self {
        let memory = match said(&settings.join(PTRACE_SCOPE)).as_deref() {
            Ok("0") => Memory::OfAny,
            Ok("1") => Memory::OfItsChildren,
            Ok("2") => Memory::WithAdminRights,
            Ok("3") => Memory::OfNone,
            _ => Memory::NotKnown,
        };
        let made_keys = match said(&settings.join(LEGACY_TIOCSTI)).as_deref() {
            Ok("0") => MadeKeys::WithAdminRights,
            Ok("1") => MadeKeys::IntoItsOwn,
            Err(error) if error.kind() == io::ErrorKind::NotFound && settings.is_dir() => {
                MadeKeys::IntoItsOwn
            }
            _ => MadeKeys::NotKnown,
        };
        Self { memory, made_keys }
    }
}

/// What a setting says, without the end of its line.
fn said(file: &Path) -> io::Result<String> {
    let mut text = String::new();
    File::open(file)?
        .take(MAX_BYTES)
        .read_to_string(&mut text)?;
    Ok(text.trim().to_owned())
}
