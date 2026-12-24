//! Who has the name of the keyring on the session bus, and whether Mimir
//! uses it (finding KR-M1; `docs/SPEC.md`, "Der System-Schlüsselbund als
//! zweite Quelle", "Wer antwortet").
//!
//! The bus says which process owns the name
//! (`GetConnectionUnixProcessID`). That process is not used as a keyring
//! if it belongs to a pane of Mimir's:
//!
//! - it descends from this process, which starts the programs of its panes
//!   itself, or from a session in Mimir's own tmux server;
//! - or its environment carries the mark every program in a pane gets
//!   (`crate::pane_mark`), which also finds a program that left its pane (a
//!   daemon forks away from its parent) and a pane of another Mimir.
//!
//! What cannot be read (the process, what it descends from up to the first
//! process of the system, the sessions of the tmux server) is no yes: such
//! a keyring is not used either.
//!
//! What this is not: a proof of who the keyring is. A program that leaves
//! its pane **and** takes the mark out of its environment looks like any
//! other program of the user, and any of those can take the name. The path
//! of the program is therefore shown to the user and written into the log.
//! A keyring daemon that protects its memory (gnome-keyring does) hides its
//! path and its environment from other programs; then the name it gives
//! itself is shown, and told apart from a path by having no `/`.

use std::io::Read;

use mimir_proto::{KeyringOwner, KeyringStanding};

use crate::lineage::{self, ProcessId, Seen};

/// The longest text shown for a program, in characters.
const MAX_PROGRAM: usize = 256;
/// The most bytes of an environment that are looked through: more than the
/// system lets a program start with by default. One that is longer cannot
/// be read to its end and counts as unread.
const MAX_ENVIRONMENT: u64 = 4 << 20;
/// What is shown where nothing of a program can be read.
const NOTHING_READ: &str = "?";

/// The owner of the name of the keyring, and whether Mimir uses it.
///
/// `process` is the number the bus says; `roots` are the first processes of
/// the sessions Mimir keeps outside its own process, `None` if those are
/// not known.
pub(super) fn judge(process: Option<u32>, roots: Option<&[u32]>) -> KeyringOwner {
    let Some(number) = process.filter(|number| *number != 0) else {
        return KeyringOwner {
            process: None,
            program: NOTHING_READ.to_owned(),
            standing: KeyringStanding::Unread,
        };
    };
    let standing = match ProcessId::of(number) {
        Some(owner) => {
            let marked = marked(number);
            let standing = standing_of(
                owner,
                std::process::id(),
                roots,
                marked,
                lineage::seen_in_proc,
            );
            // Read about this process, and not about one that got its
            // number in between.
            if owner.still_runs() {
                standing
            } else {
                KeyringStanding::Unread
            }
        }
        None => KeyringStanding::Unread,
    };
    KeyringOwner {
        process: Some(number),
        program: program_of(number),
        standing,
    }
}

/// Whether `owner` belongs to a pane of the Mimir whose process is `mimir`.
/// `marked`: whether its environment carries the mark of a pane, `None` if
/// it is too long to say.
fn standing_of(
    owner: ProcessId,
    mimir: u32,
    roots: Option<&[u32]>,
    marked: Option<bool>,
    look: impl FnMut(u32) -> Option<Seen>,
) -> KeyringStanding {
    // Mimir itself is no program in a pane. (The program serves no
    // keyring; the tests of this crate do, in their own process.)
    if owner.number == mimir {
        return KeyringStanding::Outside;
    }
    let Some(chain) = lineage::whole_ancestry(owner, look) else {
        return KeyringStanding::Unread;
    };
    let descends_from = |number: u32| chain.iter().any(|process| process.number == number);
    if descends_from(mimir) || marked == Some(true) {
        return KeyringStanding::Pane;
    }
    match (roots, marked) {
        (Some(roots), Some(false)) => {
            if roots.iter().any(|root| descends_from(*root)) {
                KeyringStanding::Pane
            } else {
                KeyringStanding::Outside
            }
        }
        _ => KeyringStanding::Unread,
    }
}

/// Whether the environment a process was started with carries the mark of a
/// pane. A process that does not let its environment be read is not marked:
/// a real keyring is one of those, and what it descends from is known
/// without it.
fn marked(process: u32) -> Option<bool> {
    let Ok(file) = std::fs::File::open(format!("/proc/{process}/environ")) else {
        return Some(false);
    };
    let mut environment = Vec::new();
    if file
        .take(MAX_ENVIRONMENT)
        .read_to_end(&mut environment)
        .is_err()
    {
        return Some(false);
    }
    if carries_mark(&environment) {
        return Some(true);
    }
    ((environment.len() as u64) < MAX_ENVIRONMENT).then_some(false)
}

/// Whether the variable of the mark is one of these, each ended by a zero.
fn carries_mark(environment: &[u8]) -> bool {
    environment.split(|byte| *byte == 0).any(|variable| {
        variable
            .strip_prefix(crate::pane_mark::VARIABLE.as_bytes())
            .is_some_and(|rest| rest.first() == Some(&b'='))
    })
}

/// What runs under this number, for the user: its path, or the name it
/// gives itself, or [`NOTHING_READ`].
fn program_of(process: u32) -> String {
    let path = std::fs::read_link(format!("/proc/{process}/exe"))
        .ok()
        .map(|path| plain(&path.to_string_lossy()))
        .filter(|path| path.starts_with('/'));
    path.or_else(|| {
        let name = std::fs::read(format!("/proc/{process}/comm")).ok()?;
        // A name a process gives itself never looks like a path.
        let name = plain(String::from_utf8_lossy(&name).trim_end()).replace('/', "_");
        (!name.is_empty()).then_some(name)
    })
    .unwrap_or_else(|| NOTHING_READ.to_owned())
}

/// One line without a control character and without the signs that turn the
/// direction of writing around, cut to [`MAX_PROGRAM`].
fn plain(text: &str) -> String {
    text.chars()
        .map(|character| match character {
            '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => '?',
            '\u{2028}' | '\u{2029}' => '?',
            other if other.is_control() => '?',
            other => other,
        })
        .take(MAX_PROGRAM)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIMIR: u32 = 500;
    const TMUX: u32 = 600;

    /// A made-up machine: a desktop with a keyring (40), Mimir (500) with a
    /// shell in a pane (510) and what it started (520), and the tmux
    /// server (600) with the first process of a session (610).
    fn look(number: u32) -> Option<Seen> {
        let (parent, started) = match number {
            1 => (0, 5),
            30 => (1, 10),
            40 => (30, 20),
            MIMIR => (30, 100),
            510 => (MIMIR, 110),
            520 => (510, 120),
            TMUX => (1, 105),
            610 => (TMUX, 106),
            620 => (610, 130),
            // Its parent cannot be read.
            700 => (699, 140),
            _ => return None,
        };
        Some(Seen { parent, started })
    }

    fn standing(owner: u32, roots: Option<&[u32]>, marked: Option<bool>) -> KeyringStanding {
        let started = look(owner).expect("a process of the machine").started;
        standing_of(ProcessId::made(owner, started), MIMIR, roots, marked, look)
    }

    /// Finding KR-M1: a keyring in a pane is none, whether the pane runs
    /// below Mimir or below its tmux server, and also once it has left the
    /// pane but still carries its mark.
    ///
    /// Would fail if: `standing_of` left out one of its three questions.
    #[test]
    fn what_belongs_to_a_pane_is_no_keyring() {
        let roots: &[u32] = &[610, TMUX];
        let no = Some(false);
        assert_eq!(standing(40, Some(roots), no), KeyringStanding::Outside);
        assert_eq!(standing(520, Some(roots), no), KeyringStanding::Pane);
        assert_eq!(standing(620, Some(roots), no), KeyringStanding::Pane);
        assert_eq!(standing(40, Some(roots), Some(true)), KeyringStanding::Pane);
    }

    /// What cannot be read is no yes.
    ///
    /// Would fail if: `standing_of` took an ancestry that ends in the
    /// dark, sessions that are not known, or an environment that was not
    /// read to its end for a keyring outside.
    #[test]
    fn what_cannot_be_read_is_no_keyring_either() {
        assert_eq!(
            standing(700, Some(&[]), Some(false)),
            KeyringStanding::Unread
        );
        assert_eq!(standing(40, None, Some(false)), KeyringStanding::Unread);
        assert_eq!(standing(40, Some(&[]), None), KeyringStanding::Unread);
        let nobody = judge(None, Some(&[]));
        assert_eq!(nobody.standing, KeyringStanding::Unread);
        assert_eq!(nobody.program, "?");
    }

    /// The mark is found as a variable of its own and nowhere else.
    #[test]
    fn the_mark_of_a_pane_is_a_variable_of_that_name() {
        assert!(carries_mark(b"HOME=/x\0MIMIR_PANE_MARK=0123\0PATH=/bin\0"));
        assert!(!carries_mark(b"HOME=/x\0PATH=/bin\0"));
        assert!(!carries_mark(b"NOTE=MIMIR_PANE_MARK=1\0"));
        assert!(!carries_mark(b"MIMIR_PANE_MARKS=1\0"));
    }

    /// What is shown of a program is one plain line.
    #[test]
    fn a_program_is_shown_as_one_plain_line() {
        assert_eq!(plain("/usr/bin/a\nb\u{202e}c"), "/usr/bin/a?b?c");
        assert_eq!(plain(&"x".repeat(1000)).len(), MAX_PROGRAM);
        // The program of this test, by its path.
        assert!(program_of(std::process::id()).starts_with('/'));
    }
}
