//! What the tests of every crate share, so that each of these things exists
//! once (audit of the test quality, findings TQ-1, TQ-2, TQ-5 and TQ-6):
//!
//! - [`skip`]: the one way for a test to say that it checked nothing,
//!   because a program is missing on this machine. It is written where the
//!   check counts it, and it is a failure where the check says that
//!   everything must run (`MIMIR_REQUIRE_ALL=1`, set by CI).
//! - [`programs`]: the one list of the programs the tests need and how each
//!   is found (`ci/test-programs.txt`), read here and by `ci/check.sh`.
//! - [`sources`]: the production code of the workspace for the tests that
//!   read source text: every file, at any depth, without what only a test
//!   build has.
//! - [`ports`] and [`sshd`]: a port no other test has, held as long as it
//!   is used, and the throwaway SSH server on it.
//! - [`private`]: a directory only this user can write in, whatever the
//!   umask of the run.
//! - [`tmux`]: the end of every tmux server a test starts.
//!
//! No program links this crate; it is a development dependency only. It
//! knows nothing of Mimir itself, so every crate can use it, the core in
//! its unit tests too.

pub mod ports;
pub mod private;
pub mod programs;
pub mod skip;
pub mod sources;
pub mod sshd;
pub mod tmux;

pub use skip::skip;
