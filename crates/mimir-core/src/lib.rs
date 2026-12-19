//! Sessions, PTY, SSH, agent data, rules and permissions. Must never depend on `gpui`.

pub mod control;
mod core;
pub mod host;
mod pane;
pub mod pty;
pub mod ssh;
pub mod tmux;

pub use crate::core::{Core, CoreOptions, TmuxServer, TmuxSocket};
