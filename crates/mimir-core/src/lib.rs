//! Sessions, PTY, SSH, agent data, rules and permissions. Must never depend on `gpui`.

mod core;
mod pane;
pub mod pty;

pub use crate::core::{Core, CoreOptions};
