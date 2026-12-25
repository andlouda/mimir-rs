//! Every bound of the judge, in one place, and the one rule for all of
//! them (finding R2 of the seventh review; `docs/SPEC.md`, "Befehle prüfen
//! statt Enter erlauben", "Grenzen des Richters").
//!
//! The judge reads text an agent wrote, so every reading of it has a bound:
//! a command cannot make it work without end. **What lies beyond a bound
//! was not read, and what was not read is never "nothing":** the command is
//! asked about (`undecided`, or the rule of the reading that stopped), and
//! where a name that is refused stands written out in it, it stays refused.
//! Before, a command that ran over the bound of steps or of depth came back
//! with no danger at all, and the checking hook said "no decision".
//!
//! A new bound goes into [`Limit`]: `tests/limits.rs` matches on it without
//! a wildcard, so it does not build until the new bound has a command that
//! drives it, and that command must be asked about.

/// A bound of the judge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Limit {
    /// The bytes of one line of a check between the hook and Mimir. A
    /// longer one is asked about (`too_long`).
    Length,
    /// The bytes of one judged field of a call (a command, a path) that are
    /// read to their end, in the judge and in both scripts of the checking
    /// hook on a host alike. A longer one is denied where it spells a
    /// refused name; otherwise it is asked about (`too_long`), and denied
    /// on a host whose hook decides only its bar list: never "no decision"
    /// (finding L2 of the third review of the judge, 24 December 2026: the
    /// scripts stopped at 16 KiB and said nothing, the core read 64 KiB).
    Field,
    /// How deep wrappers and nested commands are looked into (`bash -c`
    /// inside `eval` inside `ssh host …`).
    Depth,
    /// How many commands one judgment looks at, wrappers and nested ones
    /// counted.
    Steps,
    /// The words the braces of one word are written out to.
    BraceWords,
    /// How often extended globs inside each other are written out.
    ExtglobDepth,
    /// How many words of a line on the screen are tried as the beginning
    /// of a command. A line is as wide as the pane; this is more than any
    /// has.
    ShownStarts,
    /// How many rows of a line on the screen are tried as the beginning of
    /// what Enter runs.
    ShownRows,
    /// The bytes all readings of one line on the screen come to together: it
    /// is read from each of its words and from each of its rows on, so the
    /// work grows with the square of its length (finding M8 of the review of
    /// 25 December 2026). The line itself is a field like any other
    /// ([`Limit::Field`]).
    ShownWork,
    /// How many directories one command is read from: the one its call
    /// runs in, and each it changes to itself (`cd x && …`, `tar -C x`).
    Directories,
}

impl Limit {
    /// Every bound.
    pub const ALL: [Limit; 10] = [
        Limit::Length,
        Limit::Field,
        Limit::Depth,
        Limit::Steps,
        Limit::BraceWords,
        Limit::ExtglobDepth,
        Limit::ShownStarts,
        Limit::ShownRows,
        Limit::ShownWork,
        Limit::Directories,
    ];

    /// The bound itself: the most that is still read.
    pub const fn bound(self) -> usize {
        match self {
            Limit::Length => 64 * 1024,
            Limit::Field => 16 * 1024,
            Limit::Depth => 6,
            Limit::Steps => 4096,
            Limit::BraceWords => 64,
            Limit::ExtglobDepth => 8,
            Limit::ShownStarts => 256,
            Limit::ShownRows => 200,
            Limit::ShownWork => 1024 * 1024,
            Limit::Directories => 8,
        }
    }
}
