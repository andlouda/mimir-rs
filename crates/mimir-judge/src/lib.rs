//! The one judge of commands and tool calls (`docs/SPEC.md`, "Befehle
//! prüfen statt Enter erlauben" and "Hooks prüfen (PreToolUse)").
//!
//! It is a crate of its own so that everything that decides carries it: the
//! core, for `run_command`, for text typed into a pane and for the hooks of
//! every pane, and `mimir-hook`, which decides on this machine also while
//! no Mimir answers, or something else answers in its place (finding Q1 of
//! the sixth review). It reads texts and says what they are; it opens no
//! file, no socket and no variable.
//!
//! - [`command`]: a command line, a text, a path.
//! - [`call`]: a tool call of Claude Code, and the verdict on it.
//! - [`bar`]: the commands a host bars for its agents.
//! - [`names`]: what the directories of every Mimir are called.
//! - [`limits`]: every bound of the judge, and the rule for what lies
//!   beyond one.

pub mod bar;
pub mod call;
pub mod command;
pub mod limits;
pub mod names;
