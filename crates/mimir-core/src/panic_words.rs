//! What a panic of the program `mimir` prints: where it happened and one
//! fixed sentence, never what it said (`docs/SPEC.md`, "Isolation: was über
//! ein Terminal hinaus gilt", finding I2 of the audit of the isolation).
//!
//! The message of a panic is made from the data at hand. Rust's own
//! messages quote it: a text cut inside a character is printed with up to
//! 256 of its bytes, an `unwrap` prints the error it found, an `expect` on
//! a parsed line the line. In Mimir that data is what a pane showed, what
//! an agent wrote into its session file, or what a hook sent, and standard
//! error of a program of the desktop ends in the journal or in
//! `~/.xsession-errors`: a file Mimir does not list and every pane can
//! read. So the program replaces the hook of the standard library first
//! thing, in every mode it runs in (`mimir_ui`'s `main`), and the hook
//! prints:
//!
//! - the fixed sentence [`SENTENCE`],
//! - the place in Mimir's own source (file and line), which is known when
//!   the program is built and holds nothing of a run.
//!
//! Once the window's run knows its places, the same goes into a report on the
//! disk, with the frames of the program ([`crate::crash_report`]).
//!
//! Not the message, not the name of the thread (a name can be made from
//! data one day), no backtrace here. `mimir-hook` prints nothing at all
//! (`crates/mimir-hook/src/main.rs`): Claude Code would read it.

use std::io::Write;

/// The one sentence a panic prints. Fixed: nothing of the run is in it.
pub const SENTENCE: &str =
    "mimir: an internal error ended a part of the program; what it was about is not printed";

/// Replaces the panic hook of this process. Call it first thing.
///
/// The hook does not panic itself: a standard error that is closed is passed
/// over, and so is a report that cannot be written.
pub fn install() {
    std::panic::set_hook(Box::new(|info| {
        let mut out = std::io::stderr().lock();
        let _ = match info.location() {
            Some(place) => writeln!(out, "{SENTENCE} ({}:{})", place.file(), place.line()),
            None => writeln!(out, "{SENTENCE}"),
        };
        drop(out);
        // The same for the user to read, where this run keeps a report.
        crate::crash_report::note(info);
    }));
}
