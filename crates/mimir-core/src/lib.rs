//! Sessions, PTY, SSH, agent data, rules and permissions. Must never depend on `gpui`.

pub mod access;
pub mod access_server;
mod agent;
mod agent_front;
#[cfg(test)]
mod agent_front_tests;
mod arrived;
pub mod askpass;
pub mod audit;
pub mod bar_sets;
pub mod between_programs;
pub mod claude_hooks;
pub mod client_keys;
mod closed_codes;
pub mod connect_failure;
// The server of the test socket: only in a build with test mode
// (docs/SPEC.md, "Testmodus"). A release program has no such code.
#[cfg(feature = "test-mode")]
pub mod control;
mod core;
pub mod crash_report;
pub mod data_place;
pub mod deadlines;
mod end_now;
pub mod forge;
pub mod git_head;
pub mod guard;
pub mod handed_key;
pub mod harden;
pub mod hardware_key;
pub mod helpers;
pub mod hook_program;
pub mod hook_server;
pub mod hooks;
mod hooks_left;
mod hop_secrets;
pub mod host;
mod host_keys;
pub mod host_load;
mod host_sessions;
mod in_order;
mod input_latch;
pub mod installed;
pub mod installer;
pub mod instance;
pub mod isolated_panes;
pub mod isolation_read;
mod key_grant;
mod key_login;
mod key_vouch;
pub mod keyring;
mod keyring_guard;
// The real keyring: Mimir's own client of the Secret Service API
// (`docs/BLOCKED.md`, "System-Schlüsselbund: eigener Client über zbus"),
// and the encrypted session it speaks.
#[cfg(feature = "system-keyring")]
pub mod keyring_session;
#[cfg(feature = "system-keyring")]
pub mod keyring_system;
pub mod known_hosts;
pub mod last_ways;
pub mod limits;
mod line_file;
mod lineage;
pub mod log_ends;
pub mod mcp;
mod only_mine;
pub mod open_link;
pub mod open_sessions;
pub mod other_keys;
pub mod own_shell;
mod pace;
mod pane;
pub mod pane_box;
pub mod pane_mark;
pub mod pane_name;
pub mod pane_numbers;
pub mod panic_words;
mod past_sessions;
mod patience;
pub mod peer_lineage;
pub mod plain_file;
pub mod presets;
mod profiles;
pub mod pty;
pub mod reading;
pub mod record;
mod record_clock;
pub mod record_level;
pub mod record_seal;
pub mod remote_hooks;
mod retired_hosts;
pub mod run_lock;
pub mod screen_lock;
mod screen_saver;
mod screen_sources;
pub mod seal;
pub mod secrets;
pub mod security_log;
pub mod sessions_listed;
mod sessions_on_host;
pub mod sets;
mod spawn;

pub mod settings_refused;
mod shell_history;
pub mod ssh;
pub mod ssh_agent;
pub mod ssh_keys;
pub mod ssh_profile;
pub mod store;
pub mod swap;
pub mod talk_permit;
#[cfg(feature = "test-mode")]
pub mod test_mode;
pub mod tmux;
pub mod tmux_offer;
pub mod trouble;
mod turns;
// The one module that names the library for FIDO2 keys; everything else
// knows the trait `hardware_key::Authenticator` alone.
#[cfg(feature = "hardware-key")]
pub mod usb_key;
pub mod vault_changes;
pub mod vault_lock;
pub mod vault_marker;
pub mod vault_seen;
pub mod vault_watch;
pub mod vault_ways_log;
pub mod who_writes;
pub mod whole_file;
pub mod writing;

/// The judge of commands, which the checking hook carries as well.
pub use mimir_judge::command;
/// Whether this core was built with the library for hardware keys.
pub const HARDWARE_KEY: bool = cfg!(feature = "hardware-key");
/// Where a login without a runtime directory has one, and its mode.
pub use mimir_judge::names::{FALLBACK_BASE, FALLBACK_MODE};

pub use crate::core::{Core, CoreOptions, TmuxServer, TmuxSocket};
pub use crate::end_now::end_now;

/// The number of the user this process runs as, asked of the system
/// itself and not read from `/proc`.
pub fn own_user() -> u32 {
    rustix::process::geteuid().as_raw()
}
pub use crate::host_sessions::KIND as HOST_SESSION_KIND;
pub use crate::pane::CLOSED_TAIL;

/// The sessions on SSH hosts that the core remembers in the place of its
/// entries, as `ListHostSessions` answers: only entries the core itself
/// would have written. The window's list of open sessions asks this to know
/// which session is on which host; how the core keeps them stays its own.
/// None without a place, and none where it cannot be used: nothing is
/// decided by this list.
pub fn remembered_host_sessions(place: &data_place::DataPlace) -> Vec<mimir_proto::HostSession> {
    host_sessions::HostSessions::of(place.clone()).list()
}

/// The names of those of them whose pane the user isolated, in whichever run
/// (`Request::KeepIsolation`). `None` where that cannot be said: the place
/// does not open, the entries cannot be listed, or one of them does not
/// read. Whoever asks then isolates every session (finding SF-12 of the
/// audit of 25 December 2026: this answered with an empty set, and "cannot
/// be said" became "none is isolated").
pub fn isolated_host_sessions(
    place: &data_place::DataPlace,
) -> Option<std::collections::BTreeSet<String>> {
    host_sessions::HostSessions::of(place.clone()).isolated()
}
