//! The audit log of the control interface: who called which tool on which
//! pane and what became of it. Metadata only, never what a tool carried.
//!
//! On disk:
//!
//! ```text
//! <directory>/audit.log      the entries written last
//! <directory>/audit.1.log    the ones before them
//! <directory>/audit.2.log    and so on; the highest number holds the oldest
//! ```
//!
//! One entry is one line of JSON with its keys in this order:
//!
//! ```text
//! {"time":1766160000000,"role":"mcp","client":"claude-code","tool":"read_pane","level":1,"pane":3,"outcome":"done"}
//! {"time":1766160000001,"role":"built_in","client":"mimir","tool":"hello","outcome":"refused","code":"disabled"}
//! {"time":1766160000002,"role":"mcp","client":"claude-code","tool":"open_link","level":2,"address":"https://example.org","has_path":true,"outcome":"done"}
//! ```
//!
//! `level`, `pane`, `profile`, `key`, `size`, `local_port`, `remote_port`,
//! `ssh_key`, `address`, `allowed_by` and `named` are left out when there
//! is none.
//! `size` is the text size a `set_text_size` call chose, one of
//! `TEXT_SIZES`. `local_port` and `remote_port` are the ports of a port
//! forward, and stand only beside one of [`FORWARD_TOOLS`]: the port on
//! this machine (1024 to 65535) of `add_forward` and `remove_forward`, the
//! port on the host (1 to 65535) of `add_forward` alone. Where a forward
//! leads on the host is never written. `named` is `true` when
//! the call gives the pane it opens a name, and stands only beside one of
//! [`NAMING_TOOLS`]; the name itself is never written. `allowed_by` is
//! `"pane"`, `"developer_ssh"` (the developer mode with its switch SSH),
//! `"pane_simple"` (the pane lets simple commands run unasked) or the id of
//! the rule that let a call of level 4 through without a question; or, in
//! the entry that says what became of a call the user was asked about, one
//! of [`YES_WAYS`]: how the user's yes came. Entries
//! with the role `user` and the client `window` say what the user switched
//! about the developer mode, about simple commands in a pane or its highest
//! level, or which
//! settings file of Claude Code the user had Mimir write hooks into; their
//! tool is one of `USER_ACTIONS`, `PANE_ACTIONS` (with the pane) or
//! `HOOK_ACTIONS`, or `HOST_HOOK_ACTIONS` with the profile of the SSH host
//! whose file it was, or one of `VAULT_ACTIONS` with nothing beside it for
//! an export or import of the vault, or `WAY_CONFIRMED` with the profile and
//! the way (`way`) the user said yes to. Entries with the role
//! `hook` and the client `claude-code` say that a hook of Claude Code told
//! Mimir about an agent (`crate::hook_server`, `crate::remote_hooks`): their
//! tool is one of `HOOK_EVENTS`, they name at most the pane the event was
//! taken for and, for a hook on an SSH host, the profile of that host, and
//! have none of the other fields; no session, no tool of the agent and
//! nothing it said. An entry of a hook on an SSH host with `count` stands for
//! that many more lines refused for the same reason in the minute before
//! ([`AuditLog::first_refused`]). The entry `record_dropped` of that role
//! says that a size pushed entries out of the record of the agents
//! (`crate::record::budget`): it has `count`, their number, the pane where
//! it can be told, and no profile ([`AuditLog::record_dropped`]). Entries with the role `login` and the client `ssh` say
//! that Mimir, as the password helper of `ssh`, gave a stored secret for the
//! login of a profile in a pane or withheld it (`crate::askpass`): their
//! tool is one of `LOGIN_EVENTS`, they name the profile and the pane (or
//! neither, for a token nobody knows), for a login that asked the system's
//! keyring the program that answered as one (`keyring`), and nothing else;
//! never the secret and never what `ssh` asked. In the same log, with the same role and client,
//! stand the SSH keys of Mimir (`crate::ssh_keys`): their tool is one of
//! `KEY_EVENTS`, and they carry `ssh_key`, the id of the key, with the
//! profile for a login that used it and nothing else beside it. `code`
//! stands behind a refusal and nowhere else, as
//! `RefusalCode` is written on the wire.
//!
//! `outcome` is `allowed` (the call is carried out now), and then, in a
//! second entry, `done`, `refused`, `client_left` (the client left before
//! anything was carried out) or `unknown` (it was being carried out and no
//! answer came any more).
//!
//! `address` says where the address leads that a call opened or was refused
//! to open: scheme, host and port, with `has_path` and `has_query` where
//! there was a path or a query, never these themselves
//! ([`LoggedAddress`]). For one that is no address `address_unreadable` has
//! its length in bytes.
//!
//! **Terminal content never gets here.** An entry has no field for it, and
//! `AuditSink::record` checks every field again, although the gate that
//! makes the entries has cleaned them: the role and the tool have to be one
//! of the fixed words, the level one of the four, and the name of the client
//! short and without control characters. An entry that fails is refused and
//! nothing of it is written.
//!
//! **An entry is on disk before `record` returns,** and an entry that cannot
//! be written, or whose turn does not come within [`RECORD_PATIENCE`], is an
//! error. The caller then refuses the call, so nothing
//! happens that the log does not know of.
//!
//! A file that an entry would make larger than its limit is moved to
//! `audit.1.log` first, the older files move one number up, the one beyond
//! the last number is removed, and a new `audit.log` starts.
//!
//! Several windows write into the same directory. Inside one `AuditLog` a
//! mutex puts writing, rotating and reading in a row. Between the logs of
//! several windows a lock on the directory does the same (`flock`, which the
//! system releases when a program ends, however it ends). Under that lock a
//! log looks whether the file it has open is still the one under the name
//! `audit.log` (device and inode), and opens the one that is if another
//! window has rotated in the meantime. So no entry goes into a file that was
//! moved away, no two windows rotate at once, and a line is never cut in two
//! by another one. A file system that cannot lock a directory cannot hold
//! the log: opening it fails there.
//!
//! What is on disk is data. A line that is no entry is counted and left out,
//! never trusted and never a reason to panic. Nothing is kept in memory:
//! every `recent` reads the disk.
//!
//! The directory and the files are for their owner alone (modes 0700 and
//! 0600). A link, a directory or anything else that is no regular file in
//! the place of a log file is refused and not followed.

use std::collections::HashMap;
use std::fs::{DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use mimir_proto::control::{NamedKey, RefusalCode, Tool, TEXT_SIZES};
use mimir_proto::ssh::{as_chain, KnownHostsCheck, WayHop};
use mimir_proto::ProfileRestriction;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::line_file::{alone, among_readers, sync_directory, End};
use crate::patience::Deadline;
use crate::security_log::Missing;

mod address;
pub mod change;
mod not_written;
mod void_yes;

pub use address::LoggedAddress;
use change::{ChangeLine, UsersChange};
pub use not_written::{AuditError, LogStep};
pub use void_yes::{VoidDetails, YES_VOID};

/// How long an entry waits for the log at most, for the threads of this
/// program and for other programs together. Another Mimir holds the lock for
/// the write of one line; one that was stopped with it in its hands holds it
/// for good, and nothing here stands still with it (finding R6 of the
/// seventh review). An entry that gives up is not written, and its caller
/// does what it does for a log that cannot be written. The number stands
/// with every other deadline it has to fit ([`crate::deadlines`]).
pub const RECORD_PATIENCE: Duration = crate::deadlines::LOG_ENTRY;

/// The roles a client can have, as they stand in `AuditEntry::role`.
pub const ROLES: [&str; 4] = ["mcp", "built_in", "voice", "test"];
/// The role of an entry the window writes for something the user switched
/// (`crate::access::USER_ROLE`), and the only words such an entry may have
/// as its tool.
pub const USER: &str = "user";
pub const USER_ACTIONS: [&str; 21] = [
    // The user's one switch, "AI may work" (`crate::access::Gate::set_open`):
    // on, off (`allowed_by` says why where it was not the user), and the
    // user's yes before it went on.
    "open_mode_on",
    "open_mode_off",
    "open_mode_confirmed",
    "developer_mode_on",
    "developer_mode_off",
    "developer_ssh_on",
    "developer_ssh_off",
    "developer_off_at_start_on",
    "developer_off_at_start_off",
    // What the user confirmed in the window before it gave an AI more
    // (`crate::access::Widening`); `allowed_by` says how the yes came, one
    // of [`YES_WAYS`], and `level` which level where it is about one.
    "access_confirmed",
    "level_confirmed",
    "developer_mode_confirmed",
    "developer_ssh_confirmed",
    "developer_stays_confirmed",
    "standing_counts_confirmed",
    // What the user took away on this machine as a whole
    // (`crate::access::Gate::take_on_machine`): a level, which `level` names,
    // and whether anything allowed for good counts.
    "machine_level_off",
    "standing_held",
    // And of the clients the user makes (`AI_CLIENT_ACTIONS`).
    "ai_client_make_confirmed",
    "ai_client_level_confirmed",
    "ai_client_unpin_confirmed",
    "ai_clients_checked_confirmed",
];
/// The words of the entries the gate writes when the user makes a client for
/// the control interface, removes one, gives it another highest level
/// (`level` says which), or pins it to a program or lets go of that
/// (`crate::access::Gate::make_client` and its like). They belong to the
/// role [`USER`] alone; `allowed_by` says which client, by its id
/// (`client:<id>`). Never its key, the digest of that, or a path. The last
/// is about the whole list and names none
/// (`crate::access::Gate::clients_are_checked`).
pub const AI_CLIENT_ACTIONS: [&str; 6] = [
    "ai_client_made",
    "ai_client_removed",
    "ai_client_level",
    "ai_client_pinned",
    "ai_client_unpinned",
    "ai_clients_checked",
];
/// The words for a pane that was opened in a box and for one without
/// (`docs/SPEC.md`, "Laufzeit eines Panes"), in this order.
pub const PANE_OPENED: [&str; 2] = ["pane_opened_box", "pane_opened_plain"];
/// The words of the entries the gate writes when the user lets simple
/// commands run unasked in a pane, or has them asked again
/// (`crate::access::Gate::set_simple_commands`), and when the user gives a
/// pane a highest level or takes it away
/// (`crate::access::Gate::set_pane_level`). They belong to the role
/// [`USER`] alone, and the entry names the pane. The last two are for a set
/// of approvals switched on or off in the pane; `allowed_by` says which. And
/// the two the core writes for every pane it opens: whether its program runs
/// in a box ([`PANE_OPENED`]).
pub const PANE_ACTIONS: [&str; 20] = [
    PANE_OPENED[0],
    PANE_OPENED[1],
    "simple_commands_on",
    "simple_commands_off",
    // Auto mode of a pane (`crate::access::Gate::set_auto_mode`): on, off,
    // and taken over from the pane it was opened beside, which
    // `allowed_by` names (`from_pane:<n>`).
    "auto_mode_on",
    "auto_mode_off",
    "auto_mode_inherited",
    // The user's answer to a question about a command in such a pane whose
    // call did not wait for it (`crate::access::QUESTION_ALLOWED`);
    // `allowed_by` says how it came.
    "auto_question_allowed",
    "auto_question_refused",
    "pane_level_read",
    "pane_level_navigate",
    "pane_level_write",
    "pane_level_all",
    "approval_set_on",
    "approval_set_off",
    // What the user confirmed in the window before it widened what AI
    // clients reach in a pane (`crate::access::Widening`); `allowed_by`
    // says how the yes came, one of [`YES_WAYS`].
    "isolation_lifted",
    "simple_commands_confirmed",
    "auto_mode_confirmed",
    "pane_level_confirmed",
    "pane_set_confirmed",
];
/// The words of the entries the gate writes when the user makes or changes a
/// set of approvals, removes one, takes one from a file or confirms that one
/// (`crate::access::Gate::add_set` and its like). They belong to the role
/// [`USER`] alone; `allowed_by` says which set, by its id.
pub const SET_ACTIONS: [&str; 4] = [
    "approval_set_saved",
    "approval_set_removed",
    "approval_set_imported",
    "approval_set_confirmed",
];
/// The words of the entries the gate writes when the user saves or renames a
/// settings preset of their own, deletes one or confirms one
/// (`crate::access::Gate::save_preset` and its like), and when one is applied,
/// has opened what the user said yes to, was taken back, or ended with a run
/// (`crate::access::Gate::finish_preset`). They belong to the role [`USER`]
/// alone; `allowed_by` says which, by its id (`preset:<id>`).
pub const PRESET_ACTIONS: [&str; 8] = [
    "preset_saved",
    "preset_removed",
    "preset_confirmed",
    "preset_applied",
    "preset_opened",
    "preset_taken_back",
    "preset_partly",
    "preset_ended",
];
/// The words of the entries the gate writes when the user makes, changes or
/// removes a bar list (`crate::access::Gate::add_bar_list` and its like), or
/// chooses what the checking hook of this machine does
/// (`crate::access::Gate::local_hook_only_bar`). They belong to the role
/// [`USER`] alone; `allowed_by` says which list, by its id (`bar:<id>`), and
/// is left out for the one of Mimir.
pub const BAR_ACTIONS: [&str; 4] = [
    "bar_list_saved",
    "bar_list_removed",
    "local_hook_only_bar",
    "local_hook_asks",
];
/// The role of an entry the core writes for a message of a hook of a coding
/// agent, the only client such an entry may name, and the only words it may
/// have as its tool: one for every event Mimir takes, and one for a message
/// that was none.
pub const HOOK: &str = "hook";
pub const HOOK_CLIENT: &str = "claude-code";
pub const HOOK_EVENTS: [&str; 15] = [
    "hook_session_start",
    "hook_session_end",
    "hook_user_prompt_submit",
    "hook_pre_tool_use",
    "hook_post_tool_use",
    "hook_post_tool_use_failure",
    "hook_permission_request",
    "hook_notification",
    "hook_stop",
    "hook_subagent_start",
    "hook_subagent_stop",
    "hook_pre_compact",
    "hook_record",
    // Entries of the record of the agents that a size pushed out
    // (`crate::record::DROPPED_WORD`, written by
    // [`AuditLog::record_dropped`]): the pane where it can be told and
    // their number (`count`), outcome `done`.
    "record_dropped",
    "hook_invalid",
];
/// The words of the entries about a call of an agent that Mimir's checking
/// hook held (`docs/SPEC.md`, "Mimir fragt im eigenen Fenster: halten statt
/// fragen"; `crate::core::held_calls`): that a question was put to the user
/// (`hook_held`), how it ended and by whom (the user, an AI client, or
/// nobody, with why), and that one was not put at all (`hook_held_refused`,
/// with the code). Like [`HOOK_EVENTS`] they belong to the role [`HOOK`]
/// alone and name the pane and, for a hook on an SSH host, the profile:
/// never anything of the call. Which client answered stands in the entry of
/// its tool in the log of the control interface.
///
/// `hook_held_by_hand` and `hook_key_sent` are about a question that also
/// stood in a terminal (`crate::core::terminal_key`): it was answered there
/// by hand before anybody answered in Mimir; and the core pressed the key
/// there for an answer given in Mimir, whose own entry stands before it.
pub const HELD_EVENTS: [&str; 13] = [
    "hook_held_by_hand",
    "hook_held_conflict",
    "hook_key_sent",
    "hook_held",
    "hook_held_yes_user",
    "hook_held_yes_client",
    "hook_held_no_user",
    "hook_held_no_client",
    "hook_held_no_time",
    "hook_held_no_gone",
    "hook_held_no_vault",
    "hook_held_no_pane",
    "hook_held_refused",
];
/// The words of the entries the window writes when the user changed the
/// hooks of Claude Code on the page "Hooks" (`crate::claude_hooks`): the
/// file whose hooks were written (Mimir's own or the user's), and whether
/// the user saved edits or set up or removed Mimir's recommended hooks.
/// Like [`USER_ACTIONS`], they belong to the role [`USER`] alone.
pub const HOOK_ACTIONS: [&str; 6] = [
    "hooks_user_written",
    "hooks_mimir_written",
    "hooks_user_recommended_on",
    "hooks_user_recommended_off",
    "hooks_mimir_recommended_on",
    "hooks_mimir_recommended_off",
];
/// The words of the entries the core writes when the user had Mimir set up
/// or remove its hooks in `~/.claude/settings.json` of an SSH host
/// (`crate::remote_hooks`). They belong to the role [`USER`] alone, and the
/// entry names the profile of the host.
pub const HOST_HOOK_ACTIONS: [&str; 2] =
    ["hooks_host_recommended_on", "hooks_host_recommended_off"];
/// What followed on an SSH host from something the user did about Mimir's
/// hooks, beside what they had Mimir write there (finding M2 of the audit
/// of the hooks on hosts, 25 December 2026): the user switched the hooks
/// of a profile off, or deleted the profile, while Mimir's entries stood on
/// the host (or may stand there: the switch was on and the host was not
/// read), where they stay until "Remove"; a removal is about to take away
/// what is left beside the file (dead sockets, the backup that equals the
/// file). A list of its own beside [`HOST_HOOK_ACTIONS`]: the words belong
/// to the role [`USER`] alone, and the entry names the profile and nothing
/// of the file.
pub const HOST_HOOK_EVENTS: [&str; 2] = ["hooks_host_left", "hooks_host_cleared"];
/// The role of an entry for something the core saw by itself, which nobody
/// did through Mimir: neither the user nor a client nor a hook (finding
/// HT-M2 of the review of 25 December 2026: such an entry stood under the
/// role of the user, as if the user had changed the file). Its only client
/// and its only words: Mimir's part of the settings file of a host is
/// another one than the last Mimir wrote or read there (an agent or another
/// device changed it), and that file cannot be read any more. The entry
/// names the profile and nothing else.
pub const CORE: &str = "core";
pub const CORE_CLIENT: &str = "mimir";
pub const HOST_SEEN_EVENTS: [&str; 2] = ["hooks_host_changed", "hooks_host_unreadable"];
/// The word of the entry the core's own log begins a run with where an
/// earlier run could not write all of its lines, and of the one in the place
/// of a line that has no form the log takes (`crate::security_log`). It
/// belongs to the role [`CORE`], with their number (`count`) and nothing else
/// ([`AuditLog::core_lines_lost`]).
pub const CORE_LINES_LOST: &str = "core_lines_lost";
/// The word of the entry a run writes when it finds that entries of the
/// record of an earlier run were never recorded, because the vault was not
/// opened in it (`crate::record::waiting_note`). It belongs to the role
/// [`CORE`], with their number (`count`) where the note said one.
pub const RECORD_NEVER_KEPT: &str = "record_never_kept";
/// The word of the entries the core writes when the user removes an old
/// host key from Mimir's own file of known hosts (`crate::known_hosts`;
/// `docs/SPEC.md`, "Seite 'Bekannte Hosts'"): one before the write
/// (`allowed`), one after it that says what came of it (`done`, or
/// `refused` where the file could not be written). It belongs to the role
/// [`USER`] alone. Since 23 December 2026 the entry names the host, the
/// line and both fingerprints beside the profile
/// ([`AuditLog::record_host_key`]; finding P11 of the fifth review): which
/// key somebody stopped trusting is what the log is asked for. An entry of
/// before has the profile alone.
pub const HOST_KEY_ACTIONS: [&str; 1] = ["host_key_removed"];
/// The word of the entry the core writes when the user says yes to a way no
/// seal vouches for (`docs/SPEC.md`, "Die Frage nach dem Weg"; finding Q8 of
/// the sixth review), before `ssh` starts. It belongs to the role [`USER`]
/// alone, and names the profile and what the question showed: user, host
/// and port of the host and the jump hosts, why it was asked and how Mimir's
/// own file of known hosts stood ([`AuditLog::record_way`]). Where a pane
/// went without a seal is what the log is asked for afterwards.
pub const WAY_CONFIRMED: &str = "way_confirmed";
/// The words of the entries the window writes when the user set up or
/// removed the checking hook of Mimir (`PreToolUse`, with the rules of
/// `permissions.deny`) in a settings file of this machine
/// (`crate::claude_hooks::save_checking`). Like [`HOOK_ACTIONS`], they
/// belong to the role [`USER`] alone. And what the window found when it held
/// the program of that hook against what was installed
/// ([`crate::hook_program::HookProgram::logged`]): one entry whenever it
/// comes to be something else while the hook is set up here.
pub const CHECK_ACTIONS: [&str; 8] = [
    "hooks_user_checking_on",
    "hooks_user_checking_off",
    "hooks_mimir_checking_on",
    "hooks_mimir_checking_off",
    "hook_program_as_installed",
    "hook_program_changed",
    "hook_program_missing",
    "hook_program_unreadable",
];
/// Two more words for what the window found when it held the program of the
/// checking hook of this machine against what was installed
/// (`crate::hook_program`; finding L9 of the review of the third pass of the
/// judge, 24 December 2026): the file was replaced and put back between two
/// looks, and the record of the installation cannot be read, so that the
/// program counts as not checking. A list of its own beside
/// [`CHECK_ACTIONS`]; like those, the words belong to the role [`USER`]
/// alone.
pub const HOOK_PROGRAM_EVENTS: [&str; 2] = [
    crate::hook_program::LOGGED_PUT_BACK,
    crate::hook_program::LOGGED_RECORD_UNREADABLE,
];
/// The words of the entries for what the user did with the record of the
/// agents (`crate::record`): deleted it (with the pane or the profile, or
/// neither for all of it), set the level for this machine, or sealed or
/// removed the plain record of before the seal. Like [`USER_ACTIONS`],
/// they belong to the role [`USER`] alone.
pub const RECORD_ACTIONS: [&str; 6] = [
    "record_deleted",
    "record_local_off",
    "record_local_actions",
    "record_local_prompts",
    "record_plain_sealed",
    "record_plain_removed",
];
/// The words of the entries the core writes about the vault: before the
/// user exports it into a file or imports such a file into it
/// (`docs/SPEC.md`, "Export und Import"), and for its lock ("Selbstsperre
/// des Tresors"): a wrong master password (each one), a lock after the
/// time without use, after a suspend, on a screen lock or because its key
/// does not fit any more, and the user's
/// choice of that time; what the check of the record's public key
/// found at an opening (`crate::record::KEY_SWAPPED_WORD`,
/// `crate::record::KEY_ORPHANED_WORD`); and after an opening, that the key
/// or the index of the seals over rights entries does not read or is gone
/// although the vault lists it (`crate::seal::SealState::Unreadable`); the
/// user's word in the window that a missing vault is gone
/// (`vault_gone_confirmed`, `crate::vault_marker`); and that the open vault
/// took in deletions of secrets made while it was locked, whose files are
/// gone then (`crate::secrets::Vault::when_deletions_are_taken_in`); and
/// that the file of the count of wrong master passwords was no count and
/// closed the way of the master password
/// (`crate::secrets::Vault::when_attempts_are_damaged`); and the user's
/// choice on the page "Vault" to open the vault in this run although the
/// protection of Mimir's memory did not hold (`vault_opened_unprotected`,
/// `docs/SPEC.md`, "Tresor ohne Schutz des Speichers"); and that the user
/// removed a way into the vault (`vault_way_removed`); and every other action
/// on the vault, from setting it up to deleting it
/// ([`crate::vault_changes::VaultChange`]). They belong to the role [`USER`]
/// alone and name nothing: no path, no secret, no name of one, no way in,
/// nothing that was typed. Only a secret kept for a profile or forgotten
/// names that profile, by its id.
pub const VAULT_ACTIONS: [&str; 48] = [
    "vault_exported",
    "vault_imported",
    "vault_master_wrong",
    "vault_locked_idle",
    "vault_locked_suspend",
    "vault_locked_screen",
    "vault_locked_key_replaced",
    "vault_locked_key_unproved",
    "vault_locked_core_ended",
    "vault_locked_unnamed",
    "vault_auto_lock_changed",
    "vault_record_key_swapped",
    "vault_record_key_orphaned",
    crate::record::KEY_ANEW_WORD,
    crate::vault_ways_log::CHANGED_WHILE_DIFFERING,
    crate::vault_ways_log::CHANGED_WHILE_LOST,
    crate::vault_ways_log::WAYS_CONFIRMED,
    "vault_given_up_seals",
    "vault_given_up_record_key",
    "vault_given_up_earlier_record_key",
    "vault_given_up_isolation_marks",
    "vault_given_up_way_record",
    "vault_given_up_restrictions",
    "vault_given_up_log_ends",
    "vault_seals_unreadable",
    crate::seal::LIMITS_LOST,
    crate::log_ends::LOG_CUT,
    crate::log_ends::RECORD_CUT,
    "vault_gone_confirmed",
    "vault_deletions_taken_in",
    "vault_attempts_damaged",
    "vault_opened_unprotected",
    "vault_way_removed",
    "vault_set_up",
    "vault_opened_master",
    "vault_opened_key",
    "vault_key_wrong",
    "vault_locked_asked",
    "vault_key_added",
    "vault_master_changed",
    "vault_key_added_by_key",
    "vault_master_changed_by_key",
    "vault_master_set_by_key",
    "vault_ways_kept_only",
    "vault_taken_over",
    "vault_deleted",
    "vault_secret_stored",
    "vault_secret_forgotten",
];
/// The words of the entries Mimir writes when it turns a program away
/// that connected to the socket of the control interface, before it is
/// greeted (`crate::peer_lineage`; `docs/SPEC.md`, "Isolation: was über ein
/// Terminal hinaus gilt", T10): it runs inside an isolated pane, or nobody
/// could say where it runs. They belong to the role [`USER`] alone and
/// name nothing: no program, no pane.
pub const PEER_ACTIONS: [&str; 2] = ["peer_in_isolated_pane", "peer_not_placed"];
/// The words of the entries the window writes when the user confirmed an
/// entry without its seal on the page "AI", or took it away there
/// (`crate::access::Gate::confirm`, `crate::access::Gate::discard`;
/// `docs/SPEC.md`, "Siegel über Einträge, die Rechte geben oder etwas
/// verbergen"), and the one the core writes before it makes the key and
/// the index of the seals anew (`seals_started_anew`, "Siegel neu
/// anlegen"). And the one the gate writes when, with the vault open, it
/// dropped seals whose entries the user had taken away while it was locked,
/// or sealed what the user had lowered then (`seals_settled`,
/// `crate::access::Gate::settle_seals`). And two about the time without a
/// vault: the core took over once what was there when entries began to need
/// the user's word (`rights_taken_over`,
/// `crate::seal::Seals::take_over_once`), and the user had every entry
/// sealed at once that counted before a vault was set up
/// (`seals_confirmed_together`, `crate::access::Gate::confirm_noted`; one
/// `seal_confirmed` follows for each). And the user lifted what they had
/// restricted in a session no pane shows any more
/// (`session_limits_lifted`, `crate::access::Gate::lift_kept_limit`). And three
/// about a yes that came to nothing (`crate::access::Void`): something on
/// this machine keeps every yes from being written (`yes_held_up`), the
/// vault kept the seal of one that was taken back (`yes_not_taken_back`), and
/// why this one came to nothing ([`YES_VOID`], with [`VoidDetails`]). They
/// belong to the role [`USER`] alone and name nothing, but for the lifted
/// session the profile of the host.
pub const SEAL_ACTIONS: [&str; 10] = [
    "seal_confirmed",
    "seal_discarded",
    "seals_started_anew",
    "seals_settled",
    "rights_taken_over",
    "seals_confirmed_together",
    "session_limits_lifted",
    crate::access::YES_HELD_UP,
    crate::access::YES_NOT_TAKEN_BACK,
    YES_VOID,
];
/// The words of the entries the core writes when somebody answered as the
/// system's keyring and Mimir did not use it (`crate::keyring_guard`): it
/// belongs to one of Mimir's panes, or it cannot be read what it is. They
/// belong to the role [`USER`] alone and carry the program that answered
/// (`keyring`); see [`AuditLog::record_with_keyring`].
pub const KEYRING_FROM_PANE: &str = "keyring_from_pane";
pub const KEYRING_UNREAD: &str = "keyring_unread";
pub const KEYRING_ACTIONS: [&str; 2] = [KEYRING_FROM_PANE, KEYRING_UNREAD];
/// The most characters the program of a keyring may have in an entry.
const MAX_KEYRING_CHARS: usize = 256;
/// The role of an entry the core writes when Mimir, as the password helper
/// of `ssh`, gave a stored secret for a login or withheld it
/// (`crate::askpass`), the only client such an entry may name, and the only
/// words it may have as its tool. Such an entry names the profile and the
/// pane, or neither for a token nobody knows, and nothing else: never the
/// secret, never the question of `ssh`.
pub const LOGIN: &str = "login";
pub const LOGIN_CLIENT: &str = "ssh";
pub const LOGIN_EVENTS: [&str; 3] = [
    "login_secret_given",
    "login_secret_withheld",
    "login_secret_withheld_host_key",
];
/// The words of the entries about the SSH keys of Mimir (`crate::ssh_keys`),
/// in the same log, with the same role and client as [`LOGIN_EVENTS`]: a
/// login used a key (with the key and the profile), a key was made or
/// deleted (with the key alone). Nothing else stands beside them; never
/// anything of the key but its id.
pub const KEY_EVENTS: [&str; 3] = ["login_key_used", "ssh_key_made", "ssh_key_deleted"];
/// The words of the entries about a login with a chosen key that went as
/// the user's SSH settings say (`crate::other_keys`), in the same log with
/// the same role and client: the host took a key (`ssh_key` is then its
/// fingerprint, `SHA256:` and 43 characters, never its path or anything
/// else of it), let the login in without a key, or it is not known with
/// which. With the profile and the pane, nothing else.
pub const ACCEPTED_EVENTS: [&str; 3] = [
    "login_key_accepted",
    "login_without_key",
    "login_key_not_known",
];
/// What stands in `AuditEntry::tool` for the first message of a client.
pub const HELLO: &str = "hello";
/// The word of the entry for a client that gave its place among the
/// connections to another one (`crate::access_server`, `seats`): the
/// server closed its connection, no call of it was under way.
pub const GAVE_WAY: &str = "gave_way";
/// The same where something the user had given to that connection went
/// with it: a permission "for this pane", or the right to end a forward
/// it opened without a question.
pub const GAVE_WAY_LOSING: &str = "gave_way_losing_permissions";
/// The word in the place of [`HELLO`] where the key was the one of a client
/// and the program that said it was not the one the user pinned the client
/// to, or could not be proven (`docs/SPEC.md`, "Schlüssel je KI-Client").
/// Always refused; the entry names the client whose key it was.
pub const HELLO_WRONG_PROGRAM: &str = "hello_wrong_program";
/// The word for a connection that ended before a whole hello came over it
/// (`crate::access_server`). Of nobody: role [`UNKNOWN`], always refused.
pub const NO_HELLO: &str = "no_hello";
/// The role of a client that named none of [`ROLES`], or did not get to say
/// one. Only in an entry that says it was refused at its hello.
pub const UNKNOWN: &str = "unknown";
/// What happened to a client apart from its hello and its calls. Under
/// the role and the name of the client, with nothing beside them.
pub const CLIENT_EVENTS: [&str; 3] = [GAVE_WAY, GAVE_WAY_LOSING, HELLO_WRONG_PROGRAM];
/// The most characters the name of a client may have.
pub const MAX_CLIENT_CHARS: usize = 64;
/// The most bytes the address in a line may have: what the rule for links
/// allows. An earlier Mimir wrote whole addresses.
pub const MAX_ADDRESS_BYTES: usize = mimir_term::links::MAX_ADDRESS_BYTES;
/// The most entries one `AuditLog::recent` returns.
pub const MAX_READ: usize = 1000;

/// A line with more bytes is no entry. The longest line `record` writes has
/// about 420 bytes.
const MAX_LINE_BYTES: usize = 4096;
/// The most bytes of a fixed word (role, tool, code of a refusal) in a line
/// that is read.
const MAX_WORD_BYTES: usize = 48;
/// The largest limit for one file that is taken. As much is read into
/// memory at once.
const MAX_FILE_BYTES: u64 = 16 << 20;
/// The most old files that are kept.
const MAX_OLD_FILES: usize = 100;
/// The file with the entries written last.
pub(crate) const CURRENT_FILE: &str = "audit.log";
/// How often a name is looked at again when the file behind it changes
/// while it is being opened.
const OPEN_ATTEMPTS: usize = 8;

/// One line of the log. Every field is a number, a fixed word, the name a
/// client gave itself (cut and cleaned by the gate) or the host an address
/// leads to: there is no field that could hold terminal content or the text
/// of a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEntry {
    /// Milliseconds since the Unix epoch.
    pub time: u64,
    /// "mcp", "built_in", "voice" or "test".
    pub role: &'static str,
    /// The name of the client: the one the user gave it, and what it calls
    /// itself where it was refused.
    pub client: String,
    /// The name of the tool, or "hello" for the first message of a client.
    pub tool: &'static str,
    /// The level the call needs, 1 to 4; none for "hello".
    pub level: Option<u8>,
    pub pane: Option<u64>,
    /// The id of the SSH profile the call names. An id has a fixed form
    /// (32 characters of 0-9 and a-f), so this is no place for other
    /// text either: an entry with anything else here is not written.
    pub profile: Option<String>,
    /// The key a `send_key` call sends, by its name on the wire. The list of
    /// keys is closed: an entry with another name here is not written.
    pub key: Option<&'static str>,
    /// The text size a `set_text_size` call chose, in pixels. One of
    /// [`TEXT_SIZES`]: an entry with another number here is not written.
    pub size: Option<u32>,
    /// The port on this machine of a port forward a call opened or ended:
    /// from 1024 to 65535, and only beside one of [`FORWARD_TOOLS`], or the
    /// entry is not written.
    pub local_port: Option<u16>,
    /// The port on the host of a forward an `add_forward` call opened:
    /// from 1 to 65535, beside that tool alone, or the entry is not
    /// written. The host it leads to has no place in the log.
    pub remote_port: Option<u16>,
    /// The id of an SSH key of Mimir's (`crate::ssh_keys`) that a login
    /// used or that was made or deleted: only beside one of [`KEY_EVENTS`],
    /// which must have it, and only in the form of an id, or the entry is
    /// not written. Never anything of the key itself.
    pub ssh_key: Option<String>,
    /// Where the address leads that a call opened or was refused to open:
    /// of `open_link` the one the client named, of `open_reference` the one
    /// Mimir made. Never the address itself.
    pub address: Option<LoggedAddress>,
    /// What let a call of level 4 through without a question: `"pane"` (the
    /// user allowed the tool for that pane), `"developer_ssh"`,
    /// `"pane_simple"` (the pane lets simple commands run unasked), the set
    /// of approvals and its rule (`set:<id>:<rule>`) or the id of the rule,
    /// in the form of an id. Beside the words of [`SET_ACTIONS`] and those of
    /// a set in [`PANE_ACTIONS`] it says which set (`set:<id>`), and beside
    /// those of [`BAR_ACTIONS`] which bar list (`bar:<id>`), beside those of
    /// [`PRESET_ACTIONS`] which preset (`preset:<id>`), and beside those of
    /// [`AI_CLIENT_ACTIONS`] which client (`client:<id>`). Anything else
    /// and the entry is not written.
    pub allowed_by: Option<String>,
    /// The call gives the pane it opens a name (`open_pane`,
    /// `connect_profile`, `open_host_session` or `resume_agent_session`
    /// with a name that is left once it is cleaned). Never the name itself:
    /// the log holds no text of a call. Only those four tools may say so;
    /// any other with this set is not written.
    pub named: bool,
    pub outcome: AuditOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditOutcome {
    /// The call passed every check and is carried out now.
    Allowed,
    /// It was carried out.
    Done,
    Refused(RefusalCode),
    /// The client left before the call was handed on: nothing of it was
    /// carried out.
    ClientLeft,
    /// It was being carried out, and no answer came any more (the client
    /// had left and the window did not answer, or Mimir ended): whether it
    /// was carried out is not known.
    Unknown,
}

/// Where entries go.
pub trait AuditSink: Send + Sync + 'static {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError>;

    /// Writes a line about a change Mimir makes for the user. Only
    /// [`change`] can make one: whoever calls this owes the log what came of
    /// the change. The log itself refuses these words in
    /// [`AuditSink::record`]; a sink of a test takes them like any other.
    fn record_change(&self, line: &ChangeLine) -> Result<(), AuditError> {
        self.record(line.entry())
    }

    /// Writes the line about a yes of the user's that came to nothing
    /// ([`YES_VOID`]). The log on the disk does; a sink of a test keeps none
    /// unless it says so, and has no more entries for it than before.
    fn record_void(&self, _time: u64, _void: &VoidDetails) -> Result<(), AuditError> {
        Ok(())
    }

    /// An entry about something that has happened could not be written: it is
    /// counted, and the window says so ([`crate::security_log`]).
    fn missing(&self) {}

    /// Writes an entry about something that has happened already. One that
    /// cannot be written is counted.
    fn record_or_count(&self, entry: &AuditEntry) {
        if self.record(entry).is_err() {
            self.missing();
        }
    }
}

/// How large the log may grow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most bytes one file may have. A file always takes one entry,
    /// however small this is; more than 16 MiB count as 16 MiB.
    pub file_bytes: u64,
    /// How many old files are kept beside the current one; more than 100
    /// count as 100.
    pub old_files: usize,
}

impl Default for Limits {
    /// 1 MiB a file and four old files.
    fn default() -> Self {
        Self {
            file_bytes: 1 << 20,
            old_files: 4,
        }
    }
}

/// What `AuditLog::recent` found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recent {
    /// The newest last.
    pub entries: Vec<ReadEntry>,
    /// How many of the lines that were looked at are no entries.
    pub damaged: usize,
}

/// An entry as read back: the same fields, with owned words (what is on disk
/// is data and is not trusted to be one of the fixed words).
///
/// Only the form is checked: `role`, `tool` and the code of a refusal are up
/// to 32 characters of a-z, 0-9 and `_`, `client` is what `record` would
/// take, and `level` is 1 to 4. A line of any other form is damaged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadEntry {
    pub time: u64,
    pub role: String,
    pub client: String,
    pub tool: String,
    pub level: Option<u8>,
    pub pane: Option<u64>,
    /// The id of an SSH profile, in the form of one.
    pub profile: Option<String>,
    /// The name of a key, one of the closed list of `NamedKey`.
    pub key: Option<String>,
    /// The text size of a `set_text_size` call, one of [`TEXT_SIZES`].
    pub size: Option<u32>,
    /// The ports of a port forward, as `AuditEntry` takes them.
    pub local_port: Option<u16>,
    pub remote_port: Option<u16>,
    /// The id of an SSH key, beside one of [`KEY_EVENTS`] alone.
    pub ssh_key: Option<String>,
    /// Where the address of a call that opens one leads, also of a line in
    /// which an earlier Mimir wrote all of it.
    pub address: Option<LoggedAddress>,
    /// `"pane"` or the id of a rule, as `AuditEntry` takes it.
    pub allowed_by: Option<String>,
    /// The call gave the pane it opened a name, as `AuditEntry` takes it.
    pub named: bool,
    pub outcome: ReadOutcome,
    /// What a check of the checking hook decided ([`HOOK_CHECK`] only).
    pub check: Option<ReadCheck>,
    /// Which host key was removed ([`HOST_KEY_ACTIONS`] only).
    pub host_key: Option<HostKeyDetails>,
    /// Which way the user said yes to ([`WAY_CONFIRMED`] only).
    pub way: Option<WayDetails>,
    /// How many more lines of a host were refused for the same reason in
    /// the minute before this entry ([`AuditLog::record_refused_more`]
    /// only).
    pub count: Option<u64>,
    /// The program that answered as the system's keyring: its path, or
    /// without a `/` the name it gives itself
    /// ([`AuditLog::record_with_keyring`] only).
    pub keyring: Option<String>,
    /// Why a yes came to nothing ([`YES_VOID`] only).
    pub void: Option<VoidDetails>,
}

/// The way of a profile without a seal that counts, as the user saw it and
/// said yes to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WayDetails {
    pub host: WayHop,
    /// The jump hosts, in the order of the way.
    #[serde(
        rename = "jump",
        default,
        skip_serializing_if = "Vec::is_empty",
        with = "as_chain"
    )]
    pub jumps: Vec<WayHop>,
    pub why: ProfileRestriction,
    pub known_hosts: KnownHostsCheck,
}

impl WayDetails {
    /// Whether every name has the form a profile gives it.
    fn fit(&self) -> bool {
        std::iter::once(&self.host).chain(&self.jumps).all(hop_fits)
    }
}

/// Whether a host on a way is one a profile can name, by the rule for the
/// field itself (`crate::ssh_profile`). Shorter than a line is not enough:
/// a sentence is, and it stood in the question about the way as if Mimir had
/// said it (finding R13 of the seventh review).
pub(crate) fn hop_fits(hop: &WayHop) -> bool {
    hop.port != 0
        && crate::ssh_profile::is_host(&hop.host)
        && crate::ssh_profile::is_user_or_none(&hop.user)
}

/// Which old host key the user removed from Mimir's own file of known
/// hosts, and for which new one. A host key is public; its fingerprint is
/// what the user compared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostKeyDetails {
    /// The host as `ssh` looks it up (`crate::known_hosts::known_name`).
    pub host: String,
    /// The line of the file, counted from 1.
    pub line: u32,
    /// The fingerprint of the key that went, computed from the file.
    pub old: String,
    /// The fingerprint of the key the host sent.
    pub sent: String,
}

impl HostKeyDetails {
    /// Whether every part has its one form.
    fn fit(&self) -> bool {
        crate::known_hosts::known_name(&self.host).as_ref() == Some(&self.host)
            && self.line > 0
            && crate::other_keys::is_fingerprint(&self.old)
            && crate::other_keys::is_fingerprint(&self.sent)
    }
}

/// What a check decided, as read back: the tool, the decision and the
/// rule, each one of the fixed words of [`crate::guard`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadCheck {
    pub checked: String,
    pub verdict: String,
    pub rule: String,
}

/// The tool of an entry of the hooks log for one check of the checking
/// hook (`crate::guard`). Only [`AuditLog::record_check`] writes it.
pub const HOOK_CHECK: &str = "hook_check";

/// One check of the checking hook as the hooks log keeps it: when, for
/// which pane (and the profile of an SSH host), the name of the tool, the
/// decision and the rule. Fixed words only; never what the call said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckRecord {
    pub time: u64,
    pub pane: Option<u64>,
    /// The id of an SSH profile, in the form of one.
    pub profile: Option<String>,
    /// One of `crate::guard::TOOLS`, or `unknown` for a line that named
    /// none of them.
    pub checked: &'static str,
    /// `deny`, `ask` or `none`.
    pub verdict: &'static str,
    /// One of `crate::guard::RULES`, or `none`; `pane_auto` for no decision
    /// where auto mode of the pane left the question out.
    pub rule: &'static str,
}

/// Whether the three words of a check are the fixed words they must be.
fn check_words_fit(checked: &str, verdict: &str, rule: &str) -> bool {
    (crate::guard::TOOLS.contains(&checked) || checked == "unknown")
        && matches!(verdict, "deny" | "ask" | "none")
        && (crate::guard::RULES.contains(&rule)
            || rule == "none"
            || (verdict == "none" && rule == crate::guard::Verdict::AUTO.rule))
}

impl AuditLog {
    /// Writes the entry of one check and brings it to the disk. Fails, and
    /// writes nothing, if a word is not one of the fixed words.
    pub fn record_check(&self, record: &CheckRecord) -> Result<(), AuditError> {
        let line = encode_check(record).ok_or(AuditError)?;
        self.write_line(&line)
    }
}

impl AuditLog {
    /// Writes an entry about the removal of a host key
    /// ([`HOST_KEY_ACTIONS`]) and brings it to the disk. Fails, and writes
    /// nothing, if a part does not have its form.
    pub fn record_host_key(
        &self,
        time: u64,
        profile: &str,
        key: &HostKeyDetails,
        outcome: AuditOutcome,
    ) -> Result<(), AuditError> {
        let line = encode_host_key(time, profile, key, outcome).ok_or(AuditError)?;
        self.write_line(&line)
    }
}

impl AuditLog {
    /// Writes an entry with the program that answered as the system's
    /// keyring and brings it to the disk: beside one of [`LOGIN_EVENTS`] of
    /// a login that asked the keyring, or one of [`KEYRING_ACTIONS`], which
    /// stand nowhere without it. Fails, and writes nothing, for any other
    /// entry and for a program that is no short plain line.
    pub fn record_with_keyring(&self, entry: &AuditEntry, keyring: &str) -> Result<(), AuditError> {
        let line = encode_raw(entry, Some(keyring)).ok_or(AuditError)?;
        self.write_line(&line)
    }
}

impl AuditLog {
    /// Writes the entry of the user's yes to a way ([`WAY_CONFIRMED`]) and
    /// brings it to the disk. Fails, and writes nothing, if a part does not
    /// have its form.
    pub fn record_way(&self, time: u64, profile: &str, way: &WayDetails) -> Result<(), AuditError> {
        let line = encode_way(time, profile, way).ok_or(AuditError)?;
        self.write_line(&line)
    }
}

/// Finding M9 of the council: a host that sends lines Mimir refuses fills
/// the log, and with it pushes out what was in there before, the entries of
/// every other host among them. So of the refused lines of one host only
/// the first of each kind in a minute is an entry of its own; the others are
/// one entry with their number.
impl AuditLog {
    /// Whether this refused line is the first of its kind in this minute,
    /// and gets an entry. Any other is counted. Whoever hears `true` asks
    /// [`AuditLog::take_refused`] when the minute is over.
    pub fn first_refused(&self, key: &RefusedKey) -> bool {
        let mut refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
        match refused.get_mut(key) {
            Some(more) => {
                *more = more.saturating_add(1);
                false
            }
            None => {
                refused.insert(key.clone(), 0);
                true
            }
        }
    }

    /// Ends the minute of a kind of refused lines: how many came after the
    /// first. The next one is a first one again.
    pub fn take_refused(&self, key: &RefusedKey) -> u64 {
        self.refused
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(key)
            .unwrap_or(0)
    }

    /// Writes the one entry for `count` more refused lines of this kind and
    /// brings it to the disk. Checks stand under `hook_invalid`: the entry
    /// of a check has the words of one verdict. Fails, and writes nothing,
    /// if a part does not have its form.
    pub fn record_refused_more(
        &self,
        time: u64,
        key: &RefusedKey,
        count: u64,
    ) -> Result<(), AuditError> {
        let line = encode_refused_more(time, key, count).ok_or(AuditError)?;
        self.write_line(&line)
    }
}

/// Finding M5 of the audit of the hooks on hosts: what a size pushes out of
/// the record of the agents is written down before it goes.
impl AuditLog {
    /// Writes the entry for `count` entries of the record of `pane` that
    /// are pushed out now (`crate::record::DROPPED_WORD`) and brings it to
    /// the disk: the pane where it can be told, the number, and nothing of
    /// what they said. Fails, and writes nothing, for no entries.
    pub fn record_dropped(
        &self,
        time: u64,
        pane: Option<u64>,
        count: u64,
    ) -> Result<(), AuditError> {
        let line = encode_dropped(time, pane, count).ok_or(AuditError)?;
        self.write_line(&line)
    }

    /// Writes the entry that says that `count` lines of the core's own log
    /// were not written ([`CORE_LINES_LOST`]). Fails, and writes nothing, for
    /// none.
    pub(crate) fn core_lines_lost(&self, time: u64, count: u64) -> Result<(), AuditError> {
        let line = encode_core_lines_lost(time, count).ok_or(AuditError)?;
        self.write_line(&line)
    }

    /// Writes the entry about entries of the record that an earlier run never
    /// recorded ([`RECORD_NEVER_KEPT`]): how many, `None` where nobody can
    /// tell.
    pub(crate) fn record_never_kept(
        &self,
        time: u64,
        count: Option<u64>,
    ) -> Result<(), AuditError> {
        self.write_line(&encode_never_kept(time, count))
    }

    /// Whether this entry has a form [`AuditSink::record`] takes. One that has
    /// none is never written, however often it is tried: whoever keeps
    /// entries for later asks this, for a disk that takes nothing answers
    /// with the same [`AuditError`].
    pub(crate) fn takes(entry: &AuditEntry) -> bool {
        encode_raw(entry, None).is_some()
    }

    /// Entries this log is owed and cannot write are counted by `log` from
    /// now on, and those it counted itself so far. The first one asked for
    /// stays.
    pub(crate) fn missing_go_to(&self, log: Missing) {
        if self.missing_told.set(log).is_ok() {
            self.tell_missing();
        }
    }

    fn tell_missing(&self) {
        let Some(log) = self.missing_told.get() else {
            return;
        };
        let missing = self.missing.swap(0, Ordering::SeqCst);
        if missing > 0 && !log.count(missing) {
            // Nobody is there any more to say it.
            self.missing.fetch_add(missing, Ordering::SeqCst);
        }
    }
}

impl AuditLog {
    /// Writes the entry for `count` more programs that were turned away for
    /// this reason, one of [`PEER_ACTIONS`]. Fails, and writes nothing, for
    /// none and for any other word.
    pub(crate) fn peers_turned_away(
        &self,
        time: u64,
        word: &str,
        count: u64,
    ) -> Result<(), AuditError> {
        let line = encode_peers(time, word, count).ok_or(AuditError)?;
        self.write_line(&line)
    }
}

/// The line of a number of programs that were turned away.
fn encode_peers(time: u64, word: &str, count: u64) -> Option<String> {
    (count > 0 && PEER_ACTIONS.contains(&word)).then(|| {
        let window = crate::access::WINDOW;
        format!(
            "{{\"time\":{time},\"role\":\"{USER}\",\"client\":\"{window}\",\"tool\":\"{word}\",\"count\":{count},\"outcome\":\"done\"}}\n"
        )
    })
}

/// The line of a number of lines of the core's own log that an earlier run
/// did not write, or nothing for none.
fn encode_core_lines_lost(time: u64, count: u64) -> Option<String> {
    (count > 0).then(|| {
        format!(
            "{{\"time\":{time},\"role\":\"{CORE}\",\"client\":\"{CORE_CLIENT}\",\"tool\":\"{CORE_LINES_LOST}\",\"count\":{count},\"outcome\":\"done\"}}\n"
        )
    })
}

/// The line of entries of the record that were never recorded.
fn encode_never_kept(time: u64, count: Option<u64>) -> String {
    let count = count
        .filter(|count| *count > 0)
        .map(|count| format!(r#","count":{count}"#))
        .unwrap_or_default();
    format!(
        "{{\"time\":{time},\"role\":\"{CORE}\",\"client\":\"{CORE_CLIENT}\",\"tool\":\"{RECORD_NEVER_KEPT}\"{count},\"outcome\":\"done\"}}\n"
    )
}

/// The line of entries pushed out of the record, or nothing for none.
fn encode_dropped(time: u64, pane: Option<u64>, count: u64) -> Option<String> {
    if count == 0 {
        return None;
    }
    let tool = crate::record::DROPPED_WORD;
    let pane = pane
        .map(|pane| format!(r#","pane":{pane}"#))
        .unwrap_or_default();
    Some(format!(
        "{{\"time\":{time},\"role\":\"{HOOK}\",\"client\":\"{HOOK_CLIENT}\",\"tool\":\"{tool}\"{pane},\"count\":{count},\"outcome\":\"done\"}}\n"
    ))
}

/// The line of a number of refused lines, or nothing if it holds what the
/// log does not take.
fn encode_refused_more(time: u64, key: &RefusedKey, count: u64) -> Option<String> {
    let tool = if key.tool == HOOK_CHECK {
        crate::hooks::INVALID_WORD
    } else {
        key.tool
    };
    let known = HOOK_EVENTS.contains(&tool) || HELD_EVENTS.contains(&tool);
    if count == 0 || !known || !is_profile_id(&key.profile) {
        return None;
    }
    let (outcome, code) = outcome_words(AuditOutcome::Refused(key.code))?;
    let profile = &key.profile;
    Some(format!(
        "{{\"time\":{time},\"role\":\"{HOOK}\",\"client\":\"{HOOK_CLIENT}\",\"tool\":\"{tool}\",\"profile\":\"{profile}\",\"count\":{count},\"outcome\":\"{outcome}\"{code}}}\n"
    ))
}

/// The line of a yes to a way, or nothing if it holds what the log does not
/// take.
fn encode_way(time: u64, profile: &str, way: &WayDetails) -> Option<String> {
    if !is_profile_id(profile) || !way.fit() {
        return None;
    }
    let way = serde_json::to_string(way).ok()?;
    let line = format!(
        "{{\"time\":{time},\"role\":\"{USER}\",\"client\":\"{}\",\"tool\":\"{WAY_CONFIRMED}\",\"profile\":\"{profile}\",\"way\":{way},\"outcome\":\"done\"}}\n",
        crate::access::WINDOW,
    );
    (line.len() <= MAX_LINE_BYTES).then_some(line)
}

/// The line of a removed host key, or nothing if it holds what the log does
/// not take.
fn encode_host_key(
    time: u64,
    profile: &str,
    key: &HostKeyDetails,
    outcome: AuditOutcome,
) -> Option<String> {
    if !is_profile_id(profile) || !key.fit() {
        return None;
    }
    let host = serde_json::to_string(&key.host).ok()?;
    let (outcome, code) = outcome_words(outcome)?;
    let line = format!(
        "{{\"time\":{time},\"role\":\"{USER}\",\"client\":\"{}\",\"tool\":\"{}\",\"profile\":\"{profile}\",\"host\":{host},\"line\":{},\"old\":\"{}\",\"sent\":\"{}\",\"outcome\":\"{outcome}\"{code}}}\n",
        crate::access::WINDOW,
        HOST_KEY_ACTIONS[0],
        key.line,
        key.old,
        key.sent
    );
    (line.len() <= MAX_LINE_BYTES).then_some(line)
}

/// How an outcome stands in a line: its word, and the code of a refusal
/// with its name.
fn outcome_words(outcome: AuditOutcome) -> Option<(&'static str, String)> {
    Some(match outcome {
        AuditOutcome::Allowed => ("allowed", String::new()),
        AuditOutcome::Done => ("done", String::new()),
        AuditOutcome::Refused(code) => {
            let word = wire_word(code)?;
            ("refused", format!(r#","code":"{word}""#))
        }
        AuditOutcome::ClientLeft => ("client_left", String::new()),
        AuditOutcome::Unknown => ("unknown", String::new()),
    })
}

/// The line of a check, or nothing if it holds what the log does not take.
fn encode_check(record: &CheckRecord) -> Option<String> {
    if !check_words_fit(record.checked, record.verdict, record.rule) {
        return None;
    }
    let pane = record
        .pane
        .map(|pane| format!(r#","pane":{pane}"#))
        .unwrap_or_default();
    let profile = match &record.profile {
        Some(id) if is_profile_id(id) => format!(r#","profile":"{id}""#),
        Some(_) => return None,
        None => String::new(),
    };
    let line = format!(
        "{{\"time\":{},\"role\":\"{HOOK}\",\"client\":\"{HOOK_CLIENT}\",\"tool\":\"{HOOK_CHECK}\"{pane}{profile},\"checked\":\"{}\",\"verdict\":\"{}\",\"rule\":\"{}\",\"outcome\":\"done\"}}\n",
        record.time, record.checked, record.verdict, record.rule
    );
    (line.len() <= MAX_LINE_BYTES).then_some(line)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadOutcome {
    Allowed,
    Done,
    /// With the code as it stands in the line.
    Refused(String),
    /// See [`AuditOutcome::ClientLeft`].
    ClientLeft,
    /// See [`AuditOutcome::Unknown`].
    Unknown,
}

/// Why the log could not be opened or read. The messages name the path,
/// never a line of the log.
#[derive(Debug, thiserror::Error)]
pub enum AuditOpenError {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    /// What is at the path is not what the log uses: a link or a directory
    /// in the place of a file, or something of another user's. The reason is
    /// one of a few fixed sentences.
    #[error("{path}: {reason}")]
    Refused { path: PathBuf, reason: &'static str },
}

/// The log as files in a directory of the user's.
#[derive(Debug)]
pub struct AuditLog {
    /// Absolute, so that the log stays where it is when the program changes
    /// its working directory.
    directory: PathBuf,
    limits: Limits,
    state: Mutex<State>,
    /// The order in which the threads of this program write their entries:
    /// the order they came in, so that none of them loses its turn to later
    /// ones until its patience is over ([`crate::patience::Turns`]).
    turns: crate::patience::Turns,
    /// The refused lines of hosts whose entry of this minute is written
    /// already, and how many more of the same came since
    /// ([`AuditLog::first_refused`]).
    refused: Mutex<HashMap<RefusedKey, u64>>,
    /// Entries this log was owed and that could not be written, until who
    /// counts them has heard of them ([`AuditSink::missing`]).
    missing: AtomicU64,
    missing_told: OnceLock<Missing>,
}

/// An entry of the log, by its time and the SHA-256 of its line: enough to
/// find it again, and nothing of what it says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogEnd {
    time: u64,
    line: String,
}

impl LogEnd {
    fn of(time: u64, line: &[u8]) -> Self {
        use sha2::{Digest, Sha256};
        let line = Sha256::digest(line)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        Self { time, line }
    }
}

/// Which refused lines of the hooks of a host count as the same: the
/// profile of the host, the word of the entry and the reason.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RefusedKey {
    /// The id of an SSH profile, in the form of one.
    pub profile: String,
    /// One of [`HOOK_EVENTS`], or [`HOOK_CHECK`].
    pub tool: &'static str,
    pub code: RefusalCode,
}

/// What one writer or reader at a time has in its hands.
#[derive(Debug)]
struct State {
    /// The directory, open for the lock on it. The lock belongs to this
    /// handle, so only one thread may use it at a time.
    handle: File,
    /// The file that had the name of the log when the last entry was
    /// written, open for appending. Whether it still has the name is looked
    /// up before every entry.
    current: Option<File>,
    /// When an entry last gave up because another program kept the lock on
    /// the directory for its whole patience. The entries right behind it
    /// try the lock and wait only a moment
    /// ([`crate::deadlines::LOG_ENTRY_BEHIND`]): ten of them in a row do
    /// not stand still for thirty seconds, and the end of the program does
    /// not miss its deadline over them (finding C9 of the review of 24
    /// December 2026).
    gave_up: Option<std::time::Instant>,
}

impl AuditLog {
    /// Opens the log in `directory`, creating it (mode 0700) if needed.
    ///
    /// The directory is for its owner alone: one that is there already and
    /// open to others is closed to them, one that belongs to another user is
    /// refused. No file is made before the first entry. If something that
    /// is no regular file stands in the place of the log, or the directory
    /// cannot be locked, that is an error here already.
    pub fn open(directory: &Path) -> Result<Self, AuditOpenError> {
        Self::open_with(directory, Limits::default())
    }

    /// The log in `directory` if there is one. Nothing is made, or closed to
    /// others, where there never was one.
    ///
    /// Asked without the lock: a log that is being turned over has its name
    /// free for a moment, and then the file number one is there already.
    pub(crate) fn open_there(directory: &Path) -> Result<Option<Self>, AuditOpenError> {
        for name in [CURRENT_FILE, "audit.1.log"] {
            let path = directory.join(name);
            match std::fs::symlink_metadata(&path) {
                Ok(_) => return Self::open(directory).map(Some),
                Err(source) if source.kind() == io::ErrorKind::NotFound => {}
                Err(source) => return Err(AuditOpenError::Io { path, source }),
            }
        }
        Ok(None)
    }

    /// The same with limits of the caller's, for tests: the most bytes one
    /// file may have and how many old files are kept.
    pub fn open_with(directory: &Path, limits: Limits) -> Result<Self, AuditOpenError> {
        let directory = std::path::absolute(directory).map_err(|source| AuditOpenError::Io {
            path: directory.to_owned(),
            source,
        })?;
        let failed = |source| AuditOpenError::Io {
            path: directory.clone(),
            source,
        };
        let refused = |reason| AuditOpenError::Refused {
            path: directory.clone(),
            reason,
        };
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&directory)
            .map_err(failed)?;
        // Asked of the open directory and not of its name, so that what is
        // checked is what is closed to others and what is locked later.
        let handle = File::open(&directory).map_err(failed)?;
        let metadata = handle.metadata().map_err(failed)?;
        if !metadata.is_dir() {
            return Err(refused("it is not a directory"));
        }
        if metadata.uid() != rustix::process::getuid().as_raw() {
            return Err(refused("the directory belongs to another user"));
        }
        // Nobody else gets in, so nobody else reads the log or puts a file
        // in the place of one.
        if metadata.mode() & 0o077 != 0 {
            // One others could write in is used only if it is empty:
            // closing it stops what comes, not what is there (finding L5
            // of the second review, as `ssh_keys::own_directory`). Refused
            // before anything is changed, so that it stays refused.
            let writable = metadata.mode() & 0o022 != 0;
            let has_entries = || -> Result<bool, AuditOpenError> {
                Ok(std::fs::read_dir(&directory)
                    .map_err(failed)?
                    .next()
                    .transpose()
                    .map_err(failed)?
                    .is_some())
            };
            if writable && has_entries()? {
                return Err(refused(
                    "others could write in the directory and it is not empty",
                ));
            }
            handle
                .set_permissions(Permissions::from_mode(0o700))
                .map_err(failed)?;
            if writable && has_entries()? {
                handle
                    .set_permissions(Permissions::from_mode(metadata.mode() & 0o7777))
                    .map_err(failed)?;
                return Err(refused(
                    "others could write in the directory and it is not empty",
                ));
            }
        }
        let log = Self {
            limits: Limits {
                file_bytes: limits.file_bytes.min(MAX_FILE_BYTES),
                old_files: limits.old_files.min(MAX_OLD_FILES),
            },
            turns: crate::patience::Turns::default(),
            state: Mutex::new(State {
                gave_up: None,
                handle,
                current: None,
            }),
            refused: Mutex::new(HashMap::new()),
            missing: AtomicU64::new(0),
            missing_told: OnceLock::new(),
            directory,
        };
        log.look()?;
        Ok(log)
    }

    /// The directory of the log, as an absolute path.
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// The newest entries, the newest last, at most `count` (and at most
    /// `MAX_READ`), read from the current file and the old ones as far as
    /// needed. Lines that are no entries are counted in `damaged` and left
    /// out.
    ///
    /// Only the lines that were looked at are counted: reading stops with
    /// the entry that makes `count` full. Of a file that is larger than a
    /// file of the log may be, only the end is read. Something that is no
    /// regular file in the place of a file that has to be read is an error.
    pub fn recent(&self, count: usize) -> Result<Recent, AuditOpenError> {
        let wanted = count.min(MAX_READ);
        let mut entries = Vec::new();
        let mut damaged: usize = 0;
        if wanted > 0 {
            let deadline = Deadline::after(RECORD_PATIENCE);
            let state = self.state(deadline)?;
            // No writer adds a line or moves a file while the files are
            // read, so no entry is seen twice and none is missed.
            let _among_readers = among_readers(&state.handle, deadline)
                .map_err(|source| self.at_directory(source))?;
            'files: for number in 0..=self.limits.old_files {
                let Some(bytes) = read_end(&self.file(number), self.read_limit())? else {
                    continue;
                };
                if bytes.is_empty() {
                    continue;
                }
                // From the newest line to the oldest.
                for line in lines(&bytes).rev() {
                    match decode(line) {
                        Some(entry) => {
                            entries.push(entry);
                            if entries.len() >= wanted {
                                break 'files;
                            }
                        }
                        None => damaged = damaged.saturating_add(1),
                    }
                }
            }
        }
        entries.reverse();
        Ok(Recent { entries, damaged })
    }

    /// What stands last in the log, to be found again by
    /// ([`AuditLog::still_has`]). `None` for an empty log.
    pub fn end(&self) -> Result<Option<LogEnd>, AuditOpenError> {
        let mut end = None;
        self.each_from_the_newest(|line| {
            end = decode(line).map(|entry| LogEnd::of(entry.time, line));
            end.is_none()
        })?;
        Ok(end)
    }

    /// Whether the entry that once stood last is still there, or can have
    /// left the log in the way entries do: with the oldest file, when all
    /// that is left is newer. `false` where older entries stand there without
    /// it, or where fewer files are left than a rotation leaves.
    pub fn still_has(&self, end: &LogEnd) -> Result<bool, AuditOpenError> {
        let (mut found, mut older) = (false, false);
        let files = self.each_from_the_newest(|line| {
            if let Some(entry) = decode(line) {
                found |= LogEnd::of(entry.time, line) == *end;
                older |= entry.time <= end.time;
            }
            !found
        })?;
        Ok(found || (!older && files > self.limits.old_files))
    }

    /// Hands every line to `look`, the newest first, until it says `false`.
    /// How many files were there.
    fn each_from_the_newest(
        &self,
        mut look: impl FnMut(&[u8]) -> bool,
    ) -> Result<usize, AuditOpenError> {
        let deadline = Deadline::after(RECORD_PATIENCE);
        let state = self.state(deadline)?;
        let _among_readers =
            among_readers(&state.handle, deadline).map_err(|source| self.at_directory(source))?;
        let mut files = 0;
        for number in 0..=self.limits.old_files {
            let Some(bytes) = read_end(&self.file(number), self.read_limit())? else {
                continue;
            };
            files += 1;
            if !bytes.is_empty() && !lines(&bytes).rev().all(&mut look) {
                break;
            }
        }
        Ok(files)
    }

    /// Adds a line and brings it to the disk, or gives up after
    /// [`RECORD_PATIENCE`] if the log is somebody else's for that long.
    ///
    /// The one way into the file for every entry of every kind, so the key of
    /// a client is hidden here: a program can say one as its name, or in an
    /// address (finding L4 of the review of 28 December 2026).
    fn write_line(&self, line: &str) -> Result<(), AuditError> {
        let line = crate::client_keys::hide_keys(line);
        let deadline = Deadline::after(RECORD_PATIENCE);
        // One entry after the other, in the order they came.
        let failed = |step, why: &AuditOpenError| AuditError::at(step, &self.directory, why);
        let _turn = (self.turns.wait(deadline))
            .map_err(|source| failed(LogStep::Turn, &self.at_directory(source)))?;
        let mut state = (self.state(deadline)).map_err(|why| failed(LogStep::InUse, &why))?;
        crate::writing::file(|| self.append(&mut state, line.as_bytes(), deadline))
            .map_err(|why| failed(LogStep::File, &why))
    }

    /// Takes the lock once and looks at the current file, so that a log that
    /// cannot be used is known when it is opened and not with the first call
    /// of a client. A file that is open to others is closed to them here.
    fn look(&self) -> Result<(), AuditOpenError> {
        let deadline = Deadline::after(RECORD_PATIENCE);
        let state = self.state(deadline)?;
        let _among_readers =
            among_readers(&state.handle, deadline).map_err(|source| self.at_directory(source))?;
        open_existing(&self.file(0), false)?;
        Ok(())
    }

    /// What the mutex guards. A thread that panicked with it in its hands
    /// leaves nothing behind that is trusted: whether the open file is still
    /// the log is looked up before every entry.
    fn state(&self, deadline: Deadline) -> Result<MutexGuard<'_, State>, AuditOpenError> {
        crate::turns::taking("the lock of a log");
        deadline
            .mutex(&self.state)
            .map_err(|source| self.at_directory(source))
    }

    /// The path of a file of the log: number 0 is the current one, the
    /// higher the number the older the entries.
    fn file(&self, number: usize) -> PathBuf {
        if number == 0 {
            self.directory.join(CURRENT_FILE)
        } else {
            self.directory.join(format!("audit.{number}.log"))
        }
    }

    /// The most bytes that are read of one file. The files this log writes
    /// are never larger: a file has more than its limit only if its one
    /// entry alone is longer, and no line is longer than `MAX_LINE_BYTES`.
    fn read_limit(&self) -> u64 {
        self.limits.file_bytes.max(length_of(MAX_LINE_BYTES))
    }

    fn at_directory(&self, source: io::Error) -> AuditOpenError {
        AuditOpenError::Io {
            path: self.directory.clone(),
            source,
        }
    }

    /// Adds a line to the log and brings it to the disk.
    fn append(
        &self,
        state: &mut State,
        line: &[u8],
        deadline: Deadline,
    ) -> Result<(), AuditOpenError> {
        let path = self.file(0);
        let failed = |source| AuditOpenError::Io {
            path: path.clone(),
            source,
        };
        let file = {
            let _alone = alone(&state.handle, deadline, &mut state.gave_up)
                .map_err(|source| self.at_directory(source))?;
            // The file that is open is used only while it has the name of
            // the log. Another window may have moved it away since.
            let kept = match state.current.take() {
                Some(file) if has_name(&file, &path).map_err(failed)? => Some(file),
                _ => None,
            };
            let mut file = match kept {
                Some(file) => file,
                None => open_for_appending(&path, &self.directory)?,
            };
            let mut end = End::of(&file).map_err(failed)?;
            if end.size > 0 && end.size.saturating_add(end.needed(line)) > self.limits.file_bytes {
                drop(file);
                self.rotate()?;
                file = open_for_appending(&path, &self.directory)?;
                end = End::of(&file).map_err(failed)?;
            }
            end.add(&file, line).map_err(failed)?;
            file
        };
        file.sync_data().map_err(failed)?;
        state.current = Some(file);
        Ok(())
    }

    /// Makes the name of the log free: the old files move one number up
    /// into the first number that is free, and the full log becomes number
    /// one. If every number is taken, the file with the highest goes first.
    /// Only called with the lock on the directory.
    ///
    /// Moving into the first free number, and not always the whole row,
    /// keeps a rotation that failed half way from costing an old file when
    /// it is tried again.
    fn rotate(&self) -> Result<(), AuditOpenError> {
        let keep = self.limits.old_files;
        if keep == 0 {
            remove(&self.file(0))?;
        } else {
            let free = match self.first_free()? {
                Some(free) => free,
                None => {
                    remove(&self.file(keep))?;
                    keep
                }
            };
            for number in (1..free).rev() {
                move_up(&self.file(number), &self.file(number + 1))?;
            }
            move_up(&self.file(0), &self.file(1))?;
        }
        sync_directory(&self.directory);
        Ok(())
    }

    /// The lowest number of an old file that nothing has.
    fn first_free(&self) -> Result<Option<usize>, AuditOpenError> {
        for number in 1..=self.limits.old_files {
            if !is_there(&self.file(number))? {
                return Ok(Some(number));
            }
        }
        Ok(None)
    }
}

impl AuditSink for AuditLog {
    /// Writes the entry as one line and brings it to the disk. Fails, and
    /// writes nothing, if the entry holds anything but the fixed words, a
    /// level from 1 to 4 and a name of up to 64 characters without control
    /// characters, or if its word is one of [`UsersChange`]: those go through
    /// [`change`] alone.
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        let line = encode_raw(entry, None).ok_or(AuditError)?;
        self.write_line(&line)
    }

    fn record_change(&self, line: &ChangeLine) -> Result<(), AuditError> {
        let line = encode_with(line.entry(), line.keyring()).ok_or(AuditError)?;
        self.write_line(&line)
    }

    fn record_void(&self, time: u64, void: &VoidDetails) -> Result<(), AuditError> {
        let line = void_yes::encode(time, void).ok_or(AuditError)?;
        self.write_line(&line)
    }

    fn missing(&self) {
        self.missing.fetch_add(1, Ordering::SeqCst);
        self.tell_missing();
    }
}

/// The line of an entry with its line break, or nothing if the entry holds
/// what the log does not take, or if its word is one of a change that owes
/// the log what came of it.
fn encode_raw(entry: &AuditEntry, keyring: Option<&str>) -> Option<String> {
    match UsersChange::of_word(entry.tool) {
        Some(_) => None,
        None => encode_with(entry, keyring),
    }
}

/// The line of an entry of any word.
#[cfg(test)]
fn encode(entry: &AuditEntry) -> Option<String> {
    encode_with(entry, None)
}

/// The line of an entry, with the program that answered as the system's
/// keyring where one did.
fn encode_with(entry: &AuditEntry, keyring: Option<&str>) -> Option<String> {
    let time = entry.time;
    let role = entry.role;
    let tool = entry.tool;
    // The lists decide. The form is asked for as well, so that a word that
    // is added to a list one day cannot break the line either.
    // What the user switched has its own role and its own words, and no
    // client role may use those words.
    let by_user = role == USER;
    // What a hook said has its own role and its own words too.
    let by_hook = role == HOOK;
    // And what the password helper did with a stored secret.
    let by_login = role == LOGIN;
    // And what the core saw by itself.
    let by_core = role == CORE;
    // And whoever was refused before it was known what it is.
    let by_nobody = role == UNKNOWN && matches!(entry.outcome, AuditOutcome::Refused(_));
    let role_is_known =
        (ROLES.contains(&role) || by_user || by_hook || by_login || by_core || by_nobody)
            && is_word(role);
    let tool_is_known = if by_login {
        LOGIN_EVENTS.contains(&tool)
            || KEY_EVENTS.contains(&tool)
            || ACCEPTED_EVENTS.contains(&tool)
    } else if by_user {
        USER_ACTIONS.contains(&tool)
            || (PANE_ACTIONS.contains(&tool)
                // A choice of sets confirmed for a session no pane shows.
                && (entry.pane.is_some() || tool == crate::access::SET_ON))
            || SET_ACTIONS.contains(&tool)
            || PRESET_ACTIONS.contains(&tool)
            || BAR_ACTIONS.contains(&tool)
            || AI_CLIENT_ACTIONS.contains(&tool)
            || HOOK_ACTIONS.contains(&tool)
            || HOST_HOOK_ACTIONS.contains(&tool)
            || (HOST_HOOK_EVENTS.contains(&tool) && entry.profile.is_some())
            || (HOST_KEY_ACTIONS.contains(&tool) && entry.profile.is_some())
            || CHECK_ACTIONS.contains(&tool)
            || HOOK_PROGRAM_EVENTS.contains(&tool)
            || RECORD_ACTIONS.contains(&tool)
            || VAULT_ACTIONS.contains(&tool)
            || PEER_ACTIONS.contains(&tool)
            || SEAL_ACTIONS.contains(&tool)
            || KEYRING_ACTIONS.contains(&tool)
    } else if by_hook {
        HOOK_EVENTS.contains(&tool) || HELD_EVENTS.contains(&tool)
    } else if by_core {
        HOST_SEEN_EVENTS.contains(&tool)
    } else if by_nobody {
        tool == HELLO || tool == NO_HELLO
    } else {
        tool == HELLO
            || CLIENT_EVENTS.contains(&tool)
            || Tool::NAMES.contains(&tool)
            || test_interface_word(role, tool)
    } && is_word(tool);
    // An entry of the core names the profile of the host, and nothing else.
    let core_is_plain = !by_core
        || (entry.client == CORE_CLIENT
            && entry.profile.is_some()
            && entry.pane.is_none()
            && entry.level.is_none()
            && entry.key.is_none()
            && entry.size.is_none()
            && entry.address.is_none()
            && entry.allowed_by.is_none());
    // An entry of a hook names the event, the pane and, for a hook on an SSH
    // host, the profile of that host (in the form of an id, checked below),
    // and nothing else: no level, no key, no size, no address, and no
    // other client.
    let hook_is_plain = !by_hook
        || (entry.client == HOOK_CLIENT
            && entry.level.is_none()
            && entry.key.is_none()
            && entry.size.is_none()
            && entry.address.is_none()
            && entry.allowed_by.is_none());
    // An entry of a login names the profile and the pane, and nothing
    // else either.
    let login_is_plain = !by_login
        || (entry.client == LOGIN_CLIENT
            && entry.level.is_none()
            && entry.key.is_none()
            && entry.size.is_none()
            && entry.address.is_none()
            && entry.allowed_by.is_none());
    if !hook_is_plain
        || !login_is_plain
        || !core_is_plain
        || !named_fits(entry.named, role, tool)
        || !keyring_fits(keyring, role, tool)
        || !ports_fit(entry.local_port, entry.remote_port, role, tool)
        || !ssh_key_fits(
            entry.ssh_key.as_deref(),
            entry.profile.is_some(),
            entry.pane.is_some(),
            role,
            tool,
        )
    {
        return None;
    }
    let level_is_known = entry.level.is_none_or(|level| (1..=4).contains(&level));
    if !(role_is_known && tool_is_known && level_is_known && is_client_name(&entry.client)) {
        return None;
    }
    // The one text of free form. Written as a JSON string, so that a
    // quotation mark or a backslash in it stays inside of it.
    let client = serde_json::to_string(&entry.client).ok()?;
    let level = entry
        .level
        .map(|level| format!(r#","level":{level}"#))
        .unwrap_or_default();
    let pane = entry
        .pane
        .map(|pane| format!(r#","pane":{pane}"#))
        .unwrap_or_default();
    let profile = match &entry.profile {
        Some(id) if is_profile_id(id) => format!(r#","profile":"{id}""#),
        // Not an id: not a thing this log holds.
        Some(_) => return None,
        None => String::new(),
    };
    let key = match entry.key {
        Some(name) if NamedKey::NAMES.contains(&name) => format!(r#","key":"{name}""#),
        // Not a key of the list: not a thing this log holds.
        Some(_) => return None,
        None => String::new(),
    };
    let size = match entry.size {
        Some(size) if TEXT_SIZES.contains(&size) => format!(r#","size":{size}"#),
        // Not a text size: not a thing this log holds.
        Some(_) => return None,
        None => String::new(),
    };
    // Checked above by `ports_fit`.
    let local_port = entry
        .local_port
        .map(|port| format!(r#","local_port":{port}"#))
        .unwrap_or_default();
    let remote_port = entry
        .remote_port
        .map(|port| format!(r#","remote_port":{port}"#))
        .unwrap_or_default();
    // Checked above by `ssh_key_fits`: an id and nothing else.
    let ssh_key = entry
        .ssh_key
        .as_ref()
        .map(|id| format!(r#","ssh_key":"{id}""#))
        .unwrap_or_default();
    // Where it leads, never the address itself.
    let address = match &entry.address {
        Some(address) => address.encode()?,
        None => String::new(),
    };
    let allowed_by = match &entry.allowed_by {
        Some(by) if is_allowed_by(by) => format!(r#","allowed_by":"{by}""#),
        Some(_) => return None,
        None => String::new(),
    };
    let named = if entry.named { r#","named":true"# } else { "" };
    // Checked above by `keyring_fits`; a path of this machine, again as a
    // JSON string.
    let keyring = match keyring {
        Some(program) => format!(r#","keyring":{}"#, serde_json::to_string(program).ok()?),
        None => String::new(),
    };
    let (outcome, code) = outcome_words(entry.outcome)?;
    let mut line = format!(
        r#"{{"time":{time},"role":"{role}","client":{client},"tool":"{tool}"{level}{pane}{profile}{key}{size}{local_port}{remote_port}{ssh_key}{address}{allowed_by}{named}{keyring},"outcome":"{outcome}"{code}}}"#
    );
    line.push('\n');
    (line.len() <= MAX_LINE_BYTES).then_some(line)
}

/// The word of a refusal as `RefusalCode` is written on the wire.
fn wire_word(code: RefusalCode) -> Option<String> {
    let written = serde_json::to_string(&code).ok()?;
    let word = written.strip_prefix('"')?.strip_suffix('"')?;
    is_word(word).then(|| word.to_owned())
}

/// Reads a line as an entry. `None` for every line that is not one: no
/// JSON object, a key missing, a key no entry has, a value of another form.
///
/// A key that is written twice counts once, with what was written last.
fn decode(line: &[u8]) -> Option<ReadEntry> {
    if line.len() > MAX_LINE_BYTES {
        return None;
    }
    let Ok(Value::Object(mut fields)) = serde_json::from_slice::<Value>(line) else {
        return None;
    };
    let time = fields.remove("time")?.as_u64()?;
    let role = word(fields.remove("role")?)?;
    let client = match fields.remove("client")? {
        Value::String(name) if is_client_name(&name) => name,
        _ => return None,
    };
    let tool = word(fields.remove("tool")?)?;
    let level = match fields.remove("level") {
        Some(level) => Some(
            level
                .as_u64()
                .and_then(|level| u8::try_from(level).ok())
                .filter(|level| (1..=4).contains(level))?,
        ),
        None => None,
    };
    let pane = match fields.remove("pane") {
        Some(pane) => Some(pane.as_u64()?),
        None => None,
    };
    let profile = match fields.remove("profile") {
        Some(Value::String(id)) if is_profile_id(&id) => Some(id),
        Some(_) => return None,
        None => None,
    };
    let key = match fields.remove("key") {
        Some(Value::String(name)) if NamedKey::NAMES.contains(&name.as_str()) => Some(name),
        Some(_) => return None,
        None => None,
    };
    let size = match fields.remove("size") {
        Some(size) => Some(
            size.as_u64()
                .and_then(|size| u32::try_from(size).ok())
                .filter(|size| TEXT_SIZES.contains(size))?,
        ),
        None => None,
    };
    let port = |value: Option<Value>| -> Option<Option<u16>> {
        match value {
            Some(port) => Some(Some(u16::try_from(port.as_u64()?).ok()?)),
            None => Some(None),
        }
    };
    let local_port = port(fields.remove("local_port"))?;
    let remote_port = port(fields.remove("remote_port"))?;
    if !ports_fit(local_port, remote_port, &role, &tool) {
        return None;
    }
    let ssh_key = match fields.remove("ssh_key") {
        Some(Value::String(id)) => Some(id),
        Some(_) => return None,
        None => None,
    };
    if !ssh_key_fits(
        ssh_key.as_deref(),
        profile.is_some(),
        pane.is_some(),
        &role,
        &tool,
    ) {
        return None;
    }

    let address = LoggedAddress::decode(&mut fields)?;
    let allowed_by = match fields.remove("allowed_by") {
        Some(Value::String(by)) if is_allowed_by(&by) => Some(by),
        Some(_) => return None,
        None => None,
    };
    // Written only as `true`, and only beside a tool that opens a pane.
    let named = match fields.remove("named") {
        Some(Value::Bool(true)) => true,
        Some(_) => return None,
        None => false,
    };
    if !named_fits(named, &role, &tool) {
        return None;
    }
    let keyring = match fields.remove("keyring") {
        Some(Value::String(program)) => Some(program),
        Some(_) => return None,
        None => None,
    };
    if !keyring_fits(keyring.as_deref(), &role, &tool) {
        return None;
    }
    // The three words of a check stand beside `hook_check` and nowhere
    // else, all three.
    let is_check = role == HOOK && tool == HOOK_CHECK;
    let check = match (
        fields.remove("checked"),
        fields.remove("verdict"),
        fields.remove("rule"),
    ) {
        (None, None, None) if !is_check => None,
        (Some(Value::String(checked)), Some(Value::String(verdict)), Some(Value::String(rule)))
            if is_check && check_words_fit(&checked, &verdict, &rule) =>
        {
            Some(ReadCheck {
                checked,
                verdict,
                rule,
            })
        }
        _ => return None,
    };
    // The four parts of a removed host key stand beside that word of the
    // user's alone, all of them or, in an entry of before, none.
    let host_key = match (
        fields.remove("host"),
        fields.remove("line"),
        fields.remove("old"),
        fields.remove("sent"),
    ) {
        (None, None, None, None) => None,
        (
            Some(Value::String(host)),
            Some(line),
            Some(Value::String(old)),
            Some(Value::String(sent)),
        ) if role == USER && HOST_KEY_ACTIONS.contains(&tool.as_str()) => {
            let line = u32::try_from(line.as_u64()?).ok()?;
            let details = HostKeyDetails {
                host,
                line,
                old,
                sent,
            };
            Some(details).filter(HostKeyDetails::fit).map(Some)?
        }
        _ => return None,
    };
    // The number of refused lines stands beside the refusal of a hook of a
    // host, the number of entries pushed out of the record beside its word
    // (with the pane where it could be told, and no profile), and a number
    // stands nowhere else.
    // The same for lines of a log that were never written, and for entries
    // of the record an earlier run never recorded.
    let is_dropped = (role == HOOK && tool == crate::record::DROPPED_WORD)
        || (role == CORE
            && (tool == CORE_LINES_LOST || tool == RECORD_NEVER_KEPT)
            && pane.is_none())
        // And for programs that were turned away in one minute.
        || (role == USER && PEER_ACTIONS.contains(&tool.as_str()) && pane.is_none());
    let count = match fields.remove("count") {
        Some(count) if is_dropped && profile.is_none() => {
            Some(count.as_u64().filter(|count| *count > 0)?)
        }
        Some(count)
            if role == HOOK && !is_check && !is_dropped && profile.is_some() && pane.is_none() =>
        {
            Some(count.as_u64().filter(|count| *count > 0)?)
        }
        Some(_) => return None,
        None => None,
    };
    // The way stands beside its word of the user's alone, and always there.
    let is_way = role == USER && tool == WAY_CONFIRMED;
    let way = match fields.remove("way") {
        None if !is_way => None,
        Some(way) if is_way && profile.is_some() => Some(
            serde_json::from_value::<WayDetails>(way)
                .ok()
                .filter(WayDetails::fit)?,
        ),
        _ => return None,
    };
    let void = void_yes::decode(fields.remove("void"), &role, &tool)?;
    let outcome = fields.remove("outcome")?;
    let code = fields.remove("code");
    if !fields.is_empty() {
        return None;
    }
    let outcome = match (outcome.as_str()?, code) {
        ("allowed", None) => ReadOutcome::Allowed,
        ("done", None) => ReadOutcome::Done,
        ("refused", Some(code)) => ReadOutcome::Refused(word(code)?),
        ("client_left", None) => ReadOutcome::ClientLeft,
        ("unknown", None) => ReadOutcome::Unknown,
        _ => return None,
    };
    // Refused lines were refused; entries that were pushed out are gone.
    let count_fits = if is_dropped {
        matches!(outcome, ReadOutcome::Done)
    } else {
        matches!(outcome, ReadOutcome::Refused(_))
    };
    if count.is_some() && !count_fits {
        return None;
    }
    Some(ReadEntry {
        time,
        role,
        client,
        tool,
        level,
        pane,
        profile,
        key,
        size,
        local_port,
        remote_port,
        ssh_key,
        address,
        allowed_by,
        named,
        outcome,
        check,
        host_key,
        way,
        count,
        keyring,
        void,
    })
}

/// Whether the id of an SSH key may stand (or must stand) in an entry of
/// this role and tool: one of [`KEY_EVENTS`] of the role [`LOGIN`] has one
/// in the form of an id; `login_key_used` names the profile as well and no
/// pane, the making and deleting of a key neither. Every other entry has
/// none.
fn ssh_key_fits(
    ssh_key: Option<&str>,
    has_profile: bool,
    has_pane: bool,
    role: &str,
    tool: &str,
) -> bool {
    if role == LOGIN && ACCEPTED_EVENTS.contains(&tool) {
        // The fingerprint of the key the host took, beside that one alone.
        return match ssh_key {
            None => tool != "login_key_accepted" && has_profile && has_pane,
            Some(fingerprint) => {
                tool == "login_key_accepted"
                    && crate::other_keys::is_fingerprint(fingerprint)
                    && has_profile
                    && has_pane
            }
        };
    }
    let key_event = role == LOGIN && KEY_EVENTS.contains(&tool);
    match ssh_key {
        None => !key_event,
        Some(id) => {
            let with_profile = tool == "login_key_used";
            key_event && is_profile_id(id) && has_profile == with_profile && !has_pane
        }
    }
}

/// The tools whose entry may say that they gave the pane they open a name
/// (`crate::access::names_at_creation`). `name_pane` is not among them: it
/// names a pane there is, asked every time, and its entry names the pane.
pub const NAMING_TOOLS: [&str; 4] = [
    "open_pane",
    "connect_profile",
    "open_host_session",
    "resume_agent_session",
];

/// Whether the mark of a name given at creation may stand in an entry of
/// this role and tool: only in a call of a client to one of
/// [`NAMING_TOOLS`].
fn named_fits(named: bool, role: &str, tool: &str) -> bool {
    !named || (ROLES.contains(&role) && NAMING_TOOLS.contains(&tool))
}

/// Whether the program of a keyring may stand (or must stand) in an entry
/// of this role and tool: it may beside what the password helper did, and
/// must beside a keyring that was not used. One line of at most
/// [`MAX_KEYRING_CHARS`] characters.
fn keyring_fits(keyring: Option<&str>, role: &str, tool: &str) -> bool {
    let not_used = role == USER && KEYRING_ACTIONS.contains(&tool);
    match keyring {
        None => !not_used,
        Some(program) => {
            (not_used || (role == LOGIN && LOGIN_EVENTS.contains(&tool)))
                && (1..=MAX_KEYRING_CHARS).contains(&program.chars().count())
                && !program.chars().any(char::is_control)
        }
    }
}

/// Whether `tool` is a word a run in test mode notes of its test interface
/// (`crate::test_mode::WORDS`), beside the role of a test. A program built
/// without test mode has no such words: nothing can write them there.
#[cfg(feature = "test-mode")]
fn test_interface_word(role: &str, tool: &str) -> bool {
    role == crate::test_mode::ROLE && crate::test_mode::WORDS.contains(&tool)
}

/// The same in a program without test mode: there are no such words.
#[cfg(not(feature = "test-mode"))]
fn test_interface_word(_role: &str, _tool: &str) -> bool {
    false
}

/// The tools whose entry may name the ports of a port forward.
pub const FORWARD_TOOLS: [&str; 2] = ["add_forward", "remove_forward"];

/// Whether these ports may stand in an entry of this role and tool: none
/// at all, or those of a forward a client opened (both, each a port it may
/// be) or ended (the one here alone).
fn ports_fit(local_port: Option<u16>, remote_port: Option<u16>, role: &str, tool: &str) -> bool {
    if local_port.is_none() && remote_port.is_none() {
        return true;
    }
    let local_fits = local_port.is_none_or(|port| port >= mimir_proto::FORWARD_LOWEST_LOCAL_PORT);
    let remote_fits = match remote_port {
        Some(port) => port > 0 && tool == "add_forward",
        None => true,
    };
    ROLES.contains(&role) && FORWARD_TOOLS.contains(&tool) && local_fits && remote_fits
}

/// Whether this has the form of the id of an SSH profile: 32 characters
/// of 0-9 and a-f. Nothing else is taken for one, here or at the gate.
pub(crate) fn is_profile_id(text: &str) -> bool {
    text.len() == 32
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// The words in `allowed_by` that say how the user's yes to a question
/// came: by the key chord, by a press of the pointer on the button, or (not
/// built yet) by a touch of the hardware key
/// (`crate::access::AnswerWay::word`). They stand in the entry that says
/// what became of a call the user was asked about, and in the entries of
/// what the user confirmed in the window (lifting an isolation, simple
/// commands unasked): Mimir cannot tell a key a program made from one the
/// user pressed, so the log says at least which way it came.
pub const YES_WAYS: [&str; 3] = ["yes_key", "yes_click", "yes_hardware_key"];

/// What `allowed_by` may be: the word for a permission for a pane, the word
/// for the developer mode with its switch SSH, the word for a pane that
/// lets simple commands run unasked, the words for text or a key of level 3
/// that went in unasked at the shell's prompt or as pasted text
/// (`crate::access::SHELL_PROMPT`, `crate::access::BRACKETED_PASTE`), a set
/// of approvals with its rule (`set:<id>:<rule>`; `set:<id>` where the user
/// switched or changed it, `crate::sets`), a bar list the user changed
/// (`bar:<id>`, `crate::bar_sets`), a client the user made or changed
/// (`client:<id>`, `crate::client_keys`), the word for a pane in auto mode,
/// that for a yes to this very call from before it was made
/// (`crate::access::ANSWERED_BEFORE`), the pane that was taken over from (`from_pane:<n>`) and why it ended
/// (`crate::access::AUTO_ENDS`), the word for text or Enter that went to an
/// agent with what named that agent (`crate::access::TalkMark`), that for a pane that is open by
/// the user's one switch (`crate::access::BY_OPEN`), or the id of a rule.
fn is_allowed_by(by: &str) -> bool {
    matches!(
        by,
        "pane" | "developer_ssh" | "pane_simple" | "shell_prompt" | "bracketed_paste"
    ) || by == crate::access::PANE_AUTO
        || crate::access::read_talk_mark(by).is_some()
        || by == crate::access::BY_OPEN
        || by == crate::access::ANSWERED_BEFORE
        || crate::access::AUTO_ENDS.contains(&by)
        || YES_WAYS.contains(&by)
        || crate::access::names_from_pane(by)
        || is_profile_id(by)
        || crate::sets::read_allowed_by(by).is_some()
        || crate::bar_sets::read_named(by).is_some()
        || crate::presets::PresetId::read_named(by).is_some()
        || crate::client_keys::read_named(by).is_some()
}

/// What the address in a line may be: 1 to [`MAX_ADDRESS_BYTES`] bytes
/// without a control character, so that it stays on its line.
fn is_address(address: &str) -> bool {
    (1..=MAX_ADDRESS_BYTES).contains(&address.len())
        && address.chars().all(|character| !character.is_control())
}

/// The text of a JSON value if it has the form of a fixed word.
fn word(value: Value) -> Option<String> {
    match value {
        Value::String(word) if is_word(&word) => Some(word),
        _ => None,
    }
}

/// The form of the fixed words: 1 to [`MAX_WORD_BYTES`] characters of a-z, 0-9 and `_`.
fn is_word(text: &str) -> bool {
    (1..=MAX_WORD_BYTES).contains(&text.len())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

/// What the name of a client may be: 1 to 64 characters, none of them a
/// control character. That keeps out the line break and the escape.
fn is_client_name(name: &str) -> bool {
    // A character has at most four bytes: a longer text is not walked
    // through.
    (1..=MAX_CLIENT_CHARS * 4).contains(&name.len())
        && name.chars().count() <= MAX_CLIENT_CHARS
        && name.chars().all(|character| !character.is_control())
}

fn length_of(bytes: usize) -> u64 {
    u64::try_from(bytes).unwrap_or(u64::MAX)
}

/// The lines of what was read of a file, without their line breaks. What
/// stands behind the last line break is a line too: one that was cut off.
/// `bytes` is not empty.
fn lines(bytes: &[u8]) -> impl DoubleEndedIterator<Item = &[u8]> {
    bytes
        .strip_suffix(b"\n")
        .unwrap_or(bytes)
        .split(|byte| *byte == b'\n')
}

/// The end of a file of the log: all of it if it has at most `limit` bytes,
/// else the last `limit` bytes from the first line break in them on. `None`
/// if there is no such file.
fn read_end(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, AuditOpenError> {
    let Some(mut file) = open_existing(path, false)? else {
        return Ok(None);
    };
    let failed = |source| AuditOpenError::Io {
        path: path.to_owned(),
        source,
    };
    let size = file.metadata().map_err(failed)?.len();
    let start = size.saturating_sub(limit);
    file.seek(SeekFrom::Start(start)).map_err(failed)?;
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes).map_err(failed)?;
    if start > 0 {
        // What stands before the first line break began before the part
        // that was read: it is no line.
        let whole_from = bytes
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(bytes.len(), |at| at + 1);
        bytes.drain(..whole_from);
    }
    Ok(Some(bytes))
}

/// Opens a file of the log that is there, for reading and with `append`
/// for adding to it. `None` if nothing has the name.
///
/// Only a regular file of this user's is opened: not a link, not a
/// directory, nothing that could keep the reader waiting. The name is
/// looked at first and the open file is compared with what was seen, so a
/// link that takes the name in between is not followed either. A file that
/// is open to others is closed to them.
fn open_existing(path: &Path, append: bool) -> Result<Option<File>, AuditOpenError> {
    let failed = |source| AuditOpenError::Io {
        path: path.to_owned(),
        source,
    };
    let refused = |reason| AuditOpenError::Refused {
        path: path.to_owned(),
        reason,
    };
    for _ in 0..OPEN_ATTEMPTS {
        let named = match std::fs::symlink_metadata(path) {
            Ok(named) => named,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(failed(source)),
        };
        if !named.is_file() {
            return Err(refused("it is not a regular file"));
        }
        let file = match OpenOptions::new().read(true).append(append).open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(failed(source)),
        };
        let open = file.metadata().map_err(failed)?;
        if open.dev() != named.dev() || open.ino() != named.ino() {
            // Another file took the name between the look at it and the
            // opening: look again.
            continue;
        }
        if open.uid() != rustix::process::getuid().as_raw() {
            return Err(refused("the file belongs to another user"));
        }
        if open.mode() & 0o077 != 0 {
            file.set_permissions(Permissions::from_mode(0o600))
                .map_err(failed)?;
        }
        return Ok(Some(file));
    }
    Err(refused("it changed while it was being opened"))
}

/// Opens the current file for adding to it and makes it (mode 0600) if it
/// is not there. Only called with the lock on the directory.
fn open_for_appending(path: &Path, directory: &Path) -> Result<File, AuditOpenError> {
    for _ in 0..OPEN_ATTEMPTS {
        if let Some(file) = open_existing(path, true)? {
            return Ok(file);
        }
        // Fails if anything has the name by now, a link included: nothing
        // is followed and nothing is replaced.
        let made = OpenOptions::new()
            .read(true)
            .append(true)
            .create_new(true)
            .mode(0o600)
            .open(path);
        match made {
            Ok(file) => {
                sync_directory(directory);
                return Ok(file);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(source) => {
                return Err(AuditOpenError::Io {
                    path: path.to_owned(),
                    source,
                })
            }
        }
    }
    Err(AuditOpenError::Refused {
        path: path.to_owned(),
        reason: "it changed while it was being opened",
    })
}

/// Whether the open `file` is what `path` names right now.
fn has_name(file: &File, path: &Path) -> io::Result<bool> {
    let named = match std::fs::symlink_metadata(path) {
        Ok(named) => named,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let open = file.metadata()?;
    Ok(named.dev() == open.dev() && named.ino() == open.ino())
}

/// Whether anything has this name, a link that leads nowhere included.
fn is_there(path: &Path) -> Result<bool, AuditOpenError> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(source) => Err(AuditOpenError::Io {
            path: path.to_owned(),
            source,
        }),
    }
}

/// Removes a file of the log. A link goes itself, not what it points to; a
/// directory is an error and stays.
fn remove(path: &Path) -> Result<(), AuditOpenError> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(AuditOpenError::Io {
            path: path.to_owned(),
            source,
        }),
    }
}

/// Gives a file of the log the name of the next older one, which is free.
fn move_up(from: &Path, to: &Path) -> Result<(), AuditOpenError> {
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(AuditOpenError::Io {
            path: from.to_owned(),
            source,
        }),
    }
}

#[cfg(test)]
#[path = "audit_words_tests.rs"]
mod words_tests;
