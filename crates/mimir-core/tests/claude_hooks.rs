//! The hooks of Claude Code in its settings files: reading, the check of
//! their shape, Mimir's recommended set, and writing nothing but the
//! `hooks` member, with a backup and an entry in the audit log.
//!
//! Every file lives in a directory of the test's own; nothing here looks
//! at the real home directory.

use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use mimir_core::audit::{
    AuditEntry, AuditError, AuditLog, AuditOutcome, AuditSink, HOOK_ACTIONS, USER,
};
use mimir_core::claude_hooks::{
    self, action, add_handler, add_recommended, backup_path, edit_handler, hook_command, is_on,
    load, remove_handler, remove_recommended, replace_hooks, rows, save, settings_command,
    shell_word, status, validate, Change, EditError, FileState, HandlerEdit, Invalid, NewKind,
    Problem, ReadOnly, Request, SaveError, Saved, Seen, Which, RECOMMENDED_EVENTS,
};
use serde_json::{json, Value};

const HOOK: &str = "/opt/mimir/bin/mimir-hook";
const TIME: u64 = 1_797_638_400_000;

/// Keeps every entry it is given.
#[derive(Default)]
struct Recorder(Mutex<Vec<AuditEntry>>);

impl AuditSink for Recorder {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        self.0.lock().unwrap().push(entry.clone());
        Ok(())
    }
}

impl Recorder {
    fn entries(&self) -> Vec<AuditEntry> {
        self.0.lock().unwrap().clone()
    }
}

/// A log that cannot be written.
struct Broken;

impl AuditSink for Broken {
    fn record(&self, _entry: &AuditEntry) -> Result<(), AuditError> {
        Err(AuditError)
    }
}

fn request(which: Which, change: Change) -> Request {
    Request {
        which,
        change,
        time: TIME,
    }
}

/// A directory of the test's own and the settings file in it.
fn place() -> (tempfile::TempDir, PathBuf) {
    let outer = tempfile::tempdir().unwrap();
    let file = outer.path().join(".claude").join("settings.json");
    (outer, file)
}

fn put(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn parsed(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap()
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

// The scanner: only the `hooks` member changes, every other byte stays.

#[test]
fn replacing_the_hooks_keeps_every_other_byte_also_with_braces_and_quotes_in_strings() {
    let before = "{\n  // no comments in JSON\n}";
    assert!(replace_hooks(before.as_bytes(), &json!({})).is_err());

    let head = "{\n    \"model\": \"a \\\"quoted\\\" } { [ ] word\",\n    \"hooks\": ";
    let old_hooks = "{\"Stop\": [{\"hooks\": [{\"type\": \"command\", \"command\": \"echo }\"}]}]}";
    let tail =
        ",\n    \"env\": {\"A\": \"\\\\\", \"B\": \"{[\"},\n    \"n\": [1, 2.5e3, true, null]\n}\n";
    let file = format!("{head}{old_hooks}{tail}");
    let new_hooks = json!({"Stop": [{"hooks": [{"type": "command", "command": "true"}]}]});

    let written = replace_hooks(file.as_bytes(), &new_hooks)
        .unwrap()
        .expect("the hooks are new");
    let written = String::from_utf8(written).unwrap();

    assert!(written.starts_with(head), "{written}");
    assert!(written.ends_with(tail), "{written}");
    let value = parsed(written.as_bytes());
    assert_eq!(value["hooks"], new_hooks);
    assert_eq!(value["model"], json!("a \"quoted\" } { [ ] word"));
    assert_eq!(value["env"], json!({"A": "\\", "B": "{["}));
    // Set in at the indentation of its member.
    assert!(written.contains("\n    }"), "{written}");
}

#[test]
fn hooks_are_added_before_the_closing_brace_with_and_without_other_members() {
    let new_hooks = json!({"Stop": [{"hooks": [{"type": "command", "command": "true"}]}]});

    // Behind the last member, with a comma, and the end of the file as it
    // was.
    let file = "{\n  \"model\": \"opus\",\n  \"env\": {\"X\": \"1\"}\n}\n";
    let written = replace_hooks(file.as_bytes(), &new_hooks).unwrap().unwrap();
    let written = String::from_utf8(written).unwrap();
    assert!(
        written.starts_with("{\n  \"model\": \"opus\",\n  \"env\": {\"X\": \"1\"},\n  \"hooks\": "),
        "{written}"
    );
    assert!(written.ends_with("\n}\n"), "{written}");
    let value = parsed(written.as_bytes());
    assert_eq!(value["hooks"], new_hooks);
    assert_eq!(value["model"], json!("opus"));

    // Into an empty object.
    for empty in ["{}", "{ }\n", "\n{\n}\n"] {
        let written = replace_hooks(empty.as_bytes(), &new_hooks)
            .unwrap()
            .unwrap();
        let value = parsed(&written);
        assert_eq!(value, json!({"hooks": new_hooks}), "{empty}");
    }
}

#[test]
fn empty_hooks_remove_the_member_wherever_it_stands() {
    let gone = json!({});
    // The first of three, the middle one, the last one, the only one.
    let cases = [
        (
            "{\"hooks\": {\"Stop\": []}, \"a\": 1, \"b\": 2}",
            json!({"a": 1, "b": 2}),
        ),
        (
            "{\"a\": 1, \"hooks\": {\"x\": \"}\"}, \"b\": 2}",
            json!({"a": 1, "b": 2}),
        ),
        ("{\n  \"a\": 1,\n  \"hooks\": {}\n}\n", json!({"a": 1})),
        ("{\"hooks\": {\"Stop\": []}}", json!({})),
    ];
    for (file, expected) in cases {
        // An empty `hooks: {}` that is there already counts as none.
        let result = replace_hooks(file.as_bytes(), &gone).unwrap();
        match result {
            Some(written) => assert_eq!(parsed(&written), expected, "{file}"),
            None => assert_eq!(parsed(file.as_bytes())["hooks"], json!({}), "{file}"),
        }
    }
    // The bytes before the removed member stay.
    let written = replace_hooks(
        b"{\n  \"a\": 1,\n  \"hooks\": {\"S\": []}\n}\n",
        &Value::Null,
    )
    .unwrap()
    .unwrap();
    assert_eq!(String::from_utf8(written).unwrap(), "{\n  \"a\": 1\n}\n");
}

#[test]
fn a_name_with_an_escape_is_the_member_it_stands_for_and_two_of_them_are_refused() {
    let new_hooks = json!({"Stop": []});
    let escaped = "{\"hoo\\u006bs\": {}, \"a\": 1}";
    let written = replace_hooks(escaped.as_bytes(), &new_hooks)
        .unwrap()
        .unwrap();
    assert_eq!(parsed(&written), json!({"hooks": new_hooks, "a": 1}));

    // Which of two would Claude Code take? Mimir does not guess.
    let twice = "{\"hooks\": {}, \"hooks\": {\"Stop\": []}}";
    assert_eq!(
        replace_hooks(twice.as_bytes(), &json!({"Stop": [{"hooks": []}]})),
        Err(SaveError::Ambiguous)
    );
}

#[test]
fn the_same_hooks_change_nothing() {
    let file =
        "{\"hooks\": {\"Stop\": [{\"hooks\": [{\"type\": \"command\", \"command\": \"x\"}]}]}}";
    let same = parsed(file.as_bytes())["hooks"].clone();
    assert_eq!(replace_hooks(file.as_bytes(), &same), Ok(None));
    assert_eq!(replace_hooks(b"{\"a\": 1}", &Value::Null), Ok(None));
    assert_eq!(replace_hooks(b"{\"a\": 1}", &json!({})), Ok(None));
}

// The check of the shape.

#[test]
fn the_documented_shape_passes_and_what_mimir_does_not_know_is_marked_not_refused() {
    let hooks = json!({
        "PreToolUse": [
            {"matcher": "Bash", "hooks": [
                {"type": "command", "command": "guard", "timeout": 10, "onFailure": "block"}
            ]}
        ],
        "TeammateIdle": [
            {"hooks": [{"type": "http", "url": "http://127.0.0.1:9/x", "colour": "blue"}]}
        ],
        "Stop": [{"hooks": [{"type": "mystery"}]}]
    });
    let found = validate(&hooks);
    assert!(!claude_hooks::has_errors(&found), "{found:?}");
    let problems: Vec<&Problem> = found.iter().map(|finding| &finding.problem).collect();
    assert!(problems.contains(&&Problem::UnknownEvent));
    assert!(problems.contains(&&Problem::UnknownField("colour".to_owned())));
    assert!(problems.contains(&&Problem::UnknownType("mystery".to_owned())));
    assert!(validate(&Value::Null).is_empty());
}

#[test]
fn wrong_types_are_errors_with_their_place() {
    let cases = [
        (json!([]), Problem::HooksNotObject),
        (json!({"Stop": {}}), Problem::EventNotArray),
        (json!({"Stop": ["x"]}), Problem::GroupNotObject),
        (
            json!({"Stop": [{"matcher": 3, "hooks": []}]}),
            Problem::MatcherNotString,
        ),
        (
            json!({"Stop": [{"matcher": "x"}]}),
            Problem::HandlersMissing,
        ),
        (json!({"Stop": [{"hooks": {}}]}), Problem::HandlersNotArray),
        (json!({"Stop": [{"hooks": [1]}]}), Problem::HandlerNotObject),
        (
            json!({"Stop": [{"hooks": [{"command": "x"}]}]}),
            Problem::TypeMissing,
        ),
        (
            json!({"Stop": [{"hooks": [{"type": "command"}]}]}),
            Problem::CommandMissing,
        ),
        (
            json!({"Stop": [{"hooks": [{"type": "command", "command": " "}]}]}),
            Problem::CommandMissing,
        ),
        (
            json!({"Stop": [{"hooks": [{"type": "http", "url": 5}]}]}),
            Problem::UrlMissing,
        ),
        (
            json!({"Stop": [{"hooks": [{"type": "command", "command": "x", "timeout": 0}]}]}),
            Problem::TimeoutInvalid,
        ),
        (
            json!({"Stop": [{"hooks": [{"type": "command", "command": "x", "timeout": "5"}]}]}),
            Problem::TimeoutInvalid,
        ),
    ];
    for (hooks, problem) in cases {
        let found = validate(&hooks);
        assert!(claude_hooks::has_errors(&found), "{hooks}");
        assert!(
            found
                .iter()
                .any(|finding| finding.problem == problem && problem.is_error()),
            "{hooks}: {found:?}"
        );
    }
    let found = validate(&json!({"Stop": [{"hooks": [{"type": "command", "command": "x"}, 7]}]}));
    let place = found
        .iter()
        .find(|finding| finding.problem == Problem::HandlerNotObject);
    let place = place.expect("the second handler");
    assert_eq!(place.event.as_deref(), Some("Stop"));
    assert_eq!((place.group, place.handler), (Some(0), Some(1)));
}

#[test]
fn every_hook_is_a_row_and_nothing_of_the_file_is_left_out() {
    let hooks = json!({
        "PreToolUse": [
            {"matcher": "Bash", "hooks": [
                {"type": "command", "command": "guard", "timeout": 10, "onFailure": "block"},
                {"type": "http", "url": "http://127.0.0.1:9/x"}
            ]}
        ],
        "Stop": {"broken": true}
    });
    let rows = rows(&hooks);
    assert_eq!(rows.len(), 3, "{rows:?}");
    let guard = &rows[0];
    assert_eq!(guard.event, "PreToolUse");
    assert_eq!((guard.group, guard.handler), (Some(0), Some(0)));
    assert_eq!(guard.matcher.as_deref(), Some("Bash"));
    assert_eq!(guard.kind.as_deref(), Some("command"));
    assert_eq!(guard.target.as_deref(), Some("guard"));
    assert_eq!(guard.timeout.as_deref(), Some("10"));
    assert_eq!(guard.other, r#"{"onFailure":"block"}"#);
    assert_eq!(rows[1].target.as_deref(), Some("http://127.0.0.1:9/x"));
    assert_eq!(rows[1].other, "");
    assert_eq!(rows[2].event, "Stop");
    assert!(!rows[2].is_handler());
    assert_eq!(rows[2].other, r#"{"broken":true}"#);
}

// Editing.

#[test]
fn editing_a_handler_changes_that_handler_and_a_new_matcher_takes_it_out_of_its_group() {
    let hooks = json!({
        "PreToolUse": [
            {"matcher": "Bash", "hooks": [
                {"type": "command", "command": "one", "timeout": 3},
                {"type": "command", "command": "two"}
            ]}
        ]
    });
    let edit = HandlerEdit {
        matcher: "Bash".to_owned(),
        target: "  uno ".to_owned(),
        timeout: String::new(),
    };
    let edited = edit_handler(&hooks, "PreToolUse", 0, 0, &edit).unwrap();
    assert_eq!(
        edited,
        json!({"PreToolUse": [{"matcher": "Bash", "hooks": [
            {"type": "command", "command": "uno"},
            {"type": "command", "command": "two"}
        ]}]})
    );

    let moved = HandlerEdit {
        matcher: "Edit".to_owned(),
        target: "two".to_owned(),
        timeout: "2.5".to_owned(),
    };
    let edited = edit_handler(&hooks, "PreToolUse", 0, 1, &moved).unwrap();
    assert_eq!(
        edited,
        json!({"PreToolUse": [
            {"matcher": "Bash", "hooks": [{"type": "command", "command": "one", "timeout": 3}]},
            {"matcher": "Edit", "hooks": [{"type": "command", "command": "two", "timeout": 2.5}]}
        ]})
    );

    let wrong = HandlerEdit {
        timeout: "soon".to_owned(),
        ..moved.clone()
    };
    assert_eq!(
        edit_handler(&hooks, "PreToolUse", 0, 1, &wrong),
        Err(EditError::TimeoutInvalid)
    );
    let empty = HandlerEdit {
        target: " ".to_owned(),
        ..moved.clone()
    };
    assert_eq!(
        edit_handler(&hooks, "PreToolUse", 0, 1, &empty),
        Err(EditError::TargetEmpty)
    );
    assert_eq!(
        edit_handler(&hooks, "Stop", 0, 0, &moved),
        Err(EditError::NoSuchHook)
    );
}

#[test]
fn removing_and_adding_handlers_leaves_the_others_alone() {
    let hooks = json!({
        "Stop": [{"hooks": [{"type": "command", "command": "a"}]}],
        "PreToolUse": [{"hooks": [{"type": "command", "command": "b"}]}]
    });
    let removed = remove_handler(&hooks, "Stop", 0, 0).unwrap();
    assert_eq!(
        removed,
        json!({"PreToolUse": [{"hooks": [{"type": "command", "command": "b"}]}]})
    );

    let edit = HandlerEdit {
        matcher: String::new(),
        target: "http://127.0.0.1:7/h".to_owned(),
        timeout: "4".to_owned(),
    };
    let added = add_handler(&Value::Null, "Notification", NewKind::Http, &edit).unwrap();
    assert_eq!(
        added,
        json!({"Notification": [{"hooks": [{"type": "http", "url": "http://127.0.0.1:7/h", "timeout": 4}]}]})
    );
}

// Mimir's recommended set.

#[test]
fn the_recommended_set_is_added_exactly_once_and_removed_exactly() {
    let command = hook_command(Path::new(HOOK));
    let other = json!({"type": "command", "command": "keep-me"});
    let hooks = json!({
        "Stop": [{"hooks": [other.clone()]}],
        "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": command}]}]
    });
    // A hook of Mimir's that runs only for one tool does not count as on.
    assert!(!is_on(&hooks, "PreToolUse", &command));
    assert!(status(&hooks, &command).iter().all(|(_, on)| !on));

    let added = add_recommended(&hooks, &command).unwrap();
    assert!(status(&added, &command).iter().all(|(_, on)| *on));
    assert_eq!(
        add_recommended(&added, &command).unwrap(),
        added,
        "idempotent"
    );
    for event in RECOMMENDED_EVENTS {
        let groups = added[event].as_array().unwrap();
        let own = groups
            .iter()
            .filter(|group| group.get("matcher").is_none())
            .filter(|group| {
                group["hooks"] == json!([{"type": "command", "command": command, "timeout": 5}])
            })
            .count();
        assert_eq!(own, 1, "{event}");
    }
    // The other hook is still there, and PreCompact is not touched.
    assert_eq!(added["Stop"][0]["hooks"][0], other);
    assert!(added.get("PreCompact").is_none());

    let removed = remove_recommended(&added, &command);
    // Every handler of Mimir's went, also the one with a matcher; what
    // else was there stays.
    assert_eq!(removed, json!({"Stop": [{"hooks": [other]}]}));
    assert_eq!(remove_recommended(&removed, &command), removed);

    // A group that holds another handler beside Mimir's keeps it.
    let shared = json!({"Stop": [{"hooks": [
        {"type": "command", "command": command},
        {"type": "command", "command": "keep-me"}
    ]}]});
    assert_eq!(
        remove_recommended(&shared, &command),
        json!({"Stop": [{"hooks": [{"type": "command", "command": "keep-me"}]}]})
    );
}

#[test]
fn the_hook_command_and_the_settings_command_are_words_of_the_shell() {
    assert_eq!(shell_word("/opt/mimir/mimir-hook"), "/opt/mimir/mimir-hook");
    assert_eq!(shell_word("/my dir/it's"), r"'/my dir/it'\''s'");
    assert_eq!(shell_word(""), "''");
    assert_eq!(
        settings_command(Path::new(
            "/home/a b/.local/share/mimir-rs/claude/settings.json"
        )),
        "claude --settings '/home/a b/.local/share/mimir-rs/claude/settings.json'"
    );
    assert_eq!(
        claude_hooks::hook_program_path(Path::new("/opt/mimir/bin/mimir")),
        Some(PathBuf::from("/opt/mimir/bin/mimir-hook"))
    );
}

// Reading.

#[test]
fn a_missing_file_has_no_hooks_and_an_invalid_one_says_why() {
    let (_outer, file) = place();
    let loaded = load(&file);
    assert_eq!(loaded.state, FileState::Missing);
    assert_eq!(loaded.hooks, Value::Null);
    assert!(loaded.writable());

    put(&file, "[1, 2]");
    assert_eq!(load(&file).state, FileState::Invalid(Invalid::NotObject));
    put(&file, "{\"a\": ");
    assert!(matches!(
        load(&file).state,
        FileState::Invalid(Invalid::NotJson { .. })
    ));
    assert!(!load(&file).writable());
    let large = format!("{{\"a\": \"{}\"}}", "x".repeat(1 << 20));
    put(&file, &large);
    assert_eq!(load(&file).state, FileState::Invalid(Invalid::TooLarge));

    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert_eq!(
        load(&file).state,
        FileState::Invalid(Invalid::NotRegularFile)
    );
}

#[test]
fn a_file_is_read_whole_with_hooks_that_are_not_mimirs() {
    let (_outer, file) = place();
    put(
        &file,
        r#"{"model": "x", "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "mine"}]}]}}"#,
    );
    let loaded = load(&file);
    assert_eq!(loaded.state, FileState::Valid);
    assert_eq!(
        loaded.hooks,
        json!({"Stop": [{"hooks": [{"type": "command", "command": "mine"}]}]})
    );
    assert_eq!(
        loaded.seen.bytes(),
        Some(fs::read(&file).unwrap().as_slice())
    );
}

// Writing.

#[test]
fn saving_writes_only_the_hooks_keeps_a_backup_and_logs_one_entry() {
    let (_outer, file) = place();
    let original = "{\n  \"model\": \"opus\",\n  \"permissions\": {\"allow\": [\"Bash(ls)\"]}\n}\n";
    put(&file, original);
    fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
    let loaded = load(&file);
    let command = hook_command(Path::new(HOOK));
    let hooks = add_recommended(&loaded.hooks, &command).unwrap();
    let log = Recorder::default();

    let saved = save(
        &file,
        &loaded.seen,
        &hooks,
        request(Which::User, Change::RecommendedOn),
        &log,
    );

    assert_eq!(saved, Ok(Saved::Written));
    let written = fs::read_to_string(&file).unwrap();
    assert!(
        written.starts_with("{\n  \"model\": \"opus\",\n  \"permissions\": {\"allow\": [\"Bash(ls)\"]},\n  \"hooks\": "),
        "{written}"
    );
    assert_eq!(parsed(written.as_bytes())["hooks"], hooks);
    // The file keeps its mode; the backup is the old file, for its owner.
    assert_eq!(mode(&file), 0o640);
    let backup = backup_path(&file);
    assert_eq!(fs::read_to_string(&backup).unwrap(), original);
    assert_eq!(mode(&backup), 0o600);
    // One entry, of the user in the window, with its word.
    let entries = log.entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].role, USER);
    assert_eq!(entries[0].client, "window");
    assert_eq!(entries[0].tool, "hooks_user_recommended_on");
    assert_eq!(entries[0].outcome, AuditOutcome::Done);
    assert_eq!(entries[0].time, TIME);
    // No temporary file is left behind.
    let names: Vec<String> = fs::read_dir(file.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");

    // The same once more is no change: nothing written, nothing logged.
    let again = load(&file);
    let same = save(
        &file,
        &again.seen,
        &hooks,
        request(Which::User, Change::RecommendedOn),
        &log,
    );
    assert_eq!(same, Ok(Saved::Unchanged));
    assert_eq!(log.entries().len(), 1);
}

/// Finding M10 of the council, on this machine.
#[test]
fn the_backup_from_before_mimir_stays_when_a_file_with_its_entries_is_written() {
    let (_outer, file) = place();
    let original = "{ \"model\" : \"opus\" }\n";
    put(&file, original);
    let backup = backup_path(&file);
    let log = Recorder::default();
    let write = |hooks: &Value| {
        let seen = load(&file).seen;
        let saved = save(
            &file,
            &seen,
            hooks,
            request(Which::User, Change::Written),
            &log,
        );
        assert_eq!(saved, Ok(Saved::Written));
    };
    let ours = add_recommended(&Value::Null, &hook_command(Path::new(HOOK))).unwrap();
    write(&ours);
    assert_eq!(fs::read_to_string(&backup).unwrap(), original);
    // A second write, over a file that has Mimir's entries.
    let mut more = ours.clone();
    more["Stop"]
        .as_array_mut()
        .unwrap()
        .push(json!({"hooks": [{"type": "command", "command": "mine"}]}));
    write(&more);
    assert_eq!(fs::read_to_string(&backup).unwrap(), original);
    // Without entries of Mimir's the file is the user's again, and the next
    // write keeps that one.
    let mine = json!({"Stop": [{"hooks": [{"type": "command", "command": "mine"}]}]});
    write(&mine);
    assert_eq!(fs::read_to_string(&backup).unwrap(), original);
    let users = fs::read_to_string(&file).unwrap();
    write(&ours);
    assert_eq!(fs::read_to_string(&backup).unwrap(), users);
}

/// A log during whose entry another program writes the file.
struct Meanwhile(PathBuf, Recorder);

impl AuditSink for Meanwhile {
    fn record(&self, entry: &AuditEntry) -> Result<(), AuditError> {
        fs::write(&self.0, "{\"model\":\"sonnet\"}").map_err(|_| AuditError)?;
        self.1.record(entry)
    }
}

/// Finding M16 of the council, on this machine: what Claude Code writes
/// into the file while Mimir prepares the new one is not lost. And the log,
/// which had the entry already, says that nothing came of it: fails if
/// `write_uncounted` returns past the second entry.
#[test]
fn a_file_that_changes_while_the_new_one_is_prepared_is_not_overwritten() {
    let (_outer, file) = place();
    put(&file, "{\"model\":\"opus\"}");
    let loaded = load(&file);
    let hooks = add_recommended(&loaded.hooks, &hook_command(Path::new(HOOK))).unwrap();
    let log = Meanwhile(file.clone(), Recorder::default());

    let saved = save(
        &file,
        &loaded.seen,
        &hooks,
        request(Which::User, Change::RecommendedOn),
        &log,
    );

    assert_eq!(saved, Err(SaveError::Changed));
    let said: Vec<_> = log
        .1
        .entries()
        .into_iter()
        .map(|entry| (entry.tool, entry.outcome))
        .collect();
    let word = "hooks_user_recommended_on";
    let failed = AuditOutcome::Refused(mimir_proto::control::RefusalCode::Busy);
    assert_eq!(said, [(word, AuditOutcome::Done), (word, failed)]);
    assert_eq!(fs::read_to_string(&file).unwrap(), "{\"model\":\"sonnet\"}");
    // Neither a backup nor a temporary file is left.
    assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);
}

#[test]
fn a_new_file_is_made_for_its_owner_alone_in_a_directory_for_its_owner_alone() {
    let outer = tempfile::tempdir().unwrap();
    let file = claude_hooks::mimir_settings_path(outer.path());
    let command = hook_command(Path::new(HOOK));
    let hooks = add_recommended(&Value::Null, &command).unwrap();
    let log = Recorder::default();

    let saved = save(
        &file,
        &Seen::missing(),
        &hooks,
        request(Which::Mimir, Change::RecommendedOn),
        &log,
    );

    assert_eq!(saved, Ok(Saved::Written));
    assert_eq!(mode(&file), 0o600);
    assert_eq!(mode(file.parent().unwrap()), 0o700);
    assert_eq!(parsed(&fs::read(&file).unwrap()), json!({"hooks": hooks}));
    assert!(!backup_path(&file).exists(), "there was nothing to back up");
    assert_eq!(log.entries()[0].tool, "hooks_mimir_recommended_on");
}

#[test]
fn a_file_that_changed_since_it_was_read_is_not_written() {
    let (_outer, file) = place();
    put(&file, "{\"a\": 1}");
    let loaded = load(&file);
    put(&file, "{\"a\": 2}");
    let log = Recorder::default();
    let hooks = json!({"Stop": [{"hooks": [{"type": "command", "command": "x"}]}]});

    let saved = save(
        &file,
        &loaded.seen,
        &hooks,
        request(Which::User, Change::Written),
        &log,
    );

    assert_eq!(saved, Err(SaveError::Changed));
    assert_eq!(fs::read_to_string(&file).unwrap(), "{\"a\": 2}");
    assert!(log.entries().is_empty());
    // A file that appeared since it was read as missing, too.
    let (_other, fresh) = place();
    put(&fresh, "{}");
    assert_eq!(
        save(
            &fresh,
            &Seen::missing(),
            &hooks,
            request(Which::User, Change::Written),
            &log
        ),
        Err(SaveError::Changed)
    );
}

#[test]
fn links_invalid_files_and_invalid_hooks_are_never_written() {
    let (outer, file) = place();
    let hooks = json!({"Stop": [{"hooks": [{"type": "command", "command": "x"}]}]});
    let log = Recorder::default();

    // A link, as a dotfile manager makes it.
    let real = outer.path().join("dotfiles-settings.json");
    fs::write(&real, "{}").unwrap();
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    symlink(&real, &file).unwrap();
    let loaded = load(&file);
    assert_eq!(loaded.read_only, Some(ReadOnly::Link));
    assert_eq!(loaded.state, FileState::Valid);
    assert!(!loaded.writable());
    assert_eq!(
        save(
            &file,
            &loaded.seen,
            &hooks,
            request(Which::User, Change::Written),
            &log
        ),
        Err(SaveError::ReadOnly(ReadOnly::Link))
    );
    assert_eq!(fs::read_to_string(&real).unwrap(), "{}");
    fs::remove_file(&file).unwrap();

    // A file that is no JSON object.
    put(&file, "not json");
    let loaded = load(&file);
    assert!(matches!(
        save(
            &file,
            &loaded.seen,
            &hooks,
            request(Which::User, Change::Written),
            &log
        ),
        Err(SaveError::FileInvalid(Invalid::NotJson { .. }))
    ));
    assert_eq!(fs::read_to_string(&file).unwrap(), "not json");

    // Hooks of the wrong shape.
    put(&file, "{}");
    let loaded = load(&file);
    let wrong = json!({"Stop": [{"hooks": [{"type": "command"}]}]});
    assert!(matches!(
        save(
            &file,
            &loaded.seen,
            &wrong,
            request(Which::User, Change::Written),
            &log
        ),
        Err(SaveError::Invalid(_))
    ));
    assert_eq!(fs::read_to_string(&file).unwrap(), "{}");
    assert!(log.entries().is_empty());
    assert!(!backup_path(&file).exists());
}

#[test]
fn without_an_entry_in_the_log_nothing_is_written() {
    let (_outer, file) = place();
    put(&file, "{\"a\": 1}");
    let loaded = load(&file);
    let hooks = json!({"Stop": [{"hooks": [{"type": "command", "command": "x"}]}]});

    let saved = save(
        &file,
        &loaded.seen,
        &hooks,
        request(Which::User, Change::Written),
        &Broken,
    );

    assert_eq!(saved, Err(SaveError::Audit));
    assert_eq!(fs::read_to_string(&file).unwrap(), "{\"a\": 1}");
    assert!(!backup_path(&file).exists());
    let names: Vec<_> = fs::read_dir(file.parent().unwrap()).unwrap().collect();
    assert_eq!(names.len(), 1, "no temporary file is left");
}

#[test]
fn the_audit_log_takes_and_returns_every_word_of_a_write_of_hooks() {
    let outer = tempfile::tempdir().unwrap();
    let log = AuditLog::open(&outer.path().join("audit")).unwrap();
    let mut words = Vec::new();
    for which in [Which::User, Which::Mimir] {
        for change in [
            Change::Written,
            Change::RecommendedOn,
            Change::RecommendedOff,
        ] {
            words.push(action(which, change));
        }
    }
    words.sort_unstable();
    let mut listed = HOOK_ACTIONS.to_vec();
    listed.sort_unstable();
    assert_eq!(words, listed);

    let file = claude_hooks::mimir_settings_path(outer.path());
    let command = hook_command(Path::new(HOOK));
    let hooks = add_recommended(&Value::Null, &command).unwrap();
    let saved = save(
        &file,
        &Seen::missing(),
        &hooks,
        request(Which::Mimir, Change::RecommendedOn),
        &log,
    );
    assert_eq!(saved, Ok(Saved::Written));
    let read = log.recent(10).unwrap();
    assert_eq!(read.entries.len(), 1);
    assert_eq!(read.entries[0].role, "user");
    assert_eq!(read.entries[0].tool, "hooks_mimir_recommended_on");

    // No AI client may use these words.
    let by_client = AuditEntry {
        time: TIME,
        role: "mcp",
        client: "claude-code".to_owned(),
        tool: "hooks_user_written",
        level: None,
        pane: None,
        profile: None,
        key: None,
        size: None,
        address: None,
        allowed_by: None,
        named: false,
        outcome: AuditOutcome::Done,
        local_port: None,
        remote_port: None,
        ssh_key: None,
    };
    assert!(log.record(&by_client).is_err());
}

// No AI reaches the hooks.

/// Whether a source file (by its place below `crates/`) is part of the
/// control interface: the gate with all its modules, the server in front
/// of it, the MCP side, and the messages. By directory, so that a module
/// the gate is split into is read as well.
fn is_of_the_control_interface(name: &str) -> bool {
    [
        "mimir-core/src/access",
        "mimir-core/src/access_server",
        "mimir-core/src/mcp",
        "mimir-proto/src/control",
    ]
    .iter()
    .any(|part| {
        name.strip_prefix(part)
            .is_some_and(|rest| rest == ".rs" || rest.starts_with('/'))
    })
}

/// The modules of the core the code of the control interface names
/// (`crate::…`) and may name. None of them holds the hooks of Claude Code
/// or of a host, the checking hook, the record of the agents, the vault or
/// a key. A module more is a decision: it is added here with its reason.
///
/// `limits`: what the user restricted for clients, in the vault beside the
/// entries of before. The gate is its one caller; no tool lifts anything in it
/// (`crate::access::Gate::gives` alone does, by a click in the window).
///
/// Four with the keys per AI client. `client_keys`: what is kept of the
/// clients (a digest, never the key), and the file a new key is written to;
/// no tool makes, changes or lists one. `lineage`, `plain_file` and
/// `installed`: which program a client was started by, and the digest of that
/// file, for the pin.
///
/// Three with the settings presets, which the user alone applies in the window.
/// `presets`: what each one is made of, and the comparison. `record_level` and
/// `vault_lock` hold neither the record nor the vault: how much is recorded and
/// after what time the vault locks, read to say whether a preset still holds;
/// nothing there is set by the gate.
const MODULES_OF_THE_GATE: [&str; 22] = [
    // The kind and the number of an error of the system, and nothing else: why a
    // yes could not be written.
    "trouble",
    "access",
    "audit",
    "client_keys",
    "command",
    "forge",
    "host_sessions",
    "installed",
    "instance",
    "limits",
    "lineage",
    "pace",
    "pane_name",
    "plain_file",
    "presets",
    "profiles",
    "record_level",
    "seal",
    "sets",
    "store",
    "tmux",
    "vault_lock",
];

/// The files of the gate that keep the user's bar lists and the mode of this
/// machine: rights, sealed like the others, which the window changes. The
/// third one says whether the list an entry names stands, for both ways of
/// giving that mode; it reads and changes nothing itself.
const FILES_OF_THE_BARS: [&str; 3] = [
    "mimir-core/src/access/bars.rs",
    "mimir-core/src/access/local_mode.rs",
    "mimir-core/src/access/named_list.rs",
];

/// Those, the two that seal, confirm and lower entries of every kind, the one
/// every yes is written in, and the one that takes them over into the register.
/// And the one that lists what is restricted for the page, which only reads.
const MAY_NAME_THE_BARS: [&str; 8] = [
    FILES_OF_THE_BARS[0],
    FILES_OF_THE_BARS[1],
    FILES_OF_THE_BARS[2],
    "mimir-core/src/access.rs",
    "mimir-core/src/access/limits.rs",
    "mimir-core/src/access/lowered.rs",
    "mimir-core/src/access/restrictions.rs",
    "mimir-core/src/access/yes.rs",
];

/// The functions in them that take a rule out or have the hook ask less.
const GIVES_WITH_THE_BARS: [&str; 4] = [
    "remove_bar_rule",
    "remove_bar_list",
    "name_bar_list",
    "local_hook_only_bar",
];

/// No tool has a name about hooks, and no file of the control interface
/// names what sets hooks up, checks with them or keeps their record, or
/// any module of the core beyond [`MODULES_OF_THE_GATE`].
///
/// The files are every production file of the gate, of its server, of the
/// MCP side and of the messages, found by directory
/// (`mimir_testkit::sources`), with a floor. Before, three files were read
/// by name: `src/access/*.rs` (seven files) was not, so a tool handled in
/// `src/access/sets.rs` could have called the hooks unseen (findings TQ-3
/// and TQ-5), and a split of `access.rs` would have left nearly nothing.
///
/// What a tool does once the window carries it out is swept by behaviour
/// in `mimir-ui/tests/workspace_tool_sweep.rs`
/// (`no_tool_the_window_carries_out_asks_the_core_for_what_no_tool_may_reach`).
///
/// Fails if a file of the control interface reaches the hooks: for example
/// with `let _ = crate::claude_hooks::settings_path;` or
/// `use crate::remote_hooks;` in `src/access/sets.rs`.
#[test]
fn no_tool_of_the_control_interface_reads_or_changes_hooks() {
    use mimir_testkit::sources::{production_sources, AtLeast};

    for name in mimir_proto::control::Tool::NAMES {
        assert!(!name.contains("hook"), "{name}");
        assert!(!name.contains("settings"), "{name}");
    }
    let all = production_sources(
        &["mimir-core", "mimir-proto"],
        AtLeast {
            files: 100,
            bytes: 1_200_000,
        },
    );
    let sources: Vec<_> = all
        .iter()
        .filter(|source| is_of_the_control_interface(&source.name))
        .collect();
    // The gate and its seven modules, the server, the MCP side and the
    // messages were eleven files with 265 kB of code when this was
    // written.
    let code: usize = sources
        .iter()
        .map(|source| {
            source
                .code
                .bytes()
                .filter(|byte| !byte.is_ascii_whitespace())
                .count()
        })
        .sum();
    assert!(
        sources.len() >= 10 && code >= 240_000,
        "the control interface was not read whole: {} files, {code} bytes",
        sources.len()
    );
    for part in ["mimir-core/src/access", "mimir-proto/src/control"] {
        assert!(
            sources.iter().any(|source| source.name.starts_with(part)),
            "{part} was not read"
        );
    }
    // A module of the core the gate names is one it may name.
    for source in sources
        .iter()
        .filter(|source| source.name.starts_with("mimir-core/"))
    {
        for (at, _) in source.code.match_indices("crate::") {
            let named: String = source.code[at + "crate::".len()..]
                .chars()
                .take_while(|letter| letter.is_ascii_alphanumeric() || *letter == '_')
                .collect();
            let of_the_bars = named == "bar_sets" && MAY_NAME_THE_BARS.contains(&&*source.name);
            // The place of the entries, whether it opens or not: only where
            // the gate is given it.
            let of_the_place =
                named == "data_place" && source.name == "mimir-core/src/access/place.rs";
            // Whether the program at the other end runs inside an isolated
            // pane: only the server asks, before the gate hears of a client,
            // and all it can do with the answer is turn it away.
            let of_the_peer =
                named == "peer_lineage" && source.name == "mimir-core/src/access_server.rs";
            // Who is at the other end where the outer process of a box connected
            // for a program in it: the server believes it or not, and the pin
            // of a client is held against that program.
            let of_the_arrival = named == "arrived"
                && [
                    "mimir-core/src/access_server.rs",
                    "mimir-core/src/access/clients/peer.rs",
                ]
                .contains(&&*source.name);
            // Whether another window has isolated a session: read before every
            // call, and it only ever holds more back.
            let of_the_isolation = ["isolated_panes", "record_clock"].contains(&named.as_str())
                && source.name == "mimir-core/src/access/elsewhere.rs";
            // What lets a text go to an agent until the user takes it back: a
            // flag and nothing else. The gate gives it and ends it; where a
            // call is carried out it is ended when the client goes (finding
            // M2 of the review of `d5067bfd..52146341`).
            let of_the_talk = named == "talk_permit"
                && [
                    "mimir-core/src/access.rs",
                    "mimir-core/src/access/auto_mode.rs",
                    "mimir-core/src/access/auto_mode/talking.rs",
                    "mimir-core/src/access/open_call.rs",
                ]
                .contains(&&*source.name);
            assert!(
                of_the_bars
                    || of_the_place
                    || of_the_peer
                    || of_the_arrival
                    || of_the_isolation
                    || of_the_talk
                    || MODULES_OF_THE_GATE.contains(&named.as_str()),
                "{} names crate::{named}, which is not among the modules the control \
                 interface may use (a group `crate::{{…}}` is to be written out)",
                source.name
            );
        }
    }
    // What gives with a bar list or with the mode of this machine is called
    // by the window alone: nothing of the control interface names it.
    for file in FILES_OF_THE_BARS {
        assert!(sources.iter().any(|source| source.name == file), "{file}");
    }
    for source in &sources {
        for word in GIVES_WITH_THE_BARS {
            let own = FILES_OF_THE_BARS.contains(&&*source.name);
            assert!(
                own || !source.code.contains(word),
                "{} names {word}",
                source.name
            );
        }
    }
    let sources: Vec<(&str, &str)> = sources
        .iter()
        .map(|source| (source.name.as_str(), source.text.as_str()))
        .collect();
    for (name, source) in sources {
        assert!(!source.contains("claude_hooks"), "{name}");
        // Nor those of an SSH host: no tool switches them on or off or
        // sets them up.
        assert!(!source.contains("remote_hooks"), "{name}");
        assert!(!source.contains("HostHooks"), "{name}");
        assert!(!source.contains("ApplyHostHooks"), "{name}");
        assert!(!source.contains("PlanHostHooks"), "{name}");
        // Nor the checking hook: no tool switches it, changes its rules
        // or reads what it decided ("Hooks prüfen (PreToolUse)").
        assert!(!source.contains("guard::"), "{name}");
        assert!(!source.contains("ListChecks"), "{name}");
        assert!(!source.contains("PaneChecks"), "{name}");
        assert!(!source.contains("hooks_check"), "{name}");
        assert!(!source.contains("save_checking"), "{name}");
        // Nor the record of the agents: a client reads it with
        // `read_record` and nothing else; no tool switches it, sets its
        // level, lifts a seal or deletes it ("Aufzeichnung der Agenten").
        for word in [
            "SetLocalRecordLevel",
            "DeleteRecord",
            "SealRecord",
            "RecordStatus",
            "hooks_record",
            "set_local_level",
            "add_recording",
            "remove_recording",
        ] {
            assert!(!source.contains(word), "{name}: {word}");
        }
    }
    for name in mimir_proto::control::Tool::NAMES {
        for word in ["delete", "seal", "level", "record_level"] {
            assert!(!name.contains(word), "{name}");
        }
    }
    for name in mimir_proto::control::Tool::NAMES {
        assert!(!name.contains("check"), "{name}");
        assert!(!name.contains("guard"), "{name}");
    }
}

// The checking hook on this machine (docs/SPEC.md, "Hooks prüfen
// (PreToolUse)"): `mimir-hook check` in a group of `PreToolUse` with the
// matcher of the checked tools, and the rules of `permissions.deny`.

#[test]
fn checking_is_set_up_and_taken_out_byte_for_byte_with_and_without_other_hooks() {
    let program = Path::new(HOOK);
    let command = claude_hooks::check_command(program);
    assert!(command.ends_with(" check"), "{command}");
    let reporting = add_recommended(&Value::Null, &hook_command(program)).unwrap();
    let reporting_text = serde_json::to_string(&json!({ "hooks": reporting })).unwrap();
    for start in [
        // No file.
        None,
        // A file of the user's, in a form serde would not write.
        Some("{\n    \"model\":   \"opus\" ,\n\t\"zeta\": [1,2]\n}\n".to_owned()),
        // One with permissions of the user's own.
        Some(
            "{ \"permissions\": {\"allow\": [\"Bash(git status)\"], \"deny\": [\"Read(./.env)\"]},\n  \"model\": \"opus\" }\n"
                .to_owned(),
        ),
        // One with Mimir's reporting hooks already.
        Some(reporting_text.clone()),
    ] {
        for which in [Which::User, Which::Mimir] {
            let (_outer, file) = place();
            if let Some(text) = &start {
                put(&file, text);
            }
            let recorder = Recorder::default();
            let loaded = load(&file);
            let on = claude_hooks::save_checking(
                &file,
                &loaded.seen,
                true,
                &command,
                request(which, Change::CheckingOn),
                &recorder,
            );
            assert_eq!(on, Ok(Saved::Written));
            let written = parsed(&fs::read(&file).unwrap());
            assert!(claude_hooks::is_checking_on(&written["hooks"], &command));
            let group = written["hooks"]["PreToolUse"]
                .as_array()
                .unwrap()
                .iter()
                .find(|group| group["matcher"] == mimir_core::guard::MATCHER)
                .unwrap();
            // The timeout of an entry that holds, since 1 January 2027: the
            // user has minutes to answer in Mimir's window.
            assert_eq!(
                group["hooks"][0]["timeout"],
                mimir_core::guard::HOLD_HOOK_TIMEOUT
            );
            // No onFailure: the shell around the hook answers for its
            // failures itself.
            assert!(group["hooks"][0].get("onFailure").is_none());
            assert!(mimir_core::guard::has_deny_rules(&written["permissions"]));
            // What was there stays.
            if let Some(text) = &start {
                let before = parsed(text.as_bytes());
                for (key, value) in before.as_object().unwrap() {
                    if key != "hooks" && key != "permissions" {
                        assert_eq!(&written[key], value, "{key}");
                    }
                }
                if let Some(allow) = before["permissions"].get("allow") {
                    assert_eq!(&written["permissions"]["allow"], allow);
                }
            }
            // Twice is once: nothing is written.
            let loaded = load(&file);
            let again = claude_hooks::save_checking(
                &file,
                &loaded.seen,
                true,
                &command,
                request(which, Change::CheckingOn),
                &recorder,
            );
            assert_eq!(again, Ok(Saved::Unchanged));
            // Taken out: byte for byte what was there.
            let loaded = load(&file);
            let off = claude_hooks::save_checking(
                &file,
                &loaded.seen,
                false,
                &command,
                request(which, Change::CheckingOff),
                &recorder,
            );
            assert_eq!(off, Ok(Saved::Written));
            assert_eq!(
                fs::read_to_string(&file).ok(),
                start,
                "not given back as it was"
            );
            // Each write is one entry, with its own word.
            let words: Vec<&str> = recorder.entries().iter().map(|entry| entry.tool).collect();
            assert_eq!(
                words,
                [
                    action(which, Change::CheckingOn),
                    action(which, Change::CheckingOff)
                ]
            );
            for word in words {
                assert!(mimir_core::audit::CHECK_ACTIONS.contains(&word), "{word}");
            }
        }
    }
}

#[test]
fn taking_checking_out_without_the_backup_changes_only_its_members() {
    let program = Path::new(HOOK);
    let command = claude_hooks::check_command(program);
    let (_outer, file) = place();
    let start = "{\"model\":\"opus\",\"permissions\":{\"deny\":[\"Read(./.env)\"]}}";
    put(&file, start);
    let recorder = Recorder::default();
    let loaded = load(&file);
    claude_hooks::save_checking(
        &file,
        &loaded.seen,
        true,
        &command,
        request(Which::User, Change::CheckingOn),
        &recorder,
    )
    .unwrap();
    fs::remove_file(backup_path(&file)).unwrap();
    // The user adds a hook of their own meanwhile.
    let mut written = parsed(&fs::read(&file).unwrap());
    written["hooks"]["Stop"] = json!([{"hooks": [{"type": "command", "command": "say done"}]}]);
    put(&file, &serde_json::to_string(&written).unwrap());
    let loaded = load(&file);
    claude_hooks::save_checking(
        &file,
        &loaded.seen,
        false,
        &command,
        request(Which::User, Change::CheckingOff),
        &recorder,
    )
    .unwrap();
    let left = parsed(&fs::read(&file).unwrap());
    assert_eq!(left["model"], "opus");
    // Changed on 25 December 2026 (finding M1 of the audit of the hooks on
    // hosts): without the file from before Mimir nobody can say which of
    // the rules that equal Mimir's were the user's, so none is taken. Until
    // then this held that only the user's `Read(./.env)` is left, and a
    // user whose own rule equalled one of Mimir's lost it here.
    // The exact list: the user's rule first, then every rule of Mimir's in
    // the order of its list, and nothing else.
    let mut expected = vec![json!("Read(./.env)")];
    expected.extend(mimir_core::guard::DENY_RULES.into_iter().map(Value::from));
    assert_eq!(left["permissions"], json!({ "deny": expected }));
    assert_eq!(left["hooks"]["Stop"][0]["hooks"][0]["command"], "say done");
    assert!(left["hooks"].get("PreToolUse").is_none());
}

#[test]
fn the_checking_entry_gives_the_deadline_time_and_older_entries_are_replaced() {
    // Claude Code kills a hook at the timeout of its entry and lets the call
    // go on (finding M1, 22 December 2026): the entry must outlast the
    // deadline of the shell around the checker, which has `timeout` end it
    // after five seconds and kill it two seconds later. Until then it was
    // ten seconds and the shell had no deadline.
    let program = Path::new(HOOK);
    let command = claude_hooks::check_command(program);
    let previous = claude_hooks::previous_check_command(program);
    assert_ne!(previous, command);
    assert!(previous.ends_with(&claude_hooks::old_check_command(program)));
    // And with today's deadline, but the environment of the agent handed to
    // the checker (finding P7 of the fifth review).
    // And behind the shell that did not take functions away (finding Q3 of
    // the sixth review).
    let [_, trusting, inheriting, _] = mimir_core::guard::former_check_prefixes("mimir-hook-check");
    let inheriting = format!("{inheriting}{}", claude_hooks::old_check_command(program));
    assert_ne!(inheriting, command);
    let trusting = format!("{trusting}{}", claude_hooks::old_check_command(program));
    assert_ne!(trusting, command);
    // And the entry that asked in the terminal, until 1 January 2027, with
    // the timeout it had; and today's, which holds, with that timeout: the
    // shell would be killed while the user still reads the question.
    let asking = claude_hooks::asking_check_command(program);
    assert_ne!(asking, command);
    for (old, timeout) in [
        (trusting.as_str(), 15),
        (inheriting.as_str(), 15),
        (previous.as_str(), 10),
        (previous.as_str(), 15),
        (asking.as_str(), 15),
        (command.as_str(), 15),
        (command.as_str(), 10),
        (command.as_str(), 5),
    ] {
        let (_outer, file) = place();
        let start = json!({"hooks": {"PreToolUse": [{
            "matcher": mimir_core::guard::MATCHER,
            "hooks": [{"type": "command", "command": old, "timeout": timeout}],
        }]}});
        assert!(!claude_hooks::is_checking_on(&start["hooks"], &command));
        put(&file, &serde_json::to_string(&start).unwrap());
        let recorder = Recorder::default();
        let loaded = load(&file);
        let on = claude_hooks::save_checking(
            &file,
            &loaded.seen,
            true,
            &command,
            request(Which::User, Change::CheckingOn),
            &recorder,
        );
        assert_eq!(on, Ok(Saved::Written));
        let written = parsed(&fs::read(&file).unwrap());
        assert!(claude_hooks::is_checking_on(&written["hooks"], &command));
        // One entry only: the older one went, today's has the long timeout.
        let groups = written["hooks"]["PreToolUse"].as_array().unwrap();
        assert_eq!(groups.len(), 1, "{written}");
        let handler = &groups[0]["hooks"][0];
        assert_eq!(handler["command"], command.as_str());
        assert_eq!(handler["timeout"], mimir_core::guard::HOLD_HOOK_TIMEOUT);
        assert!(
            handler["timeout"].as_u64().unwrap()
                >= mimir_core::guard::HOLD_DEADLINE_SECONDS
                    + mimir_core::guard::CHECK_KILL_AFTER_SECONDS
                    + 5
        );
    }
}

#[test]
fn checking_is_not_written_into_a_link_a_changed_or_without_the_log() {
    let program = Path::new(HOOK);
    let command = claude_hooks::check_command(program);
    let (outer, file) = place();
    let target = outer.path().join("dotfiles.json");
    fs::write(&target, b"{}").unwrap();
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    symlink(&target, &file).unwrap();
    let loaded = load(&file);
    let refused = claude_hooks::save_checking(
        &file,
        &loaded.seen,
        true,
        &command,
        request(Which::User, Change::CheckingOn),
        &Recorder::default(),
    );
    assert_eq!(refused, Err(SaveError::ReadOnly(ReadOnly::Link)));
    assert_eq!(fs::read(&target).unwrap(), b"{}");
    fs::remove_file(&file).unwrap();
    put(&file, "{}\n");
    let seen = load(&file).seen;
    put(&file, "{\"model\":\"opus\"}\n");
    let refused = claude_hooks::save_checking(
        &file,
        &seen,
        true,
        &command,
        request(Which::User, Change::CheckingOn),
        &Recorder::default(),
    );
    assert_eq!(refused, Err(SaveError::Changed));
    let seen = load(&file).seen;
    let refused = claude_hooks::save_checking(
        &file,
        &seen,
        true,
        &command,
        request(Which::User, Change::CheckingOn),
        &Broken,
    );
    assert_eq!(refused, Err(SaveError::Audit));
    assert_eq!(fs::read_to_string(&file).unwrap(), "{\"model\":\"opus\"}\n");
}

/// The entry of a hook that only bars has the list as its last word, is told
/// from one for another mode, and goes with any list behind it.
///
/// The production change this fails for: taking an entry with another list
/// for the one that is to be there, leaving one with a list behind at a
/// removal or beside a new one, or a list written in more than one word.
#[test]
fn a_checking_entry_with_a_bar_list_is_replaced_and_taken_out_like_any_other() {
    let program = Path::new(HOOK);
    let asks = claude_hooks::check_command(program);
    assert_eq!(
        claude_hooks::check_command_with(program, None).as_ref(),
        Some(&asks)
    );
    let shipped = mimir_core::bar_sets::destructive();
    let bars = claude_hooks::check_command_with(program, Some(&shipped)).unwrap();
    let own = vec![vec!["rm".to_owned()], vec!["mkfs*".to_owned()]];
    let bars_own = claude_hooks::check_command_with(program, Some(&own)).unwrap();
    let word = bars_own.strip_prefix(&asks).expect("the same command");
    assert_eq!(word, " 'bar=rm,mkfs*'");
    let mut hooks = Value::Null;
    for command in [&asks, &bars, &bars_own, &asks, &bars] {
        hooks = claude_hooks::add_checking(&hooks, command).unwrap();
        assert_eq!(hooks["PreToolUse"].as_array().unwrap().len(), 1);
        for other in [&asks, &bars, &bars_own] {
            assert_eq!(
                claude_hooks::is_checking_on(&hooks, other),
                other == command
            );
            assert!(claude_hooks::is_checking_on_with_any_bar(&hooks, other));
        }
    }
    let without = claude_hooks::remove_checking(&hooks, &asks);
    assert!(!claude_hooks::is_checking_on_with_any_bar(&without, &asks));
    assert!(without.get("PreToolUse").is_none(), "{without}");
}
