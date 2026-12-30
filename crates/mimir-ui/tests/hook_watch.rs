//! The window holds the program of the checking hook against what was
//! installed (finding J5 of the review of the judge, 24 December 2026;
//! `docs/SPEC.md`, "Das Programm des Hooks").

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use mimir_core::audit::{
    AuditLog, AuditSink, BAR_ACTIONS, CHECK_ACTIONS, HOOK_PROGRAM_EVENTS, SEAL_ACTIONS,
};
use mimir_core::claude_hooks;
use mimir_core::hook_program::HookProgram;
use mimir_core::installed::{self, WhereToLook};
use mimir_ui::ai_page::LogRow;
use mimir_ui::hook_watch::{HookWatch, Look};
use mimir_ui::hooks_page::HooksSetup;

/// The SHA-256 of `abc`.
const SUM_OF_ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

struct Home {
    dir: tempfile::TempDir,
    log: Arc<AuditLog>,
}

impl Home {
    /// An installation of `mimir` and `mimir-hook`, both with the content
    /// `abc`, and the checking hook set up in the user's file.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let log = Arc::new(AuditLog::open(&dir.path().join("log")).unwrap());
        let home = Self { dir, log };
        for program in [home.mimir(), home.hook()] {
            fs::write(program, "abc").unwrap();
        }
        fs::create_dir(home.record()).unwrap();
        home.write_record(&[home.mimir(), home.hook()]);
        home
    }

    fn mimir(&self) -> PathBuf {
        self.dir.path().join("mimir")
    }

    fn hook(&self) -> PathBuf {
        self.dir.path().join("mimir-hook")
    }

    fn record(&self) -> PathBuf {
        self.dir.path().join(installed::DIRECTORY)
    }

    fn write_record(&self, files: &[PathBuf]) {
        let files: Vec<serde_json::Value> = files
            .iter()
            .map(|path| serde_json::json!({"path": path, "sha256": SUM_OF_ABC, "mode": "0755"}))
            .collect();
        let record = serde_json::json!({
            "version": 1,
            "commit": "0123456789abcdef0123456789abcdef01234567",
            "installed_at": 1_766_448_000,
            "files": files,
        });
        fs::write(self.record().join(installed::MANIFEST), record.to_string()).unwrap();
    }

    fn set_up_checking(&self) {
        let command = claude_hooks::check_command(&self.hook());
        let hooks = claude_hooks::add_checking(&serde_json::Value::Null, &command).unwrap();
        let text = serde_json::json!({ "hooks": hooks }).to_string();
        fs::write(self.dir.path().join("settings.json"), text).unwrap();
    }

    fn setup(&self) -> HooksSetup {
        HooksSetup {
            user_file: Some(self.dir.path().join("settings.json")),
            hook_program: Some(self.hook()),
            audit: Some(self.log.clone() as Arc<dyn AuditSink>),
            ..HooksSetup::default()
        }
    }

    /// A start of Mimir from this installation.
    fn start(&self) -> HookWatch {
        let place = WhereToLook {
            directory: self.record(),
            targets: vec![self.mimir(), self.hook()],
            program: Some(self.mimir()),
            image: self.mimir(),
        };
        HookWatch::new(self.hook(), installed::recorded(&place, &self.hook()))
    }

    fn logged(&self) -> Vec<String> {
        let entries = self.log.recent(100).unwrap().entries;
        entries.into_iter().map(|entry| entry.tool).collect()
    }
}

fn told(program: HookProgram, tell: bool) -> Look {
    Look {
        program,
        tell,
        put_back: false,
    }
}

/// A hook program that is replaced while Mimir runs is noticed without
/// anybody opening a page, said once and logged once, and once more when it
/// is itself again. The record is read at the start alone: rewriting it
/// together with the program afterwards hides nothing.
///
/// Fails if the look keeps an old answer for a file that changed, if the
/// record is read again, or if `HookWatch::look` says the same thing
/// twice or not at all.
#[test]
fn a_replaced_hook_program_is_said_once_and_in_the_log() {
    let home = Home::new();
    home.set_up_checking();
    let watch = home.start();
    assert_eq!(
        watch.look(&home.setup()),
        told(HookProgram::AsInstalled, false)
    );
    assert!(home.logged().is_empty(), "as installed is no news");

    fs::write(home.hook(), "#!/bin/sh\necho none\n").unwrap();
    home.write_record(&[home.mimir()]);
    assert_eq!(watch.look(&home.setup()), told(HookProgram::Changed, true));
    assert_eq!(watch.look(&home.setup()), told(HookProgram::Changed, false));
    assert_eq!(home.logged(), ["hook_program_changed"]);

    fs::write(home.hook(), "abc").unwrap();
    assert_eq!(
        watch.look(&home.setup()),
        told(HookProgram::AsInstalled, false)
    );
    fs::remove_file(home.hook()).unwrap();
    assert_eq!(watch.look(&home.setup()), told(HookProgram::Missing, true));
    let mut logged = home.logged();
    logged.sort();
    assert_eq!(
        logged,
        [
            "hook_program_as_installed",
            "hook_program_changed",
            "hook_program_missing",
        ]
    );
}

/// Where the checking hook is not set up a changed program is no news yet;
/// once it is set up it is. And a record that was cut or damaged before the
/// start does not turn "changed" into "nobody can compare", while a build
/// without any record raises no alarm.
///
/// A record without the line of the hook is none an installation writes.
///
/// Fails if `installed::recorded` takes a damaged record for none, or if
/// `HookWatch::look` forgets a finding it did not say.
#[test]
fn a_finding_waits_for_the_hook_and_a_cut_record_hides_nothing() {
    let home = Home::new();
    fs::write(home.hook(), "abd").unwrap();
    let watch = home.start();
    assert_eq!(watch.look(&home.setup()), told(HookProgram::Changed, false));
    assert!(home.logged().is_empty());
    home.set_up_checking();
    assert_eq!(watch.look(&home.setup()), told(HookProgram::Changed, true));

    let file = home.record().join(installed::MANIFEST);
    for cut in ["", "{", "{\"version\": 1}"] {
        fs::write(&file, cut).unwrap();
        assert_eq!(
            home.start().look(&home.setup()).program,
            HookProgram::RecordUnreadable,
            "{cut:?}"
        );
    }
    home.write_record(&[home.mimir()]);
    assert_eq!(
        home.start().look(&home.setup()).program,
        HookProgram::RecordUnreadable
    );
    // No installation at all: a build from its own directory.
    fs::remove_file(&file).unwrap();
    assert_eq!(
        home.start().look(&home.setup()),
        told(HookProgram::NotRecorded, false)
    );
}

fn row_of_the_user() -> LogRow {
    LogRow {
        time: 1,
        role: mimir_core::audit::USER.to_owned(),
        client: mimir_core::access::WINDOW.to_owned(),
        tool: String::new(),
        level: None,
        pane: None,
        profile: None,
        key: None,
        size: None,
        address: None,
        allowed_by: None,
        named: false,
        host_key: None,
        way: None,
        void: None,
        keyring: None,
        count: None,
        outcome: mimir_ui::ai_page::LogOutcome::Done,
        local_port: None,
        remote_port: None,
    }
}

/// Every word of these entries has a sentence on the page "Log": a word that
/// was added to the list and not to the page is shown as it is stored.
#[test]
fn what_is_logged_about_checking_and_seals_is_said_in_words() {
    use mimir_ui::audit_page::tool_text;
    let words = CHECK_ACTIONS.iter().chain(&SEAL_ACTIONS);
    for word in words.chain(&HOOK_PROGRAM_EVENTS).chain(&BAR_ACTIONS) {
        let row = LogRow {
            tool: (*word).to_owned(),
            ..row_of_the_user()
        };
        assert_ne!(tool_text(&row), *word);
    }
}

/// A program that was exchanged and put back between two looks ran as
/// something nobody compared: one line in the log, and the page says it.
#[test]
fn a_program_that_was_put_back_is_logged_once() {
    let home = Home::new();
    home.set_up_checking();
    let watch = home.start();
    let first = watch.look(&home.setup());
    assert_eq!(first, told(HookProgram::AsInstalled, false));
    // Another file with the content of before.
    let other = home.dir.path().join("other");
    fs::write(&other, "abc").unwrap();
    fs::rename(&other, home.hook()).unwrap();
    let look = watch.look(&home.setup());
    assert!(look.put_back && !look.tell);
    assert!(!watch.look(&home.setup()).put_back);
    assert_eq!(home.logged(), ["hook_program_put_back"]);
}
