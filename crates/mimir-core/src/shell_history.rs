//! A shell that keeps its history in no file (`docs/SPEC.md`, "Kein
//! gemeinsamer Verlauf der Shell"; owner's decision D6): the one place that
//! knows how, for the panes of this machine (`crate::host`) and for those
//! on an SSH host (`crate::ssh`).
//!
//! It is for the shell of a pane that is isolated when the shell starts: a
//! shell that shares its history file with the user's other shells would
//! give their commands to a client that presses the arrow key up in another
//! pane.

/// Puts the words after them into an environment in which the shell keeps
/// its history in no file: bash, sh and zsh read and write none while
/// `HISTFILE` is empty, and fish keeps its history in memory only while
/// `fish_history` is empty. `env` sets them for whatever shell follows,
/// also behind an environment made anew (`crate::ssh::afresh`), where they
/// stand inside it, and becomes that shell. `env` by its path: the `PATH`
/// of a host's shell may not name it (found by the lead: hosts with a
/// `PATH` of their own lost every Server pane).
pub(crate) const NO_HISTORY: [&str; 3] = ["/usr/bin/env", "HISTFILE=", "fish_history="];

/// The words before a shell: [`NO_HISTORY`] for the shell of an isolated
/// pane, none for any other.
pub(crate) fn before_shell(isolated: bool) -> &'static [&'static str] {
    if isolated {
        &NO_HISTORY
    } else {
        &[]
    }
}
