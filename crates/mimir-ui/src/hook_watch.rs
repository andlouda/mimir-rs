//! Holds the program of the checking hook of this machine against what was
//! installed, for as long as the window is there ([`mimir_core::
//! hook_program`]; `docs/SPEC.md`, "Hooks prüfen (PreToolUse)", "Das
//! Programm des Hooks").
//!
//! A `mimir-hook` that was replaced by one that lets everything through
//! sends Mimir nothing it could notice, and nobody has to open the page
//! "Hooks": so the window asks by itself, off its own thread.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use mimir_core::audit::{AuditEntry, AuditOutcome, USER};
use mimir_core::claude_hooks;
use mimir_core::hook_program::{Checks, HookProgram, Record, Tracked, LOGGED_PUT_BACK};
use rust_i18n::t;

use crate::hooks_page::HooksSetup;

/// How often the window asks: a look at the times of one file.
pub const EVERY: Duration = Duration::from_secs(5);

/// The watch of one run, and what was said last.
#[derive(Debug)]
pub struct HookWatch {
    program: Mutex<Tracked>,
    said: Mutex<Option<HookProgram>>,
}

/// What a look found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Look {
    pub program: HookProgram,
    /// The window has to say it: the hook is set up here and does not check
    /// any more, and that was not said yet.
    pub tell: bool,
    /// Between two looks it was another file or was written anew, and is as
    /// installed again: nobody compared what ran meanwhile.
    pub put_back: bool,
}

impl HookWatch {
    /// `record`: what the installation says of this program, read once at
    /// the start of Mimir (`mimir_core::installed::recorded`).
    pub fn new(program: PathBuf, record: Record) -> Self {
        Self {
            program: Mutex::new(Tracked::new(program, record)),
            said: Mutex::new(None),
        }
    }

    /// Looks, and writes into the audit log what the program has become
    /// where the checking hook is set up on this machine. May read the
    /// whole program and wait for the log: never on the window's thread.
    ///
    /// A program that is as installed from the start is no news. One that
    /// changed is said once, and once more when it is itself again.
    pub fn look(&self, setup: &HooksSetup) -> Look {
        let looked = held(&self.program).look();
        let program = looked.program;
        if looked.put_back && checking_set_up(setup) {
            log(setup, LOGGED_PUT_BACK);
        }
        let mut said = held(&self.said);
        let before = *said;
        let quiet = Look {
            program,
            tell: false,
            put_back: looked.put_back,
        };
        if before == Some(program) {
            return quiet;
        }
        let fine = program.checks() != Checks::No;
        if fine && before.is_none_or(|before| before.checks() != Checks::No) {
            *said = Some(program);
            return quiet;
        }
        // Not set up yet: said once it is.
        if !fine && !checking_set_up(setup) {
            return quiet;
        }
        *said = Some(program);
        drop(said);
        if let Some(tool) = program.logged() {
            log(setup, tool);
        }
        Look {
            tell: !fine,
            ..quiet
        }
    }
}

fn held<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Writes one entry. The page says what it says whether the log takes it or
/// not; one it does not take is counted.
fn log(setup: &HooksSetup, tool: &'static str) {
    if let Some(audit) = &setup.audit {
        audit.record_or_count(&entry(tool));
    }
}

/// Whether Mimir's checking hook is set up in either of the two files of
/// this machine, read now.
fn checking_set_up(setup: &HooksSetup) -> bool {
    let Some(program) = &setup.hook_program else {
        return false;
    };
    let command = claude_hooks::check_command(program);
    [&setup.mimir_file, &setup.user_file]
        .into_iter()
        .flatten()
        .any(|file| {
            // With a bar list behind it as well: it is this program that
            // checks.
            let hooks = claude_hooks::load(file).hooks;
            claude_hooks::is_checking_on_with_any_bar(&hooks, &command)
        })
}

fn entry(tool: &'static str) -> AuditEntry {
    AuditEntry {
        time: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
            }),
        role: USER,
        client: mimir_core::access::WINDOW.to_owned(),
        tool,
        level: None,
        pane: None,
        profile: None,
        key: None,
        ssh_key: None,
        size: None,
        address: None,
        allowed_by: None,
        named: false,
        outcome: AuditOutcome::Done,
        local_port: None,
        remote_port: None,
    }
}

/// What the page and the notice say of the program, with its path.
pub fn text(program: HookProgram, path: &str) -> String {
    match program {
        HookProgram::AsInstalled => t!("hooks.installed_program_as_installed"),
        HookProgram::Changed => t!("hooks.installed_program_changed", path = path),
        HookProgram::NotRecorded => t!("hooks.installed_program_not_recorded", path = path),
        HookProgram::Missing => t!("hooks.installed_program_missing", path = path),
        HookProgram::Unreadable => t!("hooks.installed_program_unreadable", path = path),
        HookProgram::RecordUnreadable => {
            t!("hooks.installed_program_record_unreadable", path = path)
        }
        HookProgram::NotComparableYet => {
            t!("hooks.installed_program_not_comparable_yet", path = path)
        }
    }
    .into_owned()
}
