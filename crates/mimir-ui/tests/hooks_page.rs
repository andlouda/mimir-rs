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
    px, rgb, size, Bounds, Entity, Hsla, Modifiers, Pixels, TestAppContext, VisualContext,
    VisualTestContext,
};
use mimir_core::audit::{AuditLog, AuditSink};
use mimir_core::claude_hooks::{
    self, add_recommended, backup_path, FileState, SaveError, Which, KNOWN_EVENTS,
    RECOMMENDED_EVENTS,
};
use mimir_proto::{
    HookSenderKind, HostFileAfter, HostHookEntry, HostHooks, HostHooksChange, HostHooksForward,
    HostHooksPlan, HostHooksProblem, HostSettingsFile,
};
use mimir_ui::hooks_page::{
    self, file_after_text, forward_text, host_state_text, host_tag_text, plan_socket_text,
    problem_text, sender_text, HooksPage, HooksPageEvent, HooksSetup, HooksTag, HostOutcome,
    HostView, Outcome, DOCS, MISSING_MARK, ON_MARK,
};
use mimir_ui::theme::TEXT;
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
            compared: None,
            put_back: false,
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

/// The hooks with Mimir's recording entries at the default level, as the
/// recommended setup writes them since the record of the agents
/// ("Aufzeichnung der Agenten").
fn recorded(home: &Home, hooks: Value) -> Value {
    claude_hooks::add_recording(&hooks, &home.program(), mimir_proto::RecordLevel::default())
        .unwrap()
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

    // The record of the agents comes along at its default level
    // ("Aufzeichnung der Agenten", 21 December 2026).
    let expected = recorded(
        &home,
        add_recommended(&Value::Null, &home.command()).unwrap(),
    );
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
    let expected = recorded(
        &home,
        add_recommended(&Value::Null, &home.command()).unwrap(),
    );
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

/// Whether the thing with this name has the frame of the keyboard: a frame
/// in the colour of text, painted where the thing is. (The window sets a
/// frame on whole device pixels, so the place may differ by a part of a
/// pixel.)
fn outlined(cx: &mut VisualTestContext, selector: &str) -> bool {
    let place =
        bounds_if_any(cx, selector).unwrap_or_else(|| panic!("the page shows no {selector}"));
    let left = f32::from(place.left());
    let top = f32::from(place.top());
    let colour: Hsla = rgb(TEXT).into();
    cx.update(|window, _| {
        let scale = window.scale_factor();
        window.painted_quads().iter().any(|quad| {
            quad.border_color == colour
                && quad.border_widths.top.0 > 0.
                && (quad.bounds.origin.x.0 / scale - left).abs() < 1.
                && (quad.bounds.origin.y.0 / scale - top).abs() < 1.
        })
    })
}

/// Those of these controls that wear the frame of the keyboard. A field
/// draws its own border in the colour of text when it has the keyboard
/// (`TextField`); for a field it is asked whether it has it.
fn ringed(cx: &mut VisualTestContext, controls: &[String]) -> Vec<String> {
    controls
        .iter()
        .filter(|control| match field_index(control) {
            Some(index) => field_focused(cx, index),
            None => outlined(cx, control),
        })
        .cloned()
        .collect()
}

/// Which of the page's three fields a control is, if it is one.
fn field_index(control: &str) -> Option<usize> {
    [
        "hooks-field-matcher",
        "hooks-field-target",
        "hooks-field-timeout",
    ]
    .iter()
    .position(|field| *field == control)
}

/// Whether the field of the page at `index` has the keyboard.
fn field_focused(cx: &mut VisualTestContext, index: usize) -> bool {
    let Some(page) = cx.update(|window, _| window.root::<HooksPage>().flatten()) else {
        return false;
    };
    let field = page.read_with(cx, |page, _| page.fields()[index].clone());
    cx.update(|window, cx| gpui::Focusable::focus_handle(field.read(cx), cx).is_focused(window))
}

/// The links of the notes, in the order they stand.
const DOC_LINKS: [&str; 13] = [
    "hooks-doc-0-hooks",
    "hooks-doc-0-sessions",
    "hooks-doc-1-hooks",
    "hooks-doc-2-hooks",
    "hooks-doc-3-hooks",
    "hooks-doc-4-settings",
    "hooks-doc-5-settings",
    "hooks-doc-7-cli-reference",
    "hooks-doc-7-settings",
    "hooks-doc-8-env-vars",
    "hooks-doc-8-cross-session-messaging",
    "hooks-doc-9-permissions",
    "hooks-doc-9-sandboxing",
];

/// A user's file with two hooks: the guard before a tool is the first row,
/// the stop the second.
const TWO_HOOKS: &str = r#"{"hooks": {
    "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "/usr/local/bin/guard"}]}],
    "Stop": [{"hooks": [{"type": "command", "command": "/usr/local/bin/old", "timeout": 3}]}]
}}"#;

/// The page with every kind of control: the form for a new hook open in
/// Mimir's file, and a draft in the user's (its second row taken out).
/// Every control in the order of Tab, as the page reads.
fn every_control(
    cx: &mut TestAppContext,
) -> (
    Home,
    Entity<HooksPage>,
    &mut VisualTestContext,
    Events,
    Vec<String>,
) {
    let home = Home::new();
    put(&home.user_file(), TWO_HOOKS);
    let (page, cx, events) = open(cx, home.setup());
    page.update(cx, |page, cx| {
        page.remove_row(Which::User, 1, cx);
        page.start_add(Which::Mimir, cx);
    });
    cx.run_until_parked();
    let mut order: Vec<String> = [
        "hooks-again",
        "hooks-back",
        // The level of the record of this machine and the way to it.
        "hooks-record-local-off",
        "hooks-record-local-actions",
        "hooks-record-local-prompts",
        "hooks-record-local-view",
        "hooks-mimir-copy",
        "hooks-mimir-set-up",
        // No "Remove recommended hooks": neither file holds any of them,
        // and an action with nothing to do is not offered.
        "hooks-mimir-checking",
    ]
    .map(String::from)
    .to_vec();
    order.extend(KNOWN_EVENTS.map(|event| format!("hooks-form-event-{event}")));
    order.extend(
        [
            "hooks-form-kind-command",
            "hooks-form-kind-http",
            "hooks-field-matcher",
            "hooks-field-target",
            "hooks-field-timeout",
            "hooks-form-apply",
            "hooks-form-cancel",
            "hooks-user-set-up",
            "hooks-user-checking",
            "hooks-user-edit-0",
            "hooks-user-delete-0",
            "hooks-user-add",
            "hooks-user-save",
            "hooks-user-discard",
        ]
        .map(String::from),
    );
    order.extend(DOC_LINKS.map(String::from));
    (home, page, cx, events, order)
}

#[gpui::test]
fn tab_goes_through_every_control_in_the_order_it_is_read_and_round(cx: &mut TestAppContext) {
    let (_home, page, cx, events, order) = every_control(cx);
    cx.focus(&page);

    for control in &order {
        cx.simulate_keystrokes("tab");
        assert_eq!(
            ringed(cx, &order),
            std::slice::from_ref(control),
            "Tab to {control}"
        );
    }
    // From the last link round to the first control, and back.
    cx.simulate_keystrokes("tab");
    assert_eq!(ringed(cx, &order), [order[0].clone()]);
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(ringed(cx, &order), [order[order.len() - 1].clone()]);
    for control in order.iter().rev().skip(1) {
        cx.simulate_keystrokes("shift-tab");
        assert_eq!(
            ringed(cx, &order),
            std::slice::from_ref(control),
            "Shift+Tab to {control}"
        );
    }
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(ringed(cx, &order), [order[order.len() - 1].clone()]);
    // Moving the keyboard does nothing else.
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());
    assert!(page.read_with(cx, |page, _| page.form().is_some()));
}

#[gpui::test]
fn only_the_control_with_the_keyboard_wears_the_frame(cx: &mut TestAppContext) {
    let (_home, page, cx, _events, order) = every_control(cx);

    // Nothing has the keyboard: no control is framed.
    assert!(ringed(cx, &order).is_empty());
    cx.focus(&page);
    assert!(
        ringed(cx, &order).is_empty(),
        "the page itself is no control"
    );
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(ringed(cx, &order), [DOC_LINKS[DOC_LINKS.len() - 1]]);

    // A click gives the keyboard where the hand is: on Add the form opens
    // and the keyboard goes to its first choice.
    page.update(cx, |page, cx| page.cancel_form(cx));
    cx.run_until_parked();
    click(cx, "hooks-user-add");
    let first = format!("hooks-form-event-{}", KNOWN_EVENTS[0]);
    assert!(outlined(cx, &first));
    assert!(!outlined(cx, "hooks-again"));
    assert!(!outlined(cx, "hooks-mimir-add"));
}

#[gpui::test]
fn enter_and_space_do_what_a_click_does(cx: &mut TestAppContext) {
    let (home, page, cx, events, order) = every_control(cx);
    let at = |name: &str| order.iter().position(|control| control == name).unwrap();
    cx.focus(&page);

    // Discard, from the keyboard.
    for _ in 0..=at("hooks-user-discard") {
        cx.simulate_keystrokes("tab");
    }
    assert_eq!(ringed(cx, &order), ["hooks-user-discard"]);
    cx.simulate_keystrokes("enter");
    assert!(page.read_with(cx, |page, _| !page.file(Which::User).unwrap().dirty()));
    assert!(!shown(cx, "hooks-user-unsaved"));
    assert_eq!(
        page.read_with(cx, |page, _| page.rows(Which::User).len()),
        2
    );
    // Discard is gone; the keyboard is on Add of the same file.
    assert!(outlined(cx, "hooks-user-add"));

    // Copy the command, with Space.
    cx.focus(&page);
    // The band and the four controls of the record of this machine first.
    cx.simulate_keystrokes("tab tab tab tab tab tab tab");
    assert!(outlined(cx, "hooks-mimir-copy"));
    cx.simulate_keystrokes("space");
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(
        copied,
        Some(claude_hooks::settings_command(&home.mimir_file()))
    );

    // The last link: back from the page itself.
    cx.focus(&page);
    cx.simulate_keystrokes("shift-tab enter");
    // (Since the checking hook the last link is the page on sandboxing.)
    assert_eq!(
        *events.borrow(),
        [HooksPageEvent::LinkChosen(
            "https://code.claude.com/docs/en/sandboxing".to_owned()
        )]
    );

    // Escape leaves the page from a control as well.
    cx.simulate_keystrokes("escape");
    assert_eq!(events.borrow().last(), Some(&HooksPageEvent::Closed));
    // Nothing was written.
    assert!(home.logged().is_empty());
}

#[gpui::test]
fn the_form_takes_the_keyboard_and_gives_it_back(cx: &mut TestAppContext) {
    let home = Home::new();
    put(&home.user_file(), TWO_HOOKS);
    let (page, cx, events) = open(cx, home.setup());
    cx.focus(&page);
    let edit = "hooks-user-edit-1".to_owned();
    // The band, Copy, the three recommended actions of each file (set up,
    // remove, checking) and Add of Mimir's file stand before it, and the
    // first row's two actions.
    // (And since the record of the agents the four controls of the record
    // of this machine.) Remove stands only where there is something to
    // remove: not in either file, which hold none of Mimir's hooks here.
    cx.simulate_keystrokes("tab tab tab tab tab tab tab tab tab tab tab tab tab tab tab");
    assert_eq!(
        ringed(cx, std::slice::from_ref(&edit)),
        std::slice::from_ref(&edit)
    );

    // Enter on Edit opens the form with the keyboard in its first field.
    cx.simulate_keystrokes("enter");
    assert!(shown(cx, "hooks-form"));
    assert!(field_focused(cx, 0));
    cx.simulate_keystrokes("tab tab");
    assert!(field_focused(cx, 2));
    // Escape in a field closes the form, not the page, and the keyboard
    // goes back to where the form was opened from.
    cx.simulate_keystrokes("escape");
    assert!(!shown(cx, "hooks-form"));
    assert!(outlined(cx, &edit));
    assert!(events.borrow().is_empty());

    // Apply from the keyboard: the draft takes what the fields hold.
    cx.simulate_keystrokes("enter tab");
    assert!(field_focused(cx, 1));
    let [_matcher, target, _timeout] = page.read_with(cx, |page, _| page.fields());
    target.update(cx, |field, cx| field.set_text("/usr/local/bin/new", cx));
    cx.simulate_keystrokes("tab tab space");
    assert!(!shown(cx, "hooks-form"));
    assert!(shown(cx, "hooks-user-unsaved"));
    assert!(outlined(cx, &edit));
    let rows = page.read_with(cx, |page, _| page.rows(Which::User));
    assert_eq!(rows[1].target.as_deref(), Some("/usr/local/bin/new"));
    assert!(home.logged().is_empty(), "a draft is not written");
}

// ---------------------------------------------------------------------------
// The SSH hosts: a section each, filled by the owner from the core.

/// An agent VM whose hooks reach Mimir.
fn vm_hooks(forward: HostHooksForward) -> HostHooks {
    HostHooks {
        profile: "p-vm".into(),
        switched_on: true,
        declined: false,
        connected: true,
        active: forward == HostHooksForward::Up,
        forward,
        sender: Some(HookSenderKind::Python3),
        dropped: 3,
        lines: Default::default(),
        forwards_agent: false,
    }
}

/// The settings file on the VM with one of Mimir's entries on.
fn vm_file() -> HostSettingsFile {
    HostSettingsFile {
        profile: "p-vm".into(),
        path: "/home/dev/.claude/settings.json".into(),
        exists: true,
        problem: None,
        read_only: None,
        hooks: Some(r#"{"Stop":[]}"#.into()),
        entries: vec![
            HostHookEntry {
                event: "Stop".into(),
                matcher: None,
                on: true,
            },
            HostHookEntry {
                event: "Notification".into(),
                matcher: Some("permission_prompt".into()),
                on: false,
            },
        ],
        claude_found: true,
    }
}

fn vm_plan(change: HostHooksChange) -> HostHooksPlan {
    HostHooksPlan {
        profile: "p-vm".into(),
        token: "plan-1".into(),
        change,
        path: "/home/dev/.claude/settings.json".into(),
        socket_directory: "/home/dev/.mimir-rs".into(),
        hooks_before: None,
        hooks_after: Some(r#"{"Stop":[{"hooks":[{"type":"command","command":"x"}]}]}"#.into()),
        file_after: HostFileAfter::Written,
        checking: false,
        checking_mode: None,
        bar_rules: None,
        permissions_before: None,
        permissions_after: None,
        recording: None,
        recording_impossible: false,
        kept_rules: None,
        inventory: None,
    }
}

fn vm(forward: HostHooksForward) -> HostView {
    let mut view = HostView::new("agent-vm".into(), vm_hooks(forward));
    view.file = Some(vm_file());
    view
}

fn with_hosts(page: &Entity<HooksPage>, cx: &mut VisualTestContext, hosts: Vec<HostView>) {
    page.update(cx, |page, cx| page.set_hosts(hosts, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn a_host_section_says_in_words_how_its_hooks_stand_for_every_forward_state(
    cx: &mut TestAppContext,
) {
    let home = Home::new();
    let (page, cx, events) = open(cx, home.setup());
    assert!(!shown(cx, "hooks-host-0-section"), "no host, no section");

    let failed = |problem| HostHooksForward::Failed { problem };
    let cases = [
        (
            HostHooksForward::Up,
            ON_MARK,
            "on: events of this host reach Mimir",
        ),
        (
            HostHooksForward::Off,
            MISSING_MARK,
            "not forwarded on this connection yet",
        ),
        (
            failed(HostHooksProblem::ForwardRefused),
            MISSING_MARK,
            "AllowStreamLocalForwarding no",
        ),
        (
            failed(HostHooksProblem::DirectoryUnsafe),
            MISSING_MARK,
            "~/.mimir-rs on the host is not safe",
        ),
        (
            failed(HostHooksProblem::NoSender),
            MISSING_MARK,
            "neither perl with IO::Socket::UNIX nor python3",
        ),
        (
            failed(HostHooksProblem::NoHookServer),
            MISSING_MARK,
            "no socket for hooks in this run",
        ),
        (
            failed(HostHooksProblem::PathUnusable),
            MISSING_MARK,
            "does not do for a Unix socket",
        ),
        (
            failed(HostHooksProblem::NotConnected),
            MISSING_MARK,
            "no connection to the host",
        ),
        (
            failed(HostHooksProblem::HostFailed),
            MISSING_MARK,
            "did not answer as expected",
        ),
    ];
    for (forward, mark, words) in cases {
        with_hosts(&page, cx, vec![vm(forward)]);
        let (shown_mark, text) = host_state_text(&vm_hooks(forward));
        assert_eq!(shown_mark, mark, "{forward:?}");
        assert!(text.contains(words), "{forward:?}: {text}");
        // Forwarding has its own row, with the same reason where it failed.
        let forwarding = forward_text(forward);
        match forward {
            HostHooksForward::Up => assert!(forwarding.starts_with("up"), "{forwarding}"),
            HostHooksForward::Off => assert_eq!(forwarding, "not set up"),
            HostHooksForward::Failed { .. } => {
                assert!(forwarding.contains(words), "{forwarding}");
                assert!(forwarding.contains("next connect"), "{forwarding}");
            }
        }
        for part in [
            "section",
            "state",
            "switch",
            "connection",
            "forward",
            "sender",
            "dropped",
            "file",
            "file-state",
            "claude",
            "entry-0",
            "entry-1",
            "set-up",
            "remove",
            "read",
        ] {
            assert!(
                shown(cx, &format!("hooks-host-0-{part}")),
                "{forward:?}: {part}"
            );
        }
    }
    // Off because the switch is off, or without a connection.
    let mut off = vm_hooks(HostHooksForward::Off);
    off.switched_on = false;
    assert!(host_state_text(&off)
        .1
        .contains("switch of the profile is off"));
    off.switched_on = true;
    off.connected = false;
    assert!(host_state_text(&off).1.contains("no connection"));
    assert_eq!(sender_text(Some(HookSenderKind::Perl)), "perl");
    assert_eq!(host_tag_text(&vm_hooks(HostHooksForward::Up)), "Hooks on");
    off.switched_on = false;
    assert_eq!(host_tag_text(&off), "Hooks off");

    // The hosts stand above the files of this machine.
    let host = bounds_if_any(cx, "hooks-host-0-section").unwrap();
    let here = bounds_if_any(cx, "hooks-this-machine").unwrap();
    let mimir = bounds_if_any(cx, "hooks-mimir-section").unwrap();
    assert!(host.bottom() <= here.top() && here.bottom() <= mimir.top());
    // Showing writes nothing and asks nothing.
    assert!(events.borrow().is_empty());
    assert!(home.logged().is_empty());
}

/// The tag of a host in the sidebar and the overview has three states:
/// events reach Mimir; the switch is on, but none do; the switch is off.
/// A switched-on host never says "Hooks off".
#[gpui::test]
fn the_tag_of_a_host_says_on_on_without_events_or_off(cx: &mut TestAppContext) {
    let home = Home::new();
    let (_page, _cx, _events) = open(cx, home.setup());

    let on = vm_hooks(HostHooksForward::Up);
    assert_eq!(HooksTag::of(&on), HooksTag::On);
    assert_eq!(host_tag_text(&on), "Hooks on");

    // Switched on, and no events, whatever the reason.
    let failed = |problem| HostHooksForward::Failed { problem };
    let mut silent = vec![
        vm_hooks(HostHooksForward::Off),
        vm_hooks(failed(HostHooksProblem::ForwardRefused)),
        vm_hooks(failed(HostHooksProblem::DirectoryUnsafe)),
        vm_hooks(failed(HostHooksProblem::NoSender)),
        vm_hooks(failed(HostHooksProblem::SocketGone)),
        vm_hooks(failed(HostHooksProblem::NotConnected)),
    ];
    let mut lost = vm_hooks(HostHooksForward::Up);
    lost.connected = false;
    lost.active = false;
    silent.push(lost);
    let mut without_sender = vm_hooks(HostHooksForward::Up);
    without_sender.active = false;
    without_sender.sender = None;
    silent.push(without_sender);
    for hooks in silent {
        assert_eq!(HooksTag::of(&hooks), HooksTag::OnWithoutEvents, "{hooks:?}");
        assert_eq!(host_tag_text(&hooks), "Hooks on, no events", "{hooks:?}");
    }

    // The switch is off: off, connected or not.
    for connected in [true, false] {
        let mut off = vm_hooks(HostHooksForward::Off);
        off.switched_on = false;
        off.connected = connected;
        assert_eq!(HooksTag::of(&off), HooksTag::Off);
        assert_eq!(host_tag_text(&off), "Hooks off");
    }

    // The words, in both languages.
    for (tag, key, german, english) in [
        (HooksTag::On, "hooks.host_tag_on", "Hooks an", "Hooks on"),
        (
            HooksTag::OnWithoutEvents,
            "hooks.host_tag_no_events",
            "Hooks an, keine Ereignisse",
            "Hooks on, no events",
        ),
        (
            HooksTag::Off,
            "hooks.host_tag_off",
            "Hooks aus",
            "Hooks off",
        ),
    ] {
        assert_eq!(mimir_ui::text(key, "de"), german);
        assert_eq!(mimir_ui::text(key, "en"), english);
        assert_eq!(tag.text(), english);
    }
}

/// A host whose switch is on but whose events do not reach Mimir says so
/// in one sentence on the page: why, and that Mimir reads the session
/// files of the agents meanwhile.
#[gpui::test]
fn a_switched_on_host_without_events_says_why_and_that_the_session_files_are_read(
    cx: &mut TestAppContext,
) {
    let home = Home::new();
    let (page, cx, _events) = open(cx, home.setup());

    let failed = |problem| HostHooksForward::Failed { problem };
    let mut lost = vm_hooks(HostHooksForward::Up);
    lost.connected = false;
    lost.active = false;
    let cases = [
        (
            vm_hooks(HostHooksForward::Off),
            "the socket is not forwarded on this connection yet",
        ),
        (
            vm_hooks(failed(HostHooksProblem::ForwardRefused)),
            "AllowStreamLocalForwarding no",
        ),
        (
            vm_hooks(failed(HostHooksProblem::DirectoryUnsafe)),
            "~/.mimir-rs on the host is not safe",
        ),
        (
            vm_hooks(failed(HostHooksProblem::PathUnusable)),
            "at most 100 bytes",
        ),
        (
            vm_hooks(failed(HostHooksProblem::SocketGone)),
            "the socket on the host has gone; Mimir sets it up anew on the next connect",
        ),
        (
            vm_hooks(failed(HostHooksProblem::SocketReplaced)),
            "another socket that Mimir did not make",
        ),
        (lost, "no connection to the host"),
    ];
    for (hooks, why) in cases {
        let (mark, text) = host_state_text(&hooks);
        assert_eq!(mark, MISSING_MARK, "{hooks:?}");
        assert!(
            text.starts_with("Hooks on, but no events: "),
            "{hooks:?}: {text}"
        );
        assert!(text.contains(why), "{hooks:?}: {text}");
        assert!(
            // Nothing is read without a connection, nor where the profile
            // does not look for agents.
            text.ends_with(
                ". While there is a connection, Mimir reads the session files of the agents \
                 instead, if “Look for coding agents on this host” is on in the profile."
            ),
            "{hooks:?}: {text}"
        );
        // It stands in the section of the host.
        let mut view = HostView::new("agent-vm".into(), hooks);
        view.file = Some(vm_file());
        with_hosts(&page, cx, vec![view]);
        assert!(shown(cx, "hooks-host-0-state"));
    }
    // The reason a socket went has words of its own.
    assert_eq!(
        problem_text(HostHooksProblem::SocketGone),
        "the socket on the host has gone; Mimir sets it up anew on the next connect"
    );
    assert_eq!(
        mimir_ui::text("hooks.host_problem_socket_gone", "de"),
        "der Socket auf dem Host ist verschwunden; Mimir richtet ihn beim nächsten Verbinden neu ein"
    );
    assert_eq!(
        mimir_ui::text("hooks.host_on_without_events", "de"),
        "Hooks an, aber keine Ereignisse: %{why}. Solange eine Verbindung steht, liest Mimir \
         stattdessen die Sitzungsdateien der Agenten, wenn im Profil „Auf diesem Host nach \
         Coding-Agenten suchen“ an ist."
    );
    // Events that reach Mimir, and a switch that is off, say nothing of
    // the session files.
    let (_, on) = host_state_text(&vm_hooks(HostHooksForward::Up));
    assert!(!on.contains("session files"), "{on}");
    let mut off = vm_hooks(HostHooksForward::Off);
    off.switched_on = false;
    let (_, off) = host_state_text(&off);
    assert!(
        off.starts_with("off: the switch of the profile is off"),
        "{off}"
    );
}

/// A host with neither perl nor python3: hooks stay off there. The page
/// says why, that Mimir installs nothing, and what it does instead.
#[gpui::test]
fn a_host_without_perl_or_python3_says_mimir_installs_nothing_and_reads_the_session_files(
    cx: &mut TestAppContext,
) {
    let home = Home::new();
    let (page, cx, _events) = open(cx, home.setup());

    let mut hooks = vm_hooks(HostHooksForward::Failed {
        problem: HostHooksProblem::NoSender,
    });
    hooks.sender = None;
    let (mark, text) = host_state_text(&hooks);
    assert_eq!(mark, MISSING_MARK);
    for words in [
        "Hooks on, but no events: ",
        "neither perl with IO::Socket::UNIX nor python3",
        "Mimir installs nothing there",
        "reads the session files of the agents instead",
        "“Look for coding agents on this host”",
    ] {
        assert!(text.contains(words), "{words:?} in {text}");
    }
    // Never "until then": nothing comes by itself.
    assert!(!text.contains("Until then"), "{text}");
    for (locale, words) in [
        (
            "de",
            [
                "Mimir installiert dort nichts",
                "Sitzungsdateien der Agenten",
            ],
        ),
        (
            "en",
            [
                "Mimir installs nothing there",
                "session files of the agents",
            ],
        ),
    ] {
        let said = mimir_ui::text("hooks.host_on_no_sender", locale);
        for word in words {
            assert!(said.contains(word), "{locale}: {said}");
        }
    }

    // The section: the state, and under the actions the same, because the
    // host offers no entries.
    let mut view = HostView::new("agent-vm".into(), hooks);
    let mut file = vm_file();
    file.entries.clear();
    view.file = Some(file);
    with_hosts(&page, cx, vec![view]);
    assert!(shown(cx, "hooks-host-0-state"));
    assert!(shown(cx, "hooks-host-0-no-sender"));
    assert!(!shown(cx, "hooks-host-0-set-up"));
    for key in ["hooks.host_no_sender_offer", "hooks.host_no_entries"] {
        let said = mimir_ui::text(key, "en");
        assert!(said.contains("installs nothing"), "{key}: {said}");
    }
    let offer = mimir_ui::text("hooks.host_no_sender_offer", "en");
    assert!(
        offer.contains("“Look for coding agents on this host”"),
        "{offer}"
    );
}

/// A removal takes the directory of the socket off the host only if
/// nothing else is in it: a socket somebody listens on keeps it (another
/// device's), and the plan says so before anything is written. Sockets
/// nobody listens on go with it since the plan lists them one by one.
#[gpui::test]
fn a_removal_plan_says_the_directory_goes_only_if_nothing_else_is_in_it(cx: &mut TestAppContext) {
    let home = Home::new();
    let (_page, _cx, _events) = open(cx, home.setup());

    let set_up = plan_socket_text(&vm_plan(HostHooksChange::SetUp));
    assert!(set_up.starts_with("/home/dev/.mimir-rs"), "{set_up}");
    let removal = plan_socket_text(&vm_plan(HostHooksChange::Remove));
    assert!(removal.starts_with("/home/dev/.mimir-rs"), "{removal}");
    for words in [
        "this device",
        "Others of Mimir's go where the list below says so",
        "goes if nothing is left in it",
    ] {
        assert!(removal.contains(words), "{words:?} in {removal}");
    }
}

/// Taking checking out of a file Mimir made deletes the file. The page said
/// "Saved. Beside it … is the last version", and there is neither.
///
/// Fails if every written change is said to be saved, or if a file that
/// stays is said to be gone.
#[gpui::test]
fn a_file_that_went_with_checking_is_said_to_be_gone(cx: &mut TestAppContext) {
    let home = Home::new();
    let own = "{\n  \"model\": \"opus\"\n}\n";
    put(&home.user_file(), own);
    let (page, cx, _events) = open(cx, home.setup());
    let made = home.mimir_file();

    click(cx, "hooks-mimir-checking");
    assert!(made.exists());
    assert_eq!(
        outcome(&page, cx, Which::Mimir),
        Some(Outcome::Saved { backup: None })
    );
    click(cx, "hooks-mimir-checking");
    assert!(!made.exists());
    assert_eq!(outcome(&page, cx, Which::Mimir), Some(Outcome::FileRemoved));
    assert_eq!(
        hooks_page::outcome_text(&Outcome::FileRemoved),
        mimir_ui::text("hooks.removed_file_gone", "en")
    );

    // A file of the user's stays, and its backup is named.
    click(cx, "hooks-user-checking");
    click(cx, "hooks-user-checking");
    assert_eq!(fs::read_to_string(home.user_file()).unwrap(), own);
    assert_eq!(
        outcome(&page, cx, Which::User),
        Some(Outcome::Saved {
            backup: Some(backup_path(&home.user_file()))
        })
    );
}

/// Where `~/.claude` on the host is a link, the core does not look at the
/// file: the page said "valid" about it all the same.
///
/// Fails if every file without a problem is called valid.
#[test]
fn a_file_nobody_looked_at_is_not_called_valid() {
    use mimir_proto::HostFileReadOnly;
    let link = mimir_ui::text("hooks.state_link", "en");
    let valid = mimir_ui::text("hooks.state_valid", "en");
    let unseen = HostSettingsFile {
        read_only: Some(HostFileReadOnly::Link),
        hooks: None,
        ..vm_file()
    };
    let (mark, said) = hooks_page::host_file_text(&unseen);
    assert_eq!((mark, said), (MISSING_MARK, link.clone()));
    // A link to a file that was read says both.
    let seen = HostSettingsFile {
        read_only: Some(HostFileReadOnly::Link),
        ..vm_file()
    };
    let (_, said) = hooks_page::host_file_text(&seen);
    assert!(said.contains(&valid) && said.contains(&link), "{said}");
}

/// How the hook decides stood as a plain fact on a host whose profile does
/// not check and which has no entry: nothing checks there.
///
/// Fails if the rows are built for every host that was asked about, or if
/// they go although an entry still runs on the host.
#[gpui::test]
fn how_the_hook_decides_is_said_only_where_one_checks(cx: &mut TestAppContext) {
    use mimir_proto::ssh::{HookMode, HostAgents};
    use mimir_proto::{CheckState, HostCheckEntry, HostChecking, HostStanding};
    let home = Home::new();
    let (page, cx, _events) = open(cx, home.setup());
    for (state, entry, said) in [
        (CheckState::On, HostCheckEntry::AsProfile, true),
        (CheckState::Off, HostCheckEntry::Other, true),
        (CheckState::Off, HostCheckEntry::AsProfile, false),
    ] {
        let mut view = vm(HostHooksForward::Up);
        view.bypassing = 1;
        view.checking = Some(HostChecking {
            profile: "p-vm".into(),
            state,
            problem: None,
            connected: true,
            checker: None,
            agents: HostAgents::Personal,
            mode: HookMode::OnlyBar,
            entry,
            standing: HostStanding::default(),
        });
        with_hosts(&page, cx, vec![view]);
        assert!(shown(cx, "hooks-host-0-checking"), "{state:?}");
        assert!(shown(cx, "hooks-host-0-entry"), "{state:?}");
        for part in ["mode", "agents", "bypass"] {
            let row = format!("hooks-host-0-{part}");
            assert_eq!(shown(cx, &row), said, "{part}: {state:?}, {entry:?}");
        }
    }
}

#[gpui::test]
fn a_host_without_a_connection_offers_nothing_to_write(cx: &mut TestAppContext) {
    let home = Home::new();
    let (page, cx, _events) = open(cx, home.setup());
    let mut view = HostView::new("agent-vm".into(), vm_hooks(HostHooksForward::Off));
    view.hooks.connected = false;
    with_hosts(&page, cx, vec![view]);

    assert!(shown(cx, "hooks-host-0-file-unread"));
    assert!(shown(cx, "hooks-host-0-connect-first"));
    for part in ["set-up", "remove", "read"] {
        assert!(!shown(cx, &format!("hooks-host-0-{part}")), "{part}");
    }
}

#[gpui::test]
fn the_plan_is_shown_as_it_is_and_only_the_yes_asks_for_it_to_be_written(cx: &mut TestAppContext) {
    let home = Home::new();
    let (page, cx, events) = open(cx, home.setup());
    with_hosts(&page, cx, vec![vm(HostHooksForward::Up)]);

    // Set up asks for a plan, nothing else.
    click(cx, "hooks-host-0-set-up");
    assert_eq!(
        *events.borrow(),
        [HooksPageEvent::HostPlanRequested {
            profile: "p-vm".into(),
            change: HostHooksChange::SetUp,
        }]
    );
    events.borrow_mut().clear();

    // The plan: where, the socket, what becomes of the file, the member
    // hooks before and after. Its yes and its no.
    let mut planned = vm(HostHooksForward::Up);
    planned.plan = Some(vm_plan(HostHooksChange::SetUp));
    with_hosts(&page, cx, vec![planned.clone()]);
    for part in [
        "plan",
        "plan-path",
        "plan-socket",
        "plan-after",
        "plan-before",
        "plan-hooks-after",
        "confirm",
        "cancel",
    ] {
        assert!(shown(cx, &format!("hooks-host-0-{part}")), "{part}");
    }
    // While a plan stands, no second one is asked for.
    assert!(!shown(cx, "hooks-host-0-set-up"));
    assert_eq!(
        file_after_text(HostFileAfter::Restored),
        "The file comes back byte for byte as it was before the setup."
    );
    assert!(
        events.borrow().is_empty(),
        "showing the plan writes nothing"
    );

    // No: the plan is dropped, nothing is written.
    click(cx, "hooks-host-0-cancel");
    assert_eq!(
        *events.borrow(),
        [HooksPageEvent::HostPlanDropped {
            profile: "p-vm".into()
        }]
    );
    events.borrow_mut().clear();

    // Yes: exactly the plan that was shown, by its token.
    click(cx, "hooks-host-0-confirm");
    assert_eq!(
        *events.borrow(),
        [HooksPageEvent::HostApplyRequested {
            profile: "p-vm".into(),
            plan: "plan-1".into(),
        }]
    );
    events.borrow_mut().clear();

    // While the core is asked, a second yes sends nothing.
    planned.busy = true;
    with_hosts(&page, cx, vec![planned]);
    click(cx, "hooks-host-0-confirm");
    assert!(events.borrow().is_empty());
    assert!(shown(cx, "hooks-host-0-busy"));

    // What came of it is said under the host.
    let mut done = vm(HostHooksForward::Up);
    done.outcome = Some(HostOutcome::Applied(HostHooksChange::SetUp));
    with_hosts(&page, cx, vec![done]);
    assert!(shown(cx, "hooks-host-0-note"));
    // Its owner is told that the user closes it.
    click(cx, "hooks-host-0-note-close");
    assert_eq!(
        *events.borrow(),
        [HooksPageEvent::HostOutcomeClosed {
            profile: "p-vm".into(),
        }]
    );
    assert!(home.logged().is_empty(), "the page itself writes nothing");
}

#[gpui::test]
fn tab_reaches_every_control_of_a_host_with_the_frame_and_enter_presses_it(
    cx: &mut TestAppContext,
) {
    let home = Home::new();
    let (page, cx, events) = open(cx, home.setup());
    let mut planned = vm(HostHooksForward::Up);
    planned.plan = Some(vm_plan(HostHooksChange::Remove));
    with_hosts(&page, cx, vec![vm(HostHooksForward::Up), planned]);
    cx.focus(&page);

    // The band, then the first host's actions, then the second host's
    // Read again and the answers to its plan, then this machine.
    // (Since the record of the agents each host and this machine have the
    // level of their record and the way to it first.)
    let order: Vec<String> = [
        "hooks-again",
        "hooks-back",
        "hooks-host-0-record-off",
        "hooks-host-0-record-actions",
        "hooks-host-0-record-prompts",
        "hooks-host-0-record-view",
        "hooks-host-0-set-up",
        "hooks-host-0-remove",
        "hooks-host-0-read",
        "hooks-host-1-record-off",
        "hooks-host-1-record-actions",
        "hooks-host-1-record-prompts",
        "hooks-host-1-record-view",
        "hooks-host-1-read",
        "hooks-host-1-confirm",
        "hooks-host-1-cancel",
        "hooks-record-local-off",
        "hooks-record-local-actions",
        "hooks-record-local-prompts",
        "hooks-record-local-view",
        "hooks-mimir-copy",
    ]
    .map(String::from)
    .to_vec();
    for control in &order {
        cx.simulate_keystrokes("tab");
        assert_eq!(
            ringed(cx, &order),
            std::slice::from_ref(control),
            "Tab to {control}"
        );
    }
    assert!(events.borrow().is_empty(), "{:?}", events.borrow());

    // Back to Read again of the first host, and Enter reads it.
    for _ in 0..12 {
        cx.simulate_keystrokes("shift-tab");
    }
    assert_eq!(ringed(cx, &order), ["hooks-host-0-read"]);
    cx.simulate_keystrokes("enter");
    assert_eq!(
        *events.borrow(),
        [HooksPageEvent::HostReadRequested {
            profile: "p-vm".into()
        }]
    );
    // Read again in the band asks for all hosts as well.
    events.borrow_mut().clear();
    click(cx, "hooks-again");
    assert_eq!(*events.borrow(), [HooksPageEvent::HostsReadRequested]);
}

/// The columns of the table stand one under the other: the timeout of a
/// row with its actions is under the head of the column, and so is the one
/// of a row without them.
#[gpui::test]
fn the_cells_of_a_row_stand_under_the_heads_of_their_columns(cx: &mut TestAppContext) {
    let home = Home::new();
    put(&home.user_file(), TWO_HOOKS);
    let (_page, cx, _events) = open(cx, home.setup());
    let head = bounds_if_any(cx, "hooks-head-timeout").expect("the head of the timeouts");
    for row in ["hooks-user-timeout-0", "hooks-user-timeout-1"] {
        let cell = bounds_if_any(cx, row).unwrap_or_else(|| panic!("no {row}"));
        assert_eq!(cell.left(), head.left(), "{row}");
        assert_eq!(cell.size.width, head.size.width, "{row}");
    }
}

/// In a narrow window the command keeps room to be read: it goes on in the
/// next line, in the head as in the row, and stays under its head.
#[gpui::test]
fn in_a_narrow_window_the_command_keeps_its_room_under_its_head(cx: &mut TestAppContext) {
    let home = Home::new();
    put(&home.user_file(), TWO_HOOKS);
    let (_page, cx, _events) = open(cx, home.setup());
    cx.simulate_resize(size(px(460.), px(4000.)));
    cx.run_until_parked();
    let head = bounds_if_any(cx, "hooks-head-target").expect("the head of the commands");
    let cell = bounds_if_any(cx, "hooks-user-target-0").expect("the command of the first row");
    assert!(
        f32::from(cell.size.width) >= 12. * 17. - 1.,
        "the command is {:?} wide",
        cell.size.width
    );
    assert_eq!(cell.left(), head.left());
    let timeout = bounds_if_any(cx, "hooks-head-timeout").unwrap();
    assert!(timeout.left() >= head.right() || timeout.top() > head.top());
}

/// In a narrow window (640 pixels less the sidebar) every part of a row of
/// Mimir's entries on a host stays inside the page: the matcher of a
/// `Notification` and the word "on" or "missing" were cut at the edge.
#[gpui::test]
fn the_entries_of_a_host_stay_whole_in_a_narrow_window(cx: &mut TestAppContext) {
    let home = Home::new();
    let (page, cx, _events) = open(cx, home.setup());
    for width in [452., 1012.] {
        cx.simulate_resize(size(px(width), px(4000.)));
        with_hosts(&page, cx, vec![vm(HostHooksForward::Up)]);
        for part in ["matcher", "word"] {
            let selector = format!("hooks-host-0-entry-1-{part}");
            let found = bounds_if_any(cx, &selector)
                .unwrap_or_else(|| panic!("no {selector} at {width} px"));
            assert!(
                found.right() <= px(width) + px(0.5),
                "{selector} ends at {:?} in a page {width} px wide",
                found.right()
            );
        }
    }
}

// ---------------------------------------------------------------------------
// The record of the agents ("Aufzeichnung der Agenten"): report, check and
// record of a host in one place, the level of each host and of this
// machine, the warning before prompts, and the way to the record.

#[gpui::test]
fn the_level_of_the_record_is_chosen_per_host_and_prompts_only_after_the_warning(
    cx: &mut TestAppContext,
) {
    let home = Home::new();
    let (page, cx, events) = open(cx, home.setup());
    with_hosts(&page, cx, vec![vm(HostHooksForward::Up)]);

    // Report, check and record in one row; what was done by default.
    assert!(shown(cx, "hooks-host-0-three"));
    let host = page.read_with(cx, |page, _| page.hosts()[0].clone());
    let three = hooks_page::three_switches_text(&host);
    assert!(three.contains("Report: on"), "{three}");
    assert!(three.contains("record: What was done"), "{three}");
    assert!(shown(cx, "hooks-host-0-record-level"));

    // Off goes to the owner at once.
    click(cx, "hooks-host-0-record-off");
    assert_eq!(
        *events.borrow(),
        [HooksPageEvent::RecordLevelChosen {
            profile: Some("p-vm".into()),
            level: mimir_proto::RecordLevel::Off,
        }]
    );
    events.borrow_mut().clear();

    // Prompts: first the warning; No leaves everything as it was.
    click(cx, "hooks-host-0-record-prompts");
    assert!(events.borrow().is_empty());
    assert!(shown(cx, "hooks-host-0-record-warning"));
    assert_eq!(
        page.read_with(cx, |page, _| page.record_pending()),
        Some(Some(0))
    );
    click(cx, "hooks-host-0-record-cancel");
    assert!(!shown(cx, "hooks-host-0-record-warning"));
    assert!(events.borrow().is_empty());
    // And the yes asks the owner for it.
    click(cx, "hooks-host-0-record-prompts");
    click(cx, "hooks-host-0-record-confirm");
    assert_eq!(
        *events.borrow(),
        [HooksPageEvent::RecordLevelChosen {
            profile: Some("p-vm".into()),
            level: mimir_proto::RecordLevel::Prompts,
        }]
    );
    events.borrow_mut().clear();

    // The way to the record of the host, and to that of this machine.
    click(cx, "hooks-host-0-record-view");
    click(cx, "hooks-record-local-view");
    assert_eq!(
        *events.borrow(),
        [
            HooksPageEvent::RecordRequested {
                profile: Some("p-vm".into())
            },
            HooksPageEvent::RecordRequested { profile: None },
        ]
    );
    assert!(home.logged().is_empty(), "the page itself writes nothing");
}

/// A level that was chosen after the hooks were set up reaches them only with
/// new entries: the page says so at the choice, and one click writes them.
/// Fails if `record_gap_blocks` is left out, if the click changes anything but
/// Mimir's recording entries, or if a level that holds is said not to.
#[gpui::test]
fn a_level_the_hooks_do_not_send_yet_is_said_and_set_right_with_one_click(cx: &mut TestAppContext) {
    use mimir_proto::RecordLevel;
    let home = Home::new();
    let own = json!({"Stop": [{"hooks": [{"type": "command", "command": "/usr/local/bin/mine"}]}]});
    let reporting = add_recommended(&own, &home.command()).unwrap();
    let at = |level| claude_hooks::add_recording(&reporting, &home.program(), level).unwrap();
    let file = |hooks: Value| json!({"model": "opus", "hooks": hooks});
    put(
        &home.user_file(),
        &file(at(RecordLevel::Actions)).to_string(),
    );
    let (page, cx, _events) = open(cx, home.setup());
    let (gap, button) = (
        "hooks-record-local-gap-user",
        "hooks-record-local-in-force-user",
    );
    assert!(!shown(cx, gap) && !shown(cx, button));
    assert!(!hooks_page::local_record_waits(
        &home.setup(),
        RecordLevel::Actions
    ));

    // Chosen: it does not hold yet, and the page of the record says so too.
    page.update(cx, |page, cx| {
        page.set_record_level(RecordLevel::Prompts, cx)
    });
    cx.run_until_parked();
    assert!(shown(cx, gap) && shown(cx, button));
    // Mimir's own file holds none of its hooks: nothing to set right there.
    assert!(!shown(cx, "hooks-record-local-gap-mimir"));
    assert!(hooks_page::local_record_waits(
        &home.setup(),
        RecordLevel::Prompts
    ));
    click(cx, button);
    cx.run_until_parked();
    assert_eq!(parsed(&home.user_file()), file(at(RecordLevel::Prompts)));
    assert!(!shown(cx, gap) && !shown(cx, button));
    assert!(!hooks_page::local_record_waits(
        &home.setup(),
        RecordLevel::Prompts
    ));
    assert_eq!(home.logged(), ["hooks_user_recommended_on"]);

    // Less than the hooks send holds at once; that they send more is said.
    page.update(cx, |page, cx| page.set_record_level(RecordLevel::Off, cx));
    cx.run_until_parked();
    assert!(shown(cx, gap));
    assert!(!hooks_page::local_record_waits(
        &home.setup(),
        RecordLevel::Off
    ));
    click(cx, button);
    cx.run_until_parked();
    assert_eq!(parsed(&home.user_file()), file(reporting.clone()));
    assert!(!shown(cx, gap));
}

#[gpui::test]
fn this_machine_shows_its_level_and_says_when_prompts_are_recorded(cx: &mut TestAppContext) {
    let home = Home::new();
    let (page, cx, events) = open(cx, home.setup());
    assert!(shown(cx, "hooks-record-local-level"));
    assert!(!shown(cx, "hooks-record-local-prompts-on"));
    // The core said so: the page shows it, and its note.
    page.update(cx, |page, cx| {
        page.set_record_level(mimir_proto::RecordLevel::Prompts, cx)
    });
    cx.run_until_parked();
    assert!(shown(cx, "hooks-record-local-prompts-on"));
    // Prompts once more is no question: it is so already.
    click(cx, "hooks-record-local-prompts");
    assert!(!shown(cx, "hooks-record-local-warning"));
    click(cx, "hooks-record-local-actions");
    assert_eq!(
        *events.borrow(),
        [HooksPageEvent::RecordLevelChosen {
            profile: None,
            level: mimir_proto::RecordLevel::Actions,
        }]
    );
    for key in [
        "hooks.record_title",
        "hooks.record_off",
        "hooks.record_actions",
        "hooks.record_prompts",
        "hooks.record_view",
        "hooks.record_view_local",
        "hooks.record_confirm",
        "hooks.record_cancel",
        "hooks.record_warning",
        "hooks.record_prompts_on",
        "hooks.record_host_note",
        "hooks.three_title",
        "hooks.three",
        "hooks.three_on",
        "hooks.three_off",
        "hooks.three_unreachable",
    ] {
        for locale in ["de", "en"] {
            let text = mimir_ui::text(key, locale);
            assert!(!text.is_empty() && text != key, "{key} in {locale}");
        }
    }
    assert!(mimir_ui::text("hooks.record_warning", "de").contains("unverschlüsselt"));
}

/// The controls of the record wrap in a narrow window at the text sizes 14
/// and 20 and never stand past its edge.
#[gpui::test]
fn the_controls_of_the_record_fit_a_narrow_window_at_14_and_20(cx: &mut TestAppContext) {
    let home = Home::new();
    let (page, cx, _events) = open(cx, home.setup());
    with_hosts(&page, cx, vec![vm(HostHooksForward::Up)]);
    for pixels in [14, 20] {
        let text_size = mimir_ui::theme::TextSize::from_pixels(pixels).expect("a step");
        cx.update(|window, _| mimir_ui::theme::apply_text_size(text_size, window));
        for width in [640., 1920.] {
            cx.simulate_resize(size(px(width), px(4000.)));
            cx.run_until_parked();
            for control in [
                "hooks-host-0-record-off",
                "hooks-host-0-record-actions",
                "hooks-host-0-record-prompts",
                "hooks-host-0-record-view",
                "hooks-record-local-prompts",
                "hooks-record-local-view",
            ] {
                let bounds = bounds_if_any(cx, control).unwrap_or_else(|| panic!("no {control}"));
                assert!(
                    bounds.right() <= px(width) + px(0.5),
                    "{control} at {pixels} px in {width}"
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// What the build showed on 22 December 2026: names of links, matchers,
// the way to the record, the overview row, what "on" means, actions with
// nothing to do, and prose across the whole width.

/// How wide a text of so many characters is in the type of the page at
/// this scale (the text system of the tests gives each character six
/// tenths of the size).
fn text_width(text: &str, scale: f32) -> f32 {
    text.chars().count() as f32 * 0.6 * mimir_ui::theme::TEXT_SIZE * scale
}

/// Every page of the documentation the notes link to has its own name,
/// in both languages; none is named for another.
#[test]
fn every_page_of_the_documentation_has_its_own_name_in_both_languages() {
    for locale in ["de", "en"] {
        let mut names: Vec<String> = Vec::new();
        for (slug, _) in DOCS {
            let key = hooks_page::doc_key(slug).unwrap_or_else(|| panic!("{slug} has no name"));
            let name = mimir_ui::text(key, locale);
            assert!(!name.is_empty() && name != key, "{slug} in {locale}");
            assert!(
                !names.contains(&name),
                "{slug} in {locale} is named {name} twice"
            );
            names.push(name);
        }
    }
    assert_eq!(hooks_page::doc_key("no-such-page"), None);
}

/// A host file whose Notification entries have long matchers.
fn file_with_matchers() -> HostSettingsFile {
    let entry = |event: &str, matcher: Option<&str>| HostHookEntry {
        event: event.into(),
        matcher: matcher.map(Into::into),
        on: false,
    };
    HostSettingsFile {
        entries: vec![
            entry("Stop", None),
            entry("Notification", Some("permission_prompt")),
            entry("Notification", Some("elicitation_dialog")),
            entry("Notification", Some("agent_needs_input")),
        ],
        ..vm_file()
    }
}

/// The matcher of an entry stands whole: at 1200 in one line as wide as
/// its words, in a narrow window whole or wrapped, never cut and never past
/// the edge.
#[gpui::test]
fn the_matcher_of_every_entry_on_a_host_stands_whole(cx: &mut TestAppContext) {
    let home = Home::new();
    let (page, cx, _events) = open(cx, home.setup());
    let mut view = vm(HostHooksForward::Up);
    view.file = Some(file_with_matchers());
    with_hosts(&page, cx, vec![view]);
    for pixels in [14, 20] {
        let text_size = mimir_ui::theme::TextSize::from_pixels(pixels).expect("a step");
        cx.update(|window, _| mimir_ui::theme::apply_text_size(text_size, window));
        for width in [1200., 640.] {
            cx.simulate_resize(size(px(width), px(4000.)));
            cx.run_until_parked();
            let scale = cx.update(|window, _| mimir_ui::theme::scale(window));
            let line = mimir_ui::theme::TEXT_LINE * scale;
            for (place, entry) in file_with_matchers().entries.iter().enumerate() {
                let Some(matcher) = &entry.matcher else {
                    continue;
                };
                let at = format!("{matcher} at {pixels} px in {width}");
                let bounds = bounds_if_any(cx, &format!("hooks-host-0-entry-{place}-matcher"))
                    .unwrap_or_else(|| panic!("no matcher: {at}"));
                assert!(bounds.right() <= px(width) + px(0.5), "{at}: {bounds:?}");
                let wide = f32::from(bounds.size.width) >= text_width(matcher, scale) - 0.5;
                let wrapped = f32::from(bounds.size.height) >= 2. * line - 0.5;
                assert!(wide || wrapped, "{at} is cut: {bounds:?}");
                if width >= 1200. && pixels == 14 {
                    assert!(wide, "{at}: {bounds:?}");
                }
            }
        }
    }
}

/// The three levels are one group; the way to the record stands in a line
/// of its own under it and says that it opens the page.
#[gpui::test]
fn the_way_to_the_record_is_not_a_fourth_level(cx: &mut TestAppContext) {
    let home = Home::new();
    let (page, cx, _events) = open(cx, home.setup());
    with_hosts(&page, cx, vec![vm(HostHooksForward::Up)]);
    for prefix in ["hooks-host-0-record", "hooks-record-local"] {
        let group = bounds_if_any(cx, &format!("{prefix}-choices")).expect("the group");
        let view = bounds_if_any(cx, &format!("{prefix}-view")).expect("the way");
        assert!(view.top() >= group.bottom(), "{prefix}: {group:?} {view:?}");
        for level in ["off", "actions", "prompts"] {
            let choice = bounds_if_any(cx, &format!("{prefix}-{level}")).expect("a level");
            assert!(
                choice.top() >= group.top() && choice.bottom() <= group.bottom(),
                "{prefix}-{level} is outside its group"
            );
        }
    }
    for locale in ["de", "en"] {
        for key in ["hooks.record_view", "hooks.record_view_local"] {
            let words = mimir_ui::text(key, locale);
            let opens = if locale == "de" { "öffnen" } else { "Open" };
            assert!(words.contains(opens), "{key} in {locale}: {words}");
        }
    }
}

/// The row of report, check and record has a short name that fits the
/// column of names, and its value is no string of middle dots.
#[gpui::test]
fn the_overview_row_of_a_host_has_a_short_name_and_plain_words(cx: &mut TestAppContext) {
    // The column of names has 14 cells.
    for locale in ["de", "en"] {
        let name = mimir_ui::text("hooks.three_title", locale);
        assert!(name.chars().count() <= 13, "{locale}: {name}");
        assert!(!name.contains('\u{b7}'), "{locale}: {name}");
        assert!(!mimir_ui::text("hooks.three", locale).contains('\u{b7}'));
    }
    let home = Home::new();
    let (page, cx, _events) = open(cx, home.setup());
    with_hosts(&page, cx, vec![vm(HostHooksForward::Up)]);
    let host = page.read_with(cx, |page, _| page.hosts()[0].clone());
    let three = hooks_page::three_switches_text(&host);
    assert!(!three.contains('\u{b7}'), "{three}");
    let row = bounds_if_any(cx, "hooks-host-0-three").expect("the row");
    let scale = cx.update(|window, _| mimir_ui::theme::scale(window));
    // One line at 1920: the name does not wrap.
    assert!(
        f32::from(row.size.height) < 1.5 * mimir_ui::theme::TEXT_LINE * scale,
        "{row:?}"
    );
}

/// The settings file on a VM that holds none of Mimir's entries.
fn file_without_mimir() -> HostSettingsFile {
    let mut file = vm_file();
    for entry in &mut file.entries {
        entry.on = false;
    }
    file
}

/// "Hooks on" means events arrive (docs/SPEC.md, "Hooks über SSH"): a host
/// whose way for events stands but whose settings file holds none of
/// Mimir's hooks is "on, no events", in the page, the tag and the overview
/// row alike, with the reason.
#[gpui::test]
fn a_host_without_mimirs_hooks_in_its_file_is_on_without_events(cx: &mut TestAppContext) {
    let hooks = vm_hooks(HostHooksForward::Up);
    assert!(hooks.active);
    let empty = file_without_mimir();
    assert_eq!(hooks_page::reporting_set_up(&empty), Some(false));
    assert_eq!(hooks_page::reporting_set_up(&vm_file()), Some(true));
    assert_eq!(
        HooksTag::of_host(&hooks, Some(&empty)),
        HooksTag::OnWithoutEvents
    );
    assert_eq!(HooksTag::of_host(&hooks, Some(&vm_file())), HooksTag::On);
    // Without a file read, the core's word stands.
    assert_eq!(HooksTag::of_host(&hooks, None), HooksTag::On);
    // A file where Mimir offers nothing says nothing either way.
    let none_offered = HostSettingsFile {
        entries: Vec::new(),
        ..vm_file()
    };
    assert_eq!(hooks_page::reporting_set_up(&none_offered), None);
    let (mark, text) = hooks_page::host_state_text_for(&hooks, Some(&empty));
    assert_eq!(mark, MISSING_MARK);
    assert!(text.contains("not set up there yet"), "{text}");
    assert!(!text.starts_with("on:"), "{text}");
    let (mark, _) = hooks_page::host_state_text_for(&hooks, Some(&vm_file()));
    assert_eq!(mark, ON_MARK);
    // The one decider, also for a switch that is off.
    assert_eq!(HooksTag::decide(false, true, Some(true)), HooksTag::Off);
    assert_eq!(
        HooksTag::decide(true, true, Some(false)),
        HooksTag::OnWithoutEvents
    );
    for locale in ["de", "en"] {
        let why = mimir_ui::text("hooks.not_set_up_yet", locale);
        assert!(!why.is_empty() && why != "hooks.not_set_up_yet", "{locale}");
    }

    // On the page: the state row and the overview row say it.
    let home = Home::new();
    let (page, cx, _events) = open(cx, home.setup());
    let mut view = vm(HostHooksForward::Up);
    view.file = Some(empty);
    with_hosts(&page, cx, vec![view]);
    let host = page.read_with(cx, |page, _| page.hosts()[0].clone());
    let three = hooks_page::three_switches_text(&host);
    assert!(three.contains("Report: on, no events"), "{three}");
    assert!(shown(cx, "hooks-host-0-state"));
}

/// This machine: where Mimir's own file and the user's hold none of
/// Mimir's reporting hooks, nothing can arrive however the core serves the
/// socket; once one of them holds them, events can.
#[test]
fn this_machine_without_mimirs_hooks_in_either_file_is_on_without_events() {
    let home = Home::new();
    // Neither file is there yet.
    assert_eq!(
        hooks_page::local_reporting_set_up(&home.setup()),
        Some(false)
    );
    put(&home.user_file(), r#"{"model": "opus"}"#);
    assert_eq!(
        hooks_page::local_reporting_set_up(&home.setup()),
        Some(false)
    );
    assert_eq!(
        HooksTag::decide(
            true,
            true,
            hooks_page::local_reporting_set_up(&home.setup())
        ),
        HooksTag::OnWithoutEvents
    );
    let hooks = add_recommended(&Value::Null, &home.command()).unwrap();
    put(&home.user_file(), &json!({ "hooks": hooks }).to_string());
    assert_eq!(
        hooks_page::local_reporting_set_up(&home.setup()),
        Some(true)
    );
    // Without the place of the hook nothing can be told.
    let unknown = HooksSetup {
        hook_program: None,
        ..home.setup()
    };
    assert_eq!(hooks_page::local_reporting_set_up(&unknown), None);
}

/// "Remove recommended hooks" is offered only where there is something to
/// remove.
#[gpui::test]
fn removing_is_not_offered_where_nothing_is_there_to_remove(cx: &mut TestAppContext) {
    let home = Home::new();
    put(&home.user_file(), r#"{"model": "opus"}"#);
    let (page, cx, _events) = open(cx, home.setup());
    assert!(shown(cx, "hooks-user-set-up"));
    assert!(
        !shown(cx, "hooks-user-remove"),
        "0 are on: nothing to remove"
    );
    assert!(
        !shown(cx, "hooks-mimir-remove"),
        "no file: nothing to remove"
    );
    assert!(!page.read_with(cx, |page, _| page.has_recommended(Which::User)));

    click(cx, "hooks-user-set-up");
    assert!(page.read_with(cx, |page, _| page.has_recommended(Which::User)));
    assert!(shown(cx, "hooks-user-remove"));
    assert!(!shown(cx, "hooks-mimir-remove"));
}

/// In a window of the usual size the notes stand under the content and are
/// read like prose: no wider than the prose of the other pages.
#[gpui::test]
fn the_notes_under_the_content_are_no_wider_than_prose(cx: &mut TestAppContext) {
    let home = Home::new();
    let (_page, cx, _events) = open(cx, home.setup());
    cx.simulate_resize(size(px(1200.), px(6000.)));
    cx.run_until_parked();
    assert!(!shown(cx, "hooks-rail"), "1200 is no wide window");
    let scale = cx.update(|window, _| mimir_ui::theme::scale(window));
    let most = hooks_page::PROSE_WIDTH * scale + 0.5;
    for number in 0..10 {
        let note = bounds_if_any(cx, &format!("hooks-note-{number}"))
            .unwrap_or_else(|| panic!("no note {number}"));
        assert!(
            f32::from(note.size.width) <= most,
            "note {number} is {:?} wide",
            note.size.width
        );
    }
}

/// Finding N11 of the fourth review: a host whose `timeout` does not take
/// `-k` makes every checked call ask. The page says so in its own sentence,
/// not as "does not reach Mimir" with what "Without Mimir" says (which on
/// an autonomous host would be no question at all).
#[test]
fn a_timeout_without_its_kill_option_on_the_host_is_named_on_the_page() {
    let checking = mimir_proto::HostChecking {
        profile: "p".into(),
        state: mimir_proto::CheckState::Unreachable,
        problem: Some(HostHooksProblem::DeadlineRefused),
        connected: true,
        checker: Some(HookSenderKind::Perl),
        agents: mimir_proto::ssh::HostAgents::Autonomous,
        mode: Default::default(),
        entry: Default::default(),
        // The core read the host, and the entry stands there as the profile
        // says: only then does the row speak of the way to Mimir (finding
        // HT-M1 of the review of 25 December 2026; with nothing read the
        // row says "not known").
        standing: mimir_proto::HostStanding {
            read: mimir_proto::HostFileRead::Read,
            checking: mimir_proto::PartStanding::AsWanted,
            ..Default::default()
        },
    };
    let (mark, said) = hooks_page::host_checking_text(&checking);
    assert_ne!(mark, ON_MARK);
    assert!(said.contains("-k"), "{said}");
    assert!(
        said.contains(&problem_text(HostHooksProblem::DeadlineRefused)),
        "{said}"
    );
    for key in [
        "hooks.host_problem_deadline_refused",
        "hooks.host_checking_deadline_refused",
    ] {
        for locale in ["de", "en"] {
            let text = mimir_ui::text(key, locale);
            assert!(
                text != key && !text.is_empty(),
                "{key} is missing in {locale}"
            );
        }
    }
    assert!(mimir_ui::text("hooks.host_problem_deadline_refused", "de").contains("-k"));
}

/// An entry of the checking hook whose program is not the installed one does
/// not count as checking, and the page says so where it says "on" (finding
/// J5 of the review of the judge, 24 December 2026).
///
/// Fails if the page goes by the entry in the file alone.
#[gpui::test]
fn a_checking_hook_whose_program_was_replaced_counts_as_off(cx: &mut TestAppContext) {
    use mimir_core::hook_program::HookProgram;

    let home = Home::new();
    let command = claude_hooks::check_command(&home.program());
    let hooks = claude_hooks::add_checking(&Value::Null, &command).unwrap();
    put(&home.user_file(), &json!({ "hooks": hooks }).to_string());
    let (page, cx, _events) = open(cx, home.setup());
    assert!(!shown(cx, "hooks-program-compared"), "nobody looked yet");

    for (program, fails) in [
        (HookProgram::AsInstalled, false),
        (HookProgram::NotRecorded, false),
        (HookProgram::Changed, true),
        (HookProgram::Missing, true),
        (HookProgram::Unreadable, true),
        (HookProgram::RecordUnreadable, true),
        (HookProgram::NotComparableYet, false),
    ] {
        page.update(cx, |page, cx| page.set_compared(program, false, cx));
        cx.run_until_parked();
        assert_eq!(shown(cx, "hooks-program-fails"), fails, "{program:?}");
        assert_eq!(shown(cx, "hooks-program-compared"), !fails, "{program:?}");
        assert_eq!(
            page.read_with(cx, |page, _| page.checks_here(Which::User)),
            !fails,
            "{program:?}"
        );
    }
}

/// Finding M3 of the review of 26 December 2026, for this machine: a
/// settings file that switches every hook off was shown as checking.
///
/// Fails if `checks_here` or the rows go by the entries alone.
#[gpui::test]
fn a_file_that_switches_its_hooks_off_checks_nothing(cx: &mut TestAppContext) {
    use mimir_core::hook_program::HookProgram;

    for (off, checks) in [(json!(true), false), (json!(false), true)] {
        let home = Home::new();
        let command = claude_hooks::check_command(&home.program());
        let hooks = claude_hooks::add_checking(&Value::Null, &command).unwrap();
        let reporting = claude_hooks::hook_command(&home.program());
        let hooks = claude_hooks::add_recommended(&hooks, &reporting).unwrap();
        let file = json!({ "hooks": hooks, "disableAllHooks": off });
        put(&home.user_file(), &file.to_string());
        let (page, cx, _events) = open(cx, home.setup());
        page.update(cx, |page, cx| {
            page.set_compared(HookProgram::AsInstalled, false, cx);
        });
        cx.run_until_parked();
        assert_eq!(
            page.read_with(cx, |page, _| page.checks_here(Which::User)),
            checks,
            "{off}"
        );
        assert_eq!(shown(cx, "hooks-user-switched-off"), !checks, "{off}");
    }
}

/// Block U1: the bar and the keys lead through the sections of this page too.
/// Fails when the bar is missing, or when Tab after a jump does not lead into
/// the section but goes on from the band.
#[gpui::test]
fn the_sections_are_reached_by_the_bar_and_the_keys(cx: &mut TestAppContext) {
    let home = Home::new();
    let (page, cx, events) = open(cx, home.setup());
    cx.simulate_resize(size(px(1000.), px(400.)));
    assert!(bounds_if_any(cx, "hooks-section-bar").is_some());
    cx.focus(&page);
    let before = bounds_if_any(cx, "hooks-user-section").unwrap();
    for _ in 0..6 {
        cx.simulate_keystrokes("ctrl-pagedown");
    }
    let there = bounds_if_any(cx, "hooks-user-section").unwrap();
    assert!(there.top() < before.top(), "{there:?}, before {before:?}");
    cx.simulate_keystrokes("tab");
    let after = bounds_if_any(cx, "hooks-user-section").unwrap();
    assert!(after.top() < before.top(), "{after:?}: back at the top");
    // One back from a jump is the last control before the section, which is
    // brought into view; without the jump it was the last one of the page.
    cx.simulate_keystrokes("ctrl-pageup ctrl-pagedown shift-tab");
    let back = bounds_if_any(cx, "hooks-user-section").unwrap();
    assert!(back.top() > there.top(), "{back:?}, after {there:?}");
    assert!(events.borrow().is_empty());
}
