//! The page "Hooks": the hooks of Claude Code in Mimir's own settings file
//! and in the user's, shown whole, Mimir's recommended set in one step,
//! and nothing written without a click.
//!
//! Every file lives in a home directory of the test's own; nothing here
//! looks at the real one. Things are found by the names the page gives
//! them. The tests run in English.

use std::cell::RefCell;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    px, size, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualContext, VisualTestContext,
};
use mimir_core::audit::{AuditLog, AuditSink};
use mimir_core::claude_hooks::{
    self, add_recommended, backup_path, FileState, SaveError, Which, RECOMMENDED_EVENTS,
};
use mimir_ui::hooks_page::{
    self, HooksPage, HooksPageEvent, HooksSetup, Outcome, DOCS, MISSING_MARK, ON_MARK,
};
use serde_json::{json, Value};

type Events = Rc<RefCell<Vec<HooksPageEvent>>>;

/// A home directory of the test's own, with Mimir's hook in it and an
/// audit log.
struct Home {
    dir: tempfile::TempDir,
    log: Arc<AuditLog>,
}

impl Home {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let log = Arc::new(AuditLog::open(&dir.path().join("state").join("audit")).unwrap());
        let home = Self { dir, log };
        let program = home.program();
        fs::create_dir_all(program.parent().unwrap()).unwrap();
        fs::write(&program, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        home
    }

    fn user_file(&self) -> PathBuf {
        claude_hooks::user_settings_path(self.dir.path())
    }

    fn mimir_file(&self) -> PathBuf {
        claude_hooks::mimir_settings_path(&self.dir.path().join("data"))
    }

    fn program(&self) -> PathBuf {
        self.dir.path().join("bin").join("mimir-hook")
    }

    fn command(&self) -> String {
        claude_hooks::hook_command(&self.program())
    }

    fn setup(&self) -> HooksSetup {
        let audit: Arc<dyn AuditSink> = self.log.clone();
        HooksSetup {
            mimir_file: Some(self.mimir_file()),
            user_file: Some(self.user_file()),
            hook_program: Some(self.program()),
            audit: Some(audit),
        }
    }

    /// The words of the entries of the log, oldest first.
    fn logged(&self) -> Vec<String> {
        self.log
            .recent(100)
            .unwrap()
            .entries
            .into_iter()
            .map(|entry| entry.tool)
            .collect()
    }
}

fn put(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn parsed(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// A window with nothing but the page in it, high enough for both files.
fn open(
    cx: &mut TestAppContext,
    setup: HooksSetup,
) -> (Entity<HooksPage>, &mut VisualTestContext, Events) {
    cx.update(hooks_page::init);
    let (page, cx) = cx.add_window_view(|_window, cx| HooksPage::new(setup, cx));
    cx.simulate_resize(size(px(1920.), px(4000.)));
    let events = Events::default();
    cx.update(|_, cx| {
        let events = events.clone();
        cx.subscribe(&page, move |_, event: &HooksPageEvent, _| {
            events.borrow_mut().push(event.clone())
        })
        .detach();
    });
    cx.run_until_parked();
    (page, cx, events)
}

fn bounds_if_any(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    // `debug_bounds` wants a name that lives as long as the program.
    let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(selector)
}

fn shown(cx: &mut VisualTestContext, selector: &str) -> bool {
    bounds_if_any(cx, selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let middle = bounds_if_any(cx, selector)
        .unwrap_or_else(|| panic!("the page shows no {selector}"))
        .center();
    cx.simulate_click(middle, Modifiers::none());
}

fn outcome(page: &Entity<HooksPage>, cx: &mut VisualTestContext, which: Which) -> Option<Outcome> {
    page.read_with(cx, |page, _| {
        page.file(which).and_then(|file| file.outcome.clone())
    })
}

#[gpui::test]
fn the_page_lists_every_hook_of_a_file_also_those_that_are_not_mimirs(cx: &mut TestAppContext) {
    let home = Home::new();
    put(
        &home.user_file(),
        r#"{"model": "opus", "hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [
            {"type": "command", "command": "/usr/local/bin/guard", "timeout": 10, "colour": "blue"}
        ]}]}}"#,
    );

    let (page, cx, events) = open(cx, home.setup());

    let rows = page.read_with(cx, |page, _| page.rows(Which::User));
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].event, "PreToolUse");
    assert_eq!(rows[0].matcher.as_deref(), Some("Bash"));
    assert_eq!(rows[0].kind.as_deref(), Some("command"));
    assert_eq!(rows[0].target.as_deref(), Some("/usr/local/bin/guard"));
    assert_eq!(rows[0].timeout.as_deref(), Some("10"));
    // A field Mimir does not know is kept and shown, and marked.
    assert_eq!(rows[0].other, r#"{"colour":"blue"}"#);
    assert!(shown(cx, "hooks-user-row-0"));
    assert!(shown(cx, "hooks-user-finding-0"));
    assert!(shown(cx, "hooks-user-edit-0") && shown(cx, "hooks-user-delete-0"));

    // Mimir's file first, and it is not there yet: no hooks.
    let mimir = bounds_if_any(cx, "hooks-mimir-section").expect("Mimir's file");
    let user = bounds_if_any(cx, "hooks-user-section").expect("the user's file");
    assert!(mimir.bottom() <= user.top());
    let state = page.read_with(cx, |page, _| {
        page.file(Which::Mimir)
            .map(|file| file.loaded.state.clone())
    });
    assert_eq!(state, Some(FileState::Missing));
    assert!(shown(cx, "hooks-mimir-none"));
    assert!(shown(cx, "hooks-program"));

    // Reading writes nothing.
    assert!(!home.mimir_file().exists());
    assert!(home.logged().is_empty());
    assert!(events.borrow().is_empty());
}

#[gpui::test]
fn every_recommended_event_says_whether_mimirs_hook_is_on_there(cx: &mut TestAppContext) {
    let home = Home::new();
    let command = home.command();
    let hooks = json!({
        "Stop": [{"hooks": [{"type": "command", "command": command, "timeout": 5}]}],
        // Only for one tool: not on for the event.
        "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": command}]}]
    });
    put(&home.user_file(), &json!({ "hooks": hooks }).to_string());

    let (page, cx, _events) = open(cx, home.setup());

    let status = page.read_with(cx, |page, _| page.status(Which::User));
    assert_eq!(status.len(), RECOMMENDED_EVENTS.len());
    for (event, on) in status {
        assert_eq!(on, event == "Stop", "{event}");
    }
    for event in RECOMMENDED_EVENTS {
        assert!(shown(cx, &format!("hooks-user-on-{event}")), "{event}");
    }
    // On and missing have marks of their own, not only a colour.
    assert_ne!(ON_MARK, MISSING_MARK);
    assert!(shown(cx, "hooks-user-set-up"));
    assert!(shown(cx, "hooks-user-summary"));
}

#[gpui::test]
fn set_up_writes_exactly_the_recommended_set_with_a_backup_and_one_entry(cx: &mut TestAppContext) {
    let home = Home::new();
    let original = "{\n  \"model\": \"opus\"\n}\n";
    put(&home.user_file(), original);
    let (page, cx, _events) = open(cx, home.setup());

    click(cx, "hooks-user-set-up");

    let expected = add_recommended(&Value::Null, &home.command()).unwrap();
    assert_eq!(
        parsed(&home.user_file()),
        json!({"model": "opus", "hooks": expected})
    );
    let backup = backup_path(&home.user_file());
    assert_eq!(fs::read_to_string(&backup).unwrap(), original);
    assert_eq!(mode(&backup), 0o600);
    assert_eq!(home.logged(), ["hooks_user_recommended_on"]);

    // The page shows what is on the disk now, and says what it did.
    let status = page.read_with(cx, |page, _| page.status(Which::User));
    assert!(status.iter().all(|(_, on)| *on), "{status:?}");
    assert_eq!(
        outcome(&page, cx, Which::User),
        Some(Outcome::Saved {
            backup: Some(backup)
        })
    );
    assert!(shown(cx, "hooks-user-note"));
    // The other file is not touched.
    assert!(!home.mimir_file().exists());

    // Once more is no change: nothing written, nothing logged.
    page.update(cx, |page, cx| page.set_up_recommended(Which::User, cx));
    assert_eq!(outcome(&page, cx, Which::User), Some(Outcome::Unchanged));
    assert_eq!(home.logged().len(), 1);
}

#[gpui::test]
fn set_up_makes_mimirs_own_file_for_its_owner_alone(cx: &mut TestAppContext) {
    let home = Home::new();
    let (page, cx, _events) = open(cx, home.setup());

    click(cx, "hooks-mimir-set-up");

    let file = home.mimir_file();
    let expected = add_recommended(&Value::Null, &home.command()).unwrap();
    assert_eq!(parsed(&file), json!({ "hooks": expected }));
    assert_eq!(mode(&file), 0o600);
    assert_eq!(mode(file.parent().unwrap()), 0o700);
    assert!(!backup_path(&file).exists(), "there was nothing before");
    assert_eq!(home.logged(), ["hooks_mimir_recommended_on"]);
    assert_eq!(
        outcome(&page, cx, Which::Mimir),
        Some(Outcome::Saved { backup: None })
    );
    // The user's file is not touched.
    assert!(!home.user_file().exists());
}

#[gpui::test]
fn remove_takes_exactly_the_recommended_hooks_and_leaves_another(cx: &mut TestAppContext) {
    let home = Home::new();
    let other = json!({"type": "command", "command": "/usr/local/bin/keep"});
    let hooks = add_recommended(
        &json!({"Stop": [{"hooks": [other.clone()]}]}),
        &home.command(),
    )
    .unwrap();
    put(
        &home.user_file(),
        &serde_json::to_string_pretty(&json!({ "hooks": hooks })).unwrap(),
    );
    let (_page, cx, _events) = open(cx, home.setup());

    click(cx, "hooks-user-remove");

    assert_eq!(
        parsed(&home.user_file()),
        json!({"hooks": {"Stop": [{"hooks": [other]}]}})
    );
    assert_eq!(home.logged(), ["hooks_user_recommended_off"]);
}

#[gpui::test]
fn an_invalid_file_is_shown_and_never_written(cx: &mut TestAppContext) {
    let home = Home::new();
    put(&home.user_file(), "{ not json");
    let (page, cx, _events) = open(cx, home.setup());

    assert!(shown(cx, "hooks-user-state"));
    assert!(shown(cx, "hooks-user-read-only"));
    assert!(!shown(cx, "hooks-user-set-up"));
    assert!(!shown(cx, "hooks-user-add"));
    let state = page.read_with(cx, |page, _| {
        page.file(Which::User).map(|file| file.loaded.state.clone())
    });
    assert!(matches!(state, Some(FileState::Invalid(_))), "{state:?}");

    // Asked all the same, the page refuses.
    page.update(cx, |page, cx| page.set_up_recommended(Which::User, cx));

    assert_eq!(fs::read_to_string(home.user_file()).unwrap(), "{ not json");
    assert!(home.logged().is_empty());
    assert!(matches!(
        outcome(&page, cx, Which::User),
        Some(Outcome::Save(SaveError::FileInvalid(_)))
    ));
    assert!(shown(cx, "hooks-user-note"));
}

#[gpui::test]
fn a_linked_file_is_shown_and_never_written(cx: &mut TestAppContext) {
    let home = Home::new();
    let real = home.dir.path().join("dotfiles").join("settings.json");
    put(&real, "{}");
    fs::create_dir_all(home.user_file().parent().unwrap()).unwrap();
    symlink(&real, home.user_file()).unwrap();
    let (page, cx, _events) = open(cx, home.setup());

    assert!(shown(cx, "hooks-user-read-only"));
    assert!(!shown(cx, "hooks-user-set-up"));

    page.update(cx, |page, cx| page.set_up_recommended(Which::User, cx));

    assert_eq!(fs::read_to_string(&real).unwrap(), "{}");
    assert!(fs::symlink_metadata(home.user_file())
        .unwrap()
        .file_type()
        .is_symlink());
    assert!(home.logged().is_empty());
    assert!(matches!(
        outcome(&page, cx, Which::User),
        Some(Outcome::Save(SaveError::ReadOnly(_)))
    ));
}

#[gpui::test]
fn editing_a_row_and_saving_changes_only_that_row(cx: &mut TestAppContext) {
    let home = Home::new();
    let original = r#"{
  "model": "opus",
  "hooks": {
    "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "/usr/local/bin/guard"}]}],
    "Stop": [{"hooks": [{"type": "command", "command": "/usr/local/bin/old", "timeout": 3}]}]
  },
  "env": {"A": "1"}
}
"#;
    put(&home.user_file(), original);
    let (page, cx, _events) = open(cx, home.setup());
    // The events stand in the order of their names: the stop is the
    // second row.
    let rows = page.read_with(cx, |page, _| page.rows(Which::User));
    assert_eq!(rows[1].event, "Stop");

    click(cx, "hooks-user-edit-1");
    assert!(shown(cx, "hooks-form"));
    let [_matcher, target, timeout] = page.read_with(cx, |page, _| page.fields());
    assert_eq!(
        target.read_with(cx, |field, _| field.text().to_owned()),
        "/usr/local/bin/old"
    );
    assert_eq!(
        timeout.read_with(cx, |field, _| field.text().to_owned()),
        "3"
    );
    target.update(cx, |field, cx| field.set_text("/usr/local/bin/new", cx));
    timeout.update(cx, |field, cx| field.set_text("4", cx));
    click(cx, "hooks-form-apply");

    // A draft: nothing is written before the user saves.
    assert!(!shown(cx, "hooks-form"));
    assert!(shown(cx, "hooks-user-unsaved"));
    assert_eq!(fs::read_to_string(home.user_file()).unwrap(), original);
    assert!(home.logged().is_empty());

    click(cx, "hooks-user-save");

    let written = parsed(&home.user_file());
    assert_eq!(
        written["hooks"]["Stop"],
        json!([{"hooks": [{"type": "command", "command": "/usr/local/bin/new", "timeout": 4}]}])
    );
    assert_eq!(
        written["hooks"]["PreToolUse"],
        json!([{"matcher": "Bash", "hooks": [{"type": "command", "command": "/usr/local/bin/guard"}]}])
    );
    assert_eq!(written["model"], json!("opus"));
    assert_eq!(written["env"], json!({"A": "1"}));
    // What stood before the hooks is as it was, byte for byte.
    let text = fs::read_to_string(home.user_file()).unwrap();
    assert!(
        text.starts_with("{\n  \"model\": \"opus\",\n  \"hooks\": "),
        "{text}"
    );
    assert!(
        text.ends_with(",\n  \"env\": {\"A\": \"1\"}\n}\n"),
        "{text}"
    );
    assert_eq!(home.logged(), ["hooks_user_written"]);
    assert!(!shown(cx, "hooks-user-unsaved"));
}

#[gpui::test]
fn a_new_hook_is_added_through_the_form_and_written_on_save(cx: &mut TestAppContext) {
    let home = Home::new();
    let (page, cx, _events) = open(cx, home.setup());

    click(cx, "hooks-mimir-add");
    assert!(shown(cx, "hooks-form"));
    let [_matcher, target, _timeout] = page.read_with(cx, |page, _| page.fields());
    target.update(cx, |field, cx| field.set_text("/usr/local/bin/notify", cx));

    // Without an event the form says so and keeps what was typed.
    click(cx, "hooks-form-apply");
    assert!(shown(cx, "hooks-form-error"));
    assert_eq!(
        page.read_with(cx, |page, _| page.form_error()),
        Some(claude_hooks::EditError::EventEmpty)
    );

    click(cx, "hooks-form-event-Notification");
    click(cx, "hooks-form-apply");
    assert!(!home.mimir_file().exists(), "not before the user saves");
    click(cx, "hooks-mimir-save");

    assert_eq!(
        parsed(&home.mimir_file()),
        json!({"hooks": {"Notification": [{"hooks": [
            {"type": "command", "command": "/usr/local/bin/notify"}
        ]}]}})
    );
    assert_eq!(home.logged(), ["hooks_mimir_written"]);
}

#[gpui::test]
fn a_draft_is_saved_or_discarded_before_the_recommended_hooks_change(cx: &mut TestAppContext) {
    let home = Home::new();
    let original = r#"{"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "/x"}]}]}}"#;
    put(&home.user_file(), original);
    let (page, cx, _events) = open(cx, home.setup());

    click(cx, "hooks-user-delete-0");
    assert!(shown(cx, "hooks-user-unsaved"));
    click(cx, "hooks-user-set-up");

    assert_eq!(outcome(&page, cx, Which::User), Some(Outcome::SaveFirst));
    assert_eq!(fs::read_to_string(home.user_file()).unwrap(), original);
    assert!(home.logged().is_empty());

    click(cx, "hooks-user-discard");
    assert!(!shown(cx, "hooks-user-unsaved"));
    assert_eq!(
        page.read_with(cx, |page, _| page.rows(Which::User).len()),
        1
    );
}

#[gpui::test]
fn without_an_audit_log_nothing_is_written(cx: &mut TestAppContext) {
    let home = Home::new();
    let setup = HooksSetup {
        audit: None,
        ..home.setup()
    };
    let (page, cx, _events) = open(cx, setup);

    click(cx, "hooks-mimir-set-up");

    assert!(!home.mimir_file().exists());
    assert_eq!(outcome(&page, cx, Which::Mimir), Some(Outcome::NoAudit));
    assert!(shown(cx, "hooks-mimir-note"));
}

#[gpui::test]
fn a_file_that_changed_since_the_page_read_it_is_not_written(cx: &mut TestAppContext) {
    let home = Home::new();
    put(&home.user_file(), "{}");
    let (page, cx, _events) = open(cx, home.setup());
    put(&home.user_file(), "{\"model\": \"sonnet\"}");

    click(cx, "hooks-user-set-up");

    assert_eq!(
        fs::read_to_string(home.user_file()).unwrap(),
        "{\"model\": \"sonnet\"}"
    );
    assert!(home.logged().is_empty());
    assert_eq!(
        outcome(&page, cx, Which::User),
        Some(Outcome::Save(SaveError::Changed))
    );

    // Read again, it can be written.
    click(cx, "hooks-again");
    click(cx, "hooks-user-set-up");
    assert_eq!(parsed(&home.user_file())["model"], json!("sonnet"));
    assert_eq!(home.logged(), ["hooks_user_recommended_on"]);
}

#[gpui::test]
fn the_command_for_mimirs_own_file_is_copied(cx: &mut TestAppContext) {
    let home = Home::new();
    let (_page, cx, _events) = open(cx, home.setup());

    assert!(shown(cx, "hooks-mimir-command"));
    click(cx, "hooks-mimir-copy");

    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(
        copied,
        Some(claude_hooks::settings_command(&home.mimir_file()))
    );
}

#[gpui::test]
fn the_notes_link_to_the_documentation_and_escape_leaves(cx: &mut TestAppContext) {
    let home = Home::new();
    let (page, cx, events) = open(cx, home.setup());
    for (_, url) in DOCS {
        assert!(url.starts_with("https://code.claude.com/docs/en/"), "{url}");
    }

    // In a wide window the notes stand in the rail beside the content.
    assert!(shown(cx, "hooks-rail"));
    click(cx, "hooks-doc-0-hooks");
    assert_eq!(
        *events.borrow(),
        [HooksPageEvent::LinkChosen(
            "https://code.claude.com/docs/en/hooks".to_owned()
        )]
    );

    cx.focus(&page);
    cx.simulate_keystrokes("escape");
    assert_eq!(events.borrow().last(), Some(&HooksPageEvent::Closed));
    click(cx, "hooks-back");
    assert_eq!(events.borrow().len(), 3);
}
