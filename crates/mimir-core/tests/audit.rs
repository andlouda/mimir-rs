//! The audit log of the control interface as files: one line for every
//! call, metadata only, for the user alone, rotated at a size.

use std::collections::BTreeSet;
use std::fs::Permissions;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use mimir_core::audit::change::{Intent, UsersChange};
use mimir_core::audit::{
    AuditEntry, AuditLog, AuditOpenError, AuditOutcome, AuditSink, Limits, LoggedAddress,
    ReadEntry, ReadOutcome, Recent, HELLO, HOOK, HOOK_CLIENT, HOOK_EVENTS, MAX_CLIENT_CHARS,
    MAX_READ, ROLES,
};
use mimir_proto::control::{RefusalCode, Tool};
use serde_json::{json, Value};

/// The file with the entries written last.
const CURRENT: &str = "audit.log";
/// A time as the gate writes it: milliseconds, thirteen digits. Every time
/// in these tests has as many, so every line of `done` has the same length.
const START: u64 = 1_766_160_000_000;

struct Setup {
    /// Holds the directory of the log and nothing else.
    outer: tempfile::TempDir,
    /// The directory of the log; the log made it.
    root: PathBuf,
    log: AuditLog,
}

/// A directory for one test.
///
/// Below the target directory and not below `/tmp`: the log brings every
/// entry to the disk, these tests write some hundreds of them, and on the
/// development machine `/tmp` is an SD card.
fn outer() -> tempfile::TempDir {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::create_dir_all(base).unwrap();
    mimir_testkit::private::tempdir_in(base)
}

fn setup() -> Setup {
    setup_with(Limits::default())
}

fn setup_with(limits: Limits) -> Setup {
    let outer = outer();
    let root = outer.path().join("audit");
    let log = AuditLog::open_with(&root, limits).expect("the log opens");
    Setup { outer, root, log }
}

/// A call that was carried out: the entry most tests write.
fn done(time: u64) -> AuditEntry {
    AuditEntry {
        time,
        role: "mcp",
        client: "claude-code".to_owned(),
        tool: "read_pane",
        level: Some(1),
        pane: Some(3),
        profile: None,
        key: None,
        size: None,
        outcome: AuditOutcome::Done,
        address: None,
        allowed_by: None,
        named: false,
        local_port: None,
        remote_port: None,
        ssh_key: None,
    }
}

/// The line of `done(time)` as it has to be on disk, with its line break.
/// (`a_call_that_was_done_is_one_line_with_exactly_this_text` pins it.)
fn done_line(time: u64) -> String {
    format!(
        "{{\"time\":{time},\"role\":\"mcp\",\"client\":\"claude-code\",\"tool\":\"read_pane\",\"level\":1,\"pane\":3,\"outcome\":\"done\"}}\n"
    )
}

/// The lines of `done` for these times after `START`.
fn done_lines(after_start: impl IntoIterator<Item = u64>) -> String {
    after_start
        .into_iter()
        .map(|time| done_line(START + time))
        .collect()
}

/// How many bytes one line of `done` has.
fn line_bytes() -> u64 {
    u64::try_from(done_line(START).len()).unwrap()
}

/// `done(time)` as it is read back.
fn read_done(time: u64) -> ReadEntry {
    ReadEntry {
        time,
        role: "mcp".to_owned(),
        client: "claude-code".to_owned(),
        tool: "read_pane".to_owned(),
        level: Some(1),
        pane: Some(3),
        profile: None,
        key: None,
        size: None,
        outcome: ReadOutcome::Done,
        address: None,
        allowed_by: None,
        named: false,
        check: None,
        host_key: None,
        way: None,
        count: None,
        keyring: None,
        void: None,
        local_port: None,
        remote_port: None,
        ssh_key: None,
    }
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

/// The names in a directory, in order.
fn names(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(directory)
        .unwrap()
        .map(|item| item.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// The files of the log from the one with the oldest entries to the current
/// one.
fn files_oldest_first(root: &Path) -> Vec<PathBuf> {
    let mut numbers: Vec<usize> = names(root)
        .iter()
        .filter_map(|name| {
            name.strip_prefix("audit.")?
                .strip_suffix(".log")?
                .parse()
                .ok()
        })
        .collect();
    numbers.sort_unstable();
    numbers.reverse();
    let mut files: Vec<PathBuf> = numbers
        .iter()
        .map(|number| root.join(format!("audit.{number}.log")))
        .collect();
    if root.join(CURRENT).exists() {
        files.push(root.join(CURRENT));
    }
    files
}

/// Every line of every file of the log, the oldest first. Every file has to
/// end with a line break.
fn all_lines(root: &Path) -> Vec<String> {
    let mut lines = Vec::new();
    for file in files_oldest_first(root) {
        let content = text(&file);
        assert!(
            content.ends_with('\n'),
            "{} does not end with a line break",
            file.display()
        );
        lines.extend(content.lines().map(str::to_owned));
    }
    lines
}

/// A line as JSON; it has to be JSON.
fn parsed(line: &str) -> Value {
    serde_json::from_str(line).unwrap_or_else(|_| panic!("a line is not JSON: {line}"))
}

/// The keys of a line, in the order of the alphabet.
fn keys(line: &str) -> Vec<String> {
    let mut keys: Vec<String> = parsed(line).as_object().unwrap().keys().cloned().collect();
    keys.sort();
    keys
}

fn times(entries: &[ReadEntry]) -> Vec<u64> {
    entries.iter().map(|entry| entry.time).collect()
}

/// The line of `done(START + 2)` with one change, without a line break and
/// with its keys in the order a JSON library gives them.
fn changed(change: impl FnOnce(&mut Value)) -> String {
    let mut entry = parsed(&done_line(START + 2));
    change(&mut entry);
    entry.to_string()
}

fn without(field: &str) -> String {
    changed(|entry| {
        entry.as_object_mut().unwrap().remove(field).unwrap();
    })
}

#[test]
fn a_call_that_was_done_is_one_line_with_exactly_this_text() {
    let setup = setup();

    setup.log.record(&done(START)).unwrap();

    let written = text(&setup.root.join(CURRENT));
    assert_eq!(
        written,
        concat!(
            r#"{"time":1766160000000,"role":"mcp","client":"claude-code","tool":"read_pane","level":1,"pane":3,"outcome":"done"}"#,
            "\n"
        )
    );
    assert_eq!(names(&setup.root), [CURRENT]);
    // What the other tests compare with is this line with another time.
    assert_eq!(written, done_line(START));
}

#[test]
fn a_call_for_the_agent_of_a_pane_is_a_line_with_the_tool_the_pane_and_the_outcome() {
    let setup = setup();
    let entry = AuditEntry {
        tool: "read_agent",
        ..done(START)
    };

    setup.log.record(&entry).unwrap();

    // The keys of every line and no other: an entry has no place for
    // which agent it is or for where it works.
    assert_eq!(
        text(&setup.root.join(CURRENT)),
        concat!(
            r#"{"time":1766160000000,"role":"mcp","client":"claude-code","tool":"read_agent","level":1,"pane":3,"outcome":"done"}"#,
            "\n"
        )
    );
    // It is read back as the entry it is.
    let recent = setup.log.recent(MAX_READ).unwrap();
    assert_eq!(recent.damaged, 0);
    assert_eq!(
        recent.entries,
        [ReadEntry {
            tool: "read_agent".to_owned(),
            ..read_done(START)
        }]
    );
}

#[test]
fn a_refused_hello_is_one_line_with_exactly_this_text() {
    let setup = setup();
    let hello = AuditEntry {
        time: START + 1,
        role: "built_in",
        client: "mimir".to_owned(),
        tool: HELLO,
        level: None,
        pane: None,
        profile: None,
        key: None,
        size: None,
        outcome: AuditOutcome::Refused(RefusalCode::Disabled),
        address: None,
        allowed_by: None,
        named: false,
        local_port: None,
        remote_port: None,
        ssh_key: None,
    };

    setup.log.record(&hello).unwrap();

    assert_eq!(
        text(&setup.root.join(CURRENT)),
        concat!(
            r#"{"time":1766160000001,"role":"built_in","client":"mimir","tool":"hello","outcome":"refused","code":"disabled"}"#,
            "\n"
        )
    );
}

#[test]
fn level_and_pane_are_left_out_when_there_is_none() {
    let setup = setup();
    let without_pane = AuditEntry {
        time: START,
        role: "voice",
        client: "mimir".to_owned(),
        tool: "list_panes",
        level: Some(1),
        pane: None,
        profile: None,
        key: None,
        size: None,
        outcome: AuditOutcome::Allowed,
        address: None,
        allowed_by: None,
        named: false,
        local_port: None,
        remote_port: None,
        ssh_key: None,
    };
    let without_both = AuditEntry {
        role: "test",
        tool: HELLO,
        level: None,
        ..without_pane.clone()
    };
    let with_both = AuditEntry {
        tool: "send_enter",
        level: Some(4),
        pane: Some(0),
        ..without_pane.clone()
    };

    for entry in [&without_pane, &without_both, &with_both] {
        setup.log.record(entry).unwrap();
    }

    let content = text(&setup.root.join(CURRENT));
    let lines: Vec<&str> = content.lines().collect();
    assert_eq!(
        lines,
        [
            r#"{"time":1766160000000,"role":"voice","client":"mimir","tool":"list_panes","level":1,"outcome":"allowed"}"#,
            r#"{"time":1766160000000,"role":"test","client":"mimir","tool":"hello","outcome":"allowed"}"#,
            r#"{"time":1766160000000,"role":"voice","client":"mimir","tool":"send_enter","level":4,"pane":0,"outcome":"allowed"}"#,
        ]
    );
    assert_eq!(
        keys(lines[0]),
        ["client", "level", "outcome", "role", "time", "tool"]
    );
    assert_eq!(
        keys(lines[1]),
        ["client", "outcome", "role", "time", "tool"]
    );
    assert_eq!(
        keys(lines[2]),
        ["client", "level", "outcome", "pane", "role", "time", "tool"]
    );
}

#[test]
fn a_refusal_is_written_with_the_word_it_has_on_the_wire() {
    let codes = [
        (RefusalCode::Disabled, "disabled"),
        (RefusalCode::Level, "level"),
        (RefusalCode::Isolated, "isolated"),
        (RefusalCode::UnknownPane, "unknown_pane"),
        (RefusalCode::NotConfirmed, "not_confirmed"),
        (RefusalCode::Invalid, "invalid"),
        (RefusalCode::Busy, "busy"),
        (RefusalCode::Protocol, "protocol"),
    ];
    let setup = setup();

    for (code, _) in codes {
        let refused = AuditEntry {
            outcome: AuditOutcome::Refused(code),
            ..done(START)
        };
        setup.log.record(&refused).unwrap();
    }

    let lines = all_lines(&setup.root);
    assert_eq!(lines.len(), codes.len());
    for ((code, word), line) in codes.iter().zip(&lines) {
        let line = parsed(line);
        assert_eq!(line["outcome"], "refused");
        assert_eq!(line["code"], *word);
        // The word is the one of the control interface.
        assert_eq!(serde_json::to_value(code).unwrap(), *word);
    }
    let recent = setup.log.recent(100).unwrap();
    let read: Vec<ReadOutcome> = recent
        .entries
        .into_iter()
        .map(|entry| entry.outcome)
        .collect();
    let expected: Vec<ReadOutcome> = codes
        .iter()
        .map(|(_, word)| ReadOutcome::Refused((*word).to_owned()))
        .collect();
    assert_eq!(read, expected);
    assert_eq!(recent.damaged, 0);
}

/// The rest of finding G13: the two outcomes of a call whose client left
/// have words of their own and stand without a code, as every outcome that
/// is no refusal.
#[test]
fn a_call_whose_client_left_is_written_and_read_with_its_own_word() {
    let setup = setup();
    let outcomes = [
        (AuditOutcome::ClientLeft, "client_left"),
        (AuditOutcome::Unknown, "unknown"),
    ];
    for (outcome, _) in outcomes {
        setup
            .log
            .record(&AuditEntry {
                outcome,
                ..done(START)
            })
            .unwrap();
    }

    for ((_, word), line) in outcomes.iter().zip(&all_lines(&setup.root)) {
        let line = parsed(line);
        assert_eq!(line["outcome"], *word);
        assert!(line.get("code").is_none(), "{line}");
    }
    let recent = setup.log.recent(100).unwrap();
    assert_eq!(recent.damaged, 0);
    let read: Vec<ReadOutcome> = recent
        .entries
        .into_iter()
        .map(|entry| entry.outcome)
        .collect();
    assert_eq!(read, [ReadOutcome::ClientLeft, ReadOutcome::Unknown]);
}

#[test]
fn every_tool_and_every_role_is_taken() {
    let setup = setup();
    let tools: Vec<&'static str> = Tool::NAMES.iter().copied().chain([HELLO]).collect();

    for tool in tools.iter().copied() {
        let entry = AuditEntry {
            tool,
            ..done(START)
        };
        setup.log.record(&entry).unwrap();
    }
    for role in ROLES {
        let entry = AuditEntry {
            role,
            ..done(START)
        };
        setup.log.record(&entry).unwrap();
    }

    let recent = setup.log.recent(100).unwrap();
    assert_eq!(recent.damaged, 0);
    assert_eq!(recent.entries.len(), tools.len() + ROLES.len());
    let (with_tools, with_roles) = recent.entries.split_at(tools.len());
    let read_tools: Vec<&str> = with_tools.iter().map(|entry| entry.tool.as_str()).collect();
    let read_roles: Vec<&str> = with_roles.iter().map(|entry| entry.role.as_str()).collect();
    assert_eq!(read_tools, tools);
    assert_eq!(read_roles, ROLES);
}

#[test]
fn what_is_read_back_is_what_was_written() {
    let setup = setup();
    let allowed = AuditEntry {
        time: 0,
        role: "test",
        client: "t".to_owned(),
        tool: "close_pane",
        level: Some(4),
        pane: Some(12),
        profile: None,
        key: None,
        size: None,
        outcome: AuditOutcome::Allowed,
        address: None,
        allowed_by: None,
        named: false,
        local_port: None,
        remote_port: None,
        ssh_key: None,
    };
    let refused = AuditEntry {
        time: u64::MAX,
        role: "built_in",
        client: "Mimir KI".to_owned(),
        tool: "write_text",
        level: Some(3),
        pane: Some(u64::MAX),
        profile: None,
        key: None,
        size: None,
        outcome: AuditOutcome::Refused(RefusalCode::Isolated),
        address: None,
        allowed_by: None,
        named: false,
        local_port: None,
        remote_port: None,
        ssh_key: None,
    };
    let hello = AuditEntry {
        time: START,
        role: "voice",
        client: "mimir".to_owned(),
        tool: HELLO,
        level: None,
        pane: None,
        profile: None,
        key: None,
        size: None,
        outcome: AuditOutcome::Done,
        address: None,
        allowed_by: None,
        named: false,
        local_port: None,
        remote_port: None,
        ssh_key: None,
    };

    for entry in [&allowed, &refused, &hello] {
        setup.log.record(entry).unwrap();
    }

    assert_eq!(
        setup.log.recent(10).unwrap(),
        Recent {
            entries: vec![
                ReadEntry {
                    time: 0,
                    role: "test".to_owned(),
                    client: "t".to_owned(),
                    tool: "close_pane".to_owned(),
                    level: Some(4),
                    pane: Some(12),
                    profile: None,
                    key: None,
                    size: None,
                    outcome: ReadOutcome::Allowed,
                    address: None,
                    allowed_by: None,
                    named: false,
                    check: None,
                    host_key: None,
                    way: None,
                    count: None,
                    keyring: None,
                    void: None,
                    local_port: None,
                    remote_port: None,
                    ssh_key: None,
                },
                ReadEntry {
                    time: u64::MAX,
                    role: "built_in".to_owned(),
                    client: "Mimir KI".to_owned(),
                    tool: "write_text".to_owned(),
                    level: Some(3),
                    pane: Some(u64::MAX),
                    profile: None,
                    key: None,
                    size: None,
                    outcome: ReadOutcome::Refused("isolated".to_owned()),
                    address: None,
                    allowed_by: None,
                    named: false,
                    check: None,
                    host_key: None,
                    way: None,
                    count: None,
                    keyring: None,
                    void: None,
                    local_port: None,
                    remote_port: None,
                    ssh_key: None,
                },
                ReadEntry {
                    time: START,
                    role: "voice".to_owned(),
                    client: "mimir".to_owned(),
                    tool: "hello".to_owned(),
                    level: None,
                    pane: None,
                    profile: None,
                    key: None,
                    size: None,
                    outcome: ReadOutcome::Done,
                    address: None,
                    allowed_by: None,
                    named: false,
                    check: None,
                    host_key: None,
                    way: None,
                    count: None,
                    keyring: None,
                    void: None,
                    local_port: None,
                    remote_port: None,
                    ssh_key: None,
                },
            ],
            damaged: 0,
        }
    );
}

#[test]
fn the_limits_are_one_mebibyte_and_four_old_files_unless_the_caller_says_otherwise() {
    assert_eq!(
        Limits::default(),
        Limits {
            file_bytes: 1 << 20,
            old_files: 4
        }
    );
}

#[test]
fn the_log_and_its_directory_are_the_users_alone() {
    // One entry fills a file, so the second one makes an old file.
    let setup = setup_with(Limits {
        file_bytes: line_bytes(),
        old_files: 2,
    });

    setup.log.record(&done(START)).unwrap();
    setup.log.record(&done(START + 1)).unwrap();

    assert_eq!(names(&setup.root), ["audit.1.log", CURRENT]);
    assert_eq!(mode(&setup.root), 0o700);
    assert_eq!(mode(&setup.root.join(CURRENT)), 0o600);
    assert_eq!(mode(&setup.root.join("audit.1.log")), 0o600);
}

#[test]
fn the_directory_is_made_with_the_ones_above_it_and_no_file_before_the_first_entry() {
    let outer = outer();
    let root = outer.path().join("data").join("mimir-rs").join("audit");

    let log = AuditLog::open(&root).unwrap();

    assert_eq!(mode(&root), 0o700);
    assert!(names(&root).is_empty(), "{:?}", names(&root));
    assert_eq!(log.directory(), root);
    // Reading makes nothing either.
    assert_eq!(
        log.recent(10).unwrap(),
        Recent {
            entries: Vec::new(),
            damaged: 0
        }
    );
    assert!(names(&root).is_empty(), "{:?}", names(&root));
}

#[test]
fn a_directory_that_was_open_to_others_is_closed_to_them() {
    let outer = outer();
    std::fs::set_permissions(outer.path(), Permissions::from_mode(0o755)).unwrap();

    AuditLog::open(outer.path()).unwrap();

    assert_eq!(mode(outer.path()), 0o700);
}

#[test]
fn a_directory_others_could_write_in_is_refused_if_something_is_in_it() {
    // Finding L5 of the second review: the old log closed such a directory
    // and read what someone else may have put in it as its own entries.
    let outer = outer();
    std::fs::write(outer.path().join(CURRENT), done_line(START)).unwrap();
    std::fs::set_permissions(outer.path(), Permissions::from_mode(0o777)).unwrap();

    for _ in 0..2 {
        let result = AuditLog::open(outer.path());
        assert!(
            matches!(result, Err(AuditOpenError::Refused { .. })),
            "{:?}",
            result.err()
        );
        // Left as it was, so that it is refused again.
        assert_eq!(mode(outer.path()), 0o777);
    }
    std::fs::set_permissions(outer.path(), Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn a_log_that_was_open_to_others_is_closed_to_them() {
    let outer = outer();
    let current = outer.path().join(CURRENT);
    let old = outer.path().join("audit.1.log");
    std::fs::write(&current, done_line(START + 1)).unwrap();
    std::fs::write(&old, done_line(START)).unwrap();
    std::fs::set_permissions(&current, Permissions::from_mode(0o644)).unwrap();
    std::fs::set_permissions(&old, Permissions::from_mode(0o666)).unwrap();

    let log = AuditLog::open(outer.path()).unwrap();

    // The current file when the log is opened, an old one when it is read.
    assert_eq!(mode(&current), 0o600);
    assert_eq!(times(&log.recent(10).unwrap().entries), [START, START + 1]);
    assert_eq!(mode(&old), 0o600);
    assert_eq!(text(&current), done_line(START + 1));
    assert_eq!(text(&old), done_line(START));
}

#[test]
fn a_file_in_place_of_the_directory_is_an_error() {
    let outer = outer();
    let path = outer.path().join("audit");
    std::fs::write(&path, "not a directory").unwrap();

    let result = AuditLog::open(&path);

    assert!(
        matches!(result, Err(AuditOpenError::Io { .. })),
        "{result:?}"
    );
    assert_eq!(text(&path), "not a directory");
}

#[test]
fn an_entry_is_in_the_file_when_record_returns() {
    let setup = setup();
    let file = setup.root.join(CURRENT);

    setup.log.record(&done(START)).unwrap();
    assert_eq!(text(&file), done_lines([0]));

    setup.log.record(&done(START + 1)).unwrap();
    assert_eq!(text(&file), done_lines([0, 1]));
}

#[test]
fn the_log_can_be_handed_over_as_a_sink() {
    let Setup {
        outer: _outer,
        root,
        log,
    } = setup();
    let sink: std::sync::Arc<dyn AuditSink> = std::sync::Arc::new(log);

    sink.record(&done(START)).unwrap();

    assert_eq!(text(&root.join(CURRENT)), done_lines([0]));
}

#[test]
fn recent_gives_the_newest_last_and_at_most_as_many_as_asked_for() {
    let setup = setup();
    for time in 1..=5 {
        setup.log.record(&done(START + time)).unwrap();
    }

    let three = setup.log.recent(3).unwrap();
    let all = setup.log.recent(10).unwrap();
    let none = setup.log.recent(0).unwrap();

    assert_eq!(
        three.entries,
        [
            read_done(START + 3),
            read_done(START + 4),
            read_done(START + 5)
        ]
    );
    assert_eq!(
        times(&all.entries),
        [START + 1, START + 2, START + 3, START + 4, START + 5]
    );
    assert!(none.entries.is_empty(), "{none:?}");
    assert_eq!((three.damaged, all.damaged, none.damaged), (0, 0, 0));
}

#[test]
fn recent_never_gives_more_than_the_most_it_reads() {
    let setup = setup();
    // Written by hand: a thousand and two hundred entries one by one would
    // each be brought to the disk.
    std::fs::write(setup.root.join(CURRENT), done_lines(1..=1200)).unwrap();

    let recent = setup.log.recent(usize::MAX).unwrap();

    assert_eq!(MAX_READ, 1000);
    let expected: Vec<u64> = (201..=1200).map(|time| START + time).collect();
    assert_eq!(times(&recent.entries), expected);
    assert_eq!(recent.damaged, 0);
}

#[test]
fn entries_survive_reopening() {
    let Setup {
        outer: _outer,
        root,
        log,
    } = setup();
    log.record(&done(START)).unwrap();
    log.record(&done(START + 1)).unwrap();
    drop(log);

    let again = AuditLog::open(&root).unwrap();

    assert_eq!(
        times(&again.recent(10).unwrap().entries),
        [START, START + 1]
    );
    // And what is written now stands behind them.
    again.record(&done(START + 2)).unwrap();
    assert_eq!(text(&root.join(CURRENT)), done_lines([0, 1, 2]));
}

#[test]
fn nothing_is_remembered_between_two_calls() {
    let setup = setup();
    let second = AuditLog::open(&setup.root).unwrap();
    assert!(second.recent(10).unwrap().entries.is_empty());

    setup.log.record(&done(START)).unwrap();
    assert_eq!(times(&second.recent(10).unwrap().entries), [START]);

    second.record(&done(START + 1)).unwrap();
    assert_eq!(
        times(&setup.log.recent(10).unwrap().entries),
        [START, START + 1]
    );

    // A change made by hand is seen as well.
    std::fs::write(setup.root.join(CURRENT), done_lines([7])).unwrap();
    assert_eq!(times(&setup.log.recent(10).unwrap().entries), [START + 7]);
    assert_eq!(times(&second.recent(10).unwrap().entries), [START + 7]);
}

#[test]
fn a_full_file_moves_up_and_the_oldest_goes() {
    // Two entries fill a file exactly.
    let setup = setup_with(Limits {
        file_bytes: 2 * line_bytes(),
        old_files: 2,
    });
    let file = |name: &str| text(&setup.root.join(name));
    let write = |after_start: u64| setup.log.record(&done(START + after_start)).unwrap();

    write(1);
    write(2);
    // At the limit is not beyond it.
    assert_eq!(names(&setup.root), [CURRENT]);
    assert_eq!(file(CURRENT), done_lines([1, 2]));

    write(3);
    assert_eq!(names(&setup.root), ["audit.1.log", CURRENT]);
    assert_eq!(file("audit.1.log"), done_lines([1, 2]));
    assert_eq!(file(CURRENT), done_lines([3]));

    write(4);
    write(5);
    assert_eq!(names(&setup.root), ["audit.1.log", "audit.2.log", CURRENT]);
    assert_eq!(file("audit.2.log"), done_lines([1, 2]));
    assert_eq!(file("audit.1.log"), done_lines([3, 4]));
    assert_eq!(file(CURRENT), done_lines([5]));

    write(6);
    write(7);
    // The oldest file is gone and none with a higher number came.
    assert_eq!(names(&setup.root), ["audit.1.log", "audit.2.log", CURRENT]);
    assert_eq!(file("audit.2.log"), done_lines([3, 4]));
    assert_eq!(file("audit.1.log"), done_lines([5, 6]));
    assert_eq!(file(CURRENT), done_lines([7]));

    // Reading goes from the current file into the old ones, as far as
    // needed, and gives the entries in the order they were written.
    let all = setup.log.recent(100).unwrap();
    assert_eq!(
        times(&all.entries),
        [START + 3, START + 4, START + 5, START + 6, START + 7]
    );
    assert_eq!(all.damaged, 0);
    assert_eq!(
        times(&setup.log.recent(2).unwrap().entries),
        [START + 6, START + 7]
    );
    assert_eq!(
        times(&setup.log.recent(4).unwrap().entries),
        [START + 4, START + 5, START + 6, START + 7]
    );
}

#[test]
fn without_old_files_a_full_log_starts_over() {
    let setup = setup_with(Limits {
        file_bytes: 2 * line_bytes(),
        old_files: 0,
    });

    for time in 1..=3 {
        setup.log.record(&done(START + time)).unwrap();
    }

    assert_eq!(names(&setup.root), [CURRENT]);
    assert_eq!(text(&setup.root.join(CURRENT)), done_lines([3]));
    assert_eq!(times(&setup.log.recent(10).unwrap().entries), [START + 3]);
}

#[test]
fn a_file_takes_one_entry_however_small_its_limit_is() {
    let setup = setup_with(Limits {
        file_bytes: 10,
        old_files: 3,
    });

    for time in 1..=3 {
        setup.log.record(&done(START + time)).unwrap();
    }

    assert_eq!(names(&setup.root), ["audit.1.log", "audit.2.log", CURRENT]);
    assert_eq!(text(&setup.root.join("audit.2.log")), done_lines([1]));
    assert_eq!(text(&setup.root.join("audit.1.log")), done_lines([2]));
    assert_eq!(text(&setup.root.join(CURRENT)), done_lines([3]));
    let recent = setup.log.recent(10).unwrap();
    assert_eq!(times(&recent.entries), [START + 1, START + 2, START + 3]);
    assert_eq!(recent.damaged, 0);
}

#[test]
fn limits_beyond_all_measure_do_not_keep_the_log_busy() {
    let setup = setup_with(Limits {
        file_bytes: u64::MAX,
        old_files: usize::MAX,
    });

    setup.log.record(&done(START)).unwrap();

    // Without an upper end this would look for more old files than there
    // are numbers.
    assert_eq!(times(&setup.log.recent(10).unwrap().entries), [START]);
}

#[test]
fn a_rotation_moves_into_a_free_number_before_it_removes_anything() {
    let outer = outer();
    let file = |name: &str| outer.path().join(name);
    // As a rotation leaves the files that failed half way: number 2 is
    // free, the current file is full.
    std::fs::write(file("audit.3.log"), done_lines([1])).unwrap();
    std::fs::write(file("audit.1.log"), done_lines([2])).unwrap();
    std::fs::write(file(CURRENT), done_lines([3])).unwrap();
    let log = AuditLog::open_with(
        outer.path(),
        Limits {
            file_bytes: line_bytes(),
            old_files: 3,
        },
    )
    .unwrap();

    log.record(&done(START + 4)).unwrap();

    assert_eq!(
        names(outer.path()),
        ["audit.1.log", "audit.2.log", "audit.3.log", CURRENT]
    );
    assert_eq!(text(&file("audit.3.log")), done_lines([1]));
    assert_eq!(text(&file("audit.2.log")), done_lines([2]));
    assert_eq!(text(&file("audit.1.log")), done_lines([3]));
    assert_eq!(text(&file(CURRENT)), done_lines([4]));
}

#[test]
fn recent_reads_past_a_number_that_is_missing() {
    let setup = setup();
    std::fs::write(setup.root.join("audit.3.log"), done_lines([1])).unwrap();
    std::fs::write(setup.root.join("audit.1.log"), done_lines([2])).unwrap();
    setup.log.record(&done(START + 3)).unwrap();

    let recent = setup.log.recent(10).unwrap();

    assert_eq!(times(&recent.entries), [START + 1, START + 2, START + 3]);
    assert_eq!(recent.damaged, 0);
}

#[test]
fn no_entry_is_lost_or_cut_in_two_by_a_rotation() {
    const ENTRIES: u64 = 300;
    const FILE_BYTES: u64 = 1024;
    let setup = setup_with(Limits {
        file_bytes: FILE_BYTES,
        old_files: 100,
    });

    for round in 0..ENTRIES {
        setup.log.record(&done(START + round)).unwrap();
    }

    // Every line of every file, from the oldest file to the current one, is
    // one whole entry, and together they are all of them in their order.
    let lines = all_lines(&setup.root);
    let expected: Vec<String> = (0..ENTRIES)
        .map(|round| done_line(START + round).trim_end().to_owned())
        .collect();
    assert_eq!(lines, expected);
    for line in &lines {
        parsed(line);
    }
    let files = files_oldest_first(&setup.root);
    assert!(files.len() > 30, "{} files", files.len());
    for file in &files {
        let size = std::fs::metadata(file).unwrap().len();
        assert!(size <= FILE_BYTES, "{}: {size} bytes", file.display());
        assert_eq!(mode(file), 0o600);
    }
    // And they are read across all those files.
    let recent = setup.log.recent(MAX_READ).unwrap();
    let read: Vec<u64> = (0..ENTRIES).map(|round| START + round).collect();
    assert_eq!(times(&recent.entries), read);
    assert_eq!(recent.damaged, 0);
}

#[test]
fn a_second_log_does_not_write_into_a_file_that_was_moved_away() {
    let limits = Limits {
        file_bytes: 2 * line_bytes(),
        old_files: 2,
    };
    let setup = setup_with(limits);
    let other = AuditLog::open_with(&setup.root, limits).unwrap();
    // Both have the same file open now, and it is full.
    setup.log.record(&done(START + 1)).unwrap();
    other.record(&done(START + 2)).unwrap();

    // The first one moves it away; the second one still has it open.
    setup.log.record(&done(START + 3)).unwrap();
    other.record(&done(START + 4)).unwrap();

    assert_eq!(names(&setup.root), ["audit.1.log", CURRENT]);
    assert_eq!(text(&setup.root.join("audit.1.log")), done_lines([1, 2]));
    assert_eq!(text(&setup.root.join(CURRENT)), done_lines([3, 4]));
    // The second one rotates as well, and the first one follows it.
    other.record(&done(START + 5)).unwrap();
    setup.log.record(&done(START + 6)).unwrap();
    assert_eq!(text(&setup.root.join("audit.2.log")), done_lines([1, 2]));
    assert_eq!(text(&setup.root.join("audit.1.log")), done_lines([3, 4]));
    assert_eq!(text(&setup.root.join(CURRENT)), done_lines([5, 6]));
}

#[test]
fn a_log_that_was_moved_or_removed_by_hand_starts_anew_under_its_name() {
    let setup = setup();
    let current = setup.root.join(CURRENT);
    let moved = setup.outer.path().join("moved.log");
    setup.log.record(&done(START + 1)).unwrap();

    std::fs::rename(&current, &moved).unwrap();
    setup.log.record(&done(START + 2)).unwrap();

    assert_eq!(text(&moved), done_lines([1]));
    assert_eq!(text(&current), done_lines([2]));
    assert_eq!(mode(&current), 0o600);

    std::fs::remove_file(&current).unwrap();
    setup.log.record(&done(START + 3)).unwrap();

    assert_eq!(text(&current), done_lines([3]));
}

/// Records an entry; one that is refused because its turn did not come in
/// time is given again. Each entry goes to the disk while the lock is held,
/// and the lock is not handed out in order: with several writers on a disk
/// that is busy with something else, one of them can wait longer than
/// `RECORD_PATIENCE`. That is said to whoever records, so it is no loss, and
/// a refused entry that was written all the same shows as one too many.
fn record_in_turn(log: &AuditLog, entry: &AuditEntry) {
    let until = Instant::now() + Duration::from_secs(120);
    while let Err(error) = log.record(entry) {
        let late = (error.trouble.as_ref())
            .is_some_and(|trouble| trouble.kind == std::io::ErrorKind::TimedOut);
        assert!(late && Instant::now() < until, "not written: {error:?}");
    }
}

#[test]
fn two_logs_on_one_directory_and_several_threads_lose_nothing() {
    const WRITERS: u64 = 4;
    const ROUNDS: u64 = 40;
    const FILE_BYTES: u64 = 2048;
    let limits = Limits {
        file_bytes: FILE_BYTES,
        old_files: 100,
    };
    let setup = setup_with(limits);
    let other = AuditLog::open_with(&setup.root, limits).unwrap();

    std::thread::scope(|scope| {
        for writer in 0..WRITERS {
            // Two threads on each of the two logs.
            let log = if writer % 2 == 0 { &setup.log } else { &other };
            scope.spawn(move || {
                for round in 0..ROUNDS {
                    record_in_turn(log, &done(START + writer * 1000 + round));
                }
            });
        }
    });

    let lines = all_lines(&setup.root);
    let written: Vec<u64> = lines
        .iter()
        .map(|line| parsed(line)["time"].as_u64().expect("a time"))
        .collect();
    // Every line is one whole entry of one writer.
    for (line, time) in lines.iter().zip(&written) {
        assert_eq!(*line, done_line(*time).trim_end());
    }
    // Every entry is there, and once.
    let expected: BTreeSet<u64> = (0..WRITERS)
        .flat_map(|writer| (0..ROUNDS).map(move |round| START + writer * 1000 + round))
        .collect();
    let different: BTreeSet<u64> = written.iter().copied().collect();
    assert_eq!(written.len(), expected.len());
    assert_eq!(different, expected);
    // What one writer wrote is in the order it wrote it.
    for writer in 0..WRITERS {
        let own: Vec<u64> = written
            .iter()
            .copied()
            .filter(|time| (time - START) / 1000 == writer)
            .collect();
        assert!(
            own.windows(2).all(|pair| pair[0] < pair[1]),
            "writer {writer}: {own:?}"
        );
    }
    // No file grew beyond its limit, though two logs rotated them.
    let files = files_oldest_first(&setup.root);
    assert!(files.len() > 5, "{} files", files.len());
    for file in &files {
        let size = std::fs::metadata(file).unwrap().len();
        assert!(size <= FILE_BYTES, "{}: {size} bytes", file.display());
    }
    // Both logs read the same, and it is what is in the files.
    let recent = setup.log.recent(MAX_READ).unwrap();
    assert_eq!(times(&recent.entries), written);
    assert_eq!(recent.damaged, 0);
    assert_eq!(other.recent(MAX_READ).unwrap(), recent);
}

/// The id of an SSH profile, in the form of one.
const PROFILE: &str = "0123456789abcdef0123456789abcdef";

/// A connection to the host of a profile that a client asked for.
fn connected(time: u64) -> AuditEntry {
    AuditEntry {
        tool: "connect_profile",
        level: Some(4),
        pane: None,
        profile: Some(PROFILE.to_owned()),
        key: None,
        ..done(time)
    }
}

#[test]
fn a_connection_to_a_host_is_written_with_the_id_of_its_profile_and_read_back() {
    let setup = setup();

    setup.log.record(&connected(START)).unwrap();

    // Which profile: the log says what a client reached out to.
    assert_eq!(
        text(&setup.root.join(CURRENT)),
        format!(
            "{{\"time\":{START},\"role\":\"mcp\",\"client\":\"claude-code\",\
             \"tool\":\"connect_profile\",\"level\":4,\"profile\":\"{PROFILE}\",\
             \"outcome\":\"done\"}}\n"
        )
    );
    let recent = setup.log.recent(10).unwrap();
    assert_eq!(recent.damaged, 0);
    assert_eq!(recent.entries.len(), 1);
    assert_eq!(recent.entries[0].profile.as_deref(), Some(PROFILE));
    assert_eq!(recent.entries[0].tool, "connect_profile");
    // An entry without a profile has none when it is read.
    setup.log.record(&done(START + 1)).unwrap();
    assert_eq!(setup.log.recent(10).unwrap().entries[1].profile, None);
}

#[test]
fn what_has_not_the_form_of_an_id_is_not_written_as_a_profile() {
    // The field is no way for other text into the log: not a name, not a
    // path, not what a program printed.
    for no_id in [
        "",
        "Build box",
        "../../etc/passwd",
        "0123456789ABCDEF0123456789ABCDEF",
        "0123456789abcdef0123456789abcde",
        "0123456789abcdef0123456789abcdef0",
        "0123456789abcdef\",\"text\":\"ls",
    ] {
        let setup = setup();
        let entry = AuditEntry {
            profile: Some(no_id.to_owned()),
            key: None,
            ..connected(START)
        };
        assert!(setup.log.record(&entry).is_err(), "{no_id:?}");
        // Nothing of it is on disk: no line, not even a file for one.
        let written = std::fs::read_to_string(setup.root.join(CURRENT)).unwrap_or_default();
        assert_eq!(written, "", "{no_id:?}");
    }
}

#[test]
fn a_line_whose_profile_has_not_the_form_of_an_id_is_damaged() {
    let setup = setup();
    setup.log.record(&connected(START)).unwrap();
    let file = setup.root.join(CURRENT);
    let good = text(&file);
    // The same line with something else in the place of the id, as if
    // somebody had written into the file.
    let bad = good.replace(PROFILE, "rm -rf / # 0123456789abcdef01234");
    assert_ne!(bad, good);
    std::fs::write(&file, format!("{good}{bad}")).unwrap();

    let recent = setup.log.recent(10).unwrap();

    assert_eq!(recent.entries.len(), 1);
    assert_eq!(recent.damaged, 1);
}

#[test]
fn an_entry_the_log_does_not_take_is_refused_and_nothing_is_written() {
    let refused = [
        (
            "an unknown role",
            AuditEntry {
                role: "root",
                ..done(START)
            },
        ),
        (
            "an empty role",
            AuditEntry {
                role: "",
                ..done(START)
            },
        ),
        (
            "a role with more JSON in it",
            AuditEntry {
                role: "mcp\",\"text\":\"ls -la",
                ..done(START)
            },
        ),
        (
            "an unknown tool",
            AuditEntry {
                // `run_command` stood here until the specification made it a
                // tool (20 December 2026); a name that is none serves.
                tool: "exec_command",
                ..done(START)
            },
        ),
        (
            "a client with a word of what the user switched",
            AuditEntry {
                tool: "developer_mode_on",
                ..done(START)
            },
        ),
        (
            "the user with the name of a tool",
            AuditEntry {
                role: "user",
                client: "window".to_owned(),
                tool: "run_command",
                ..done(START)
            },
        ),
        (
            "an empty tool",
            AuditEntry {
                tool: "",
                ..done(START)
            },
        ),
        (
            "a tool with a line behind it",
            AuditEntry {
                tool: "read_pane\nprintenv",
                ..done(START)
            },
        ),
        (
            "a tool in upper case",
            AuditEntry {
                tool: "READ_PANE",
                ..done(START)
            },
        ),
        (
            "level zero",
            AuditEntry {
                level: Some(0),
                ..done(START)
            },
        ),
        (
            "level five",
            AuditEntry {
                level: Some(5),
                ..done(START)
            },
        ),
        (
            "the highest number a level can hold",
            AuditEntry {
                level: Some(u8::MAX),
                ..done(START)
            },
        ),
        (
            "an empty name",
            AuditEntry {
                client: String::new(),
                ..done(START)
            },
        ),
        (
            "a name of 65 characters",
            AuditEntry {
                client: "x".repeat(MAX_CLIENT_CHARS + 1),
                ..done(START)
            },
        ),
        (
            "a name as long as a screen of text",
            AuditEntry {
                client: "SECRET=hunter2 ".repeat(400),
                ..done(START)
            },
        ),
        (
            "a name with a line break",
            AuditEntry {
                client: "claude\ncode".to_owned(),
                ..done(START)
            },
        ),
        (
            "a name with a carriage return",
            AuditEntry {
                client: "claude\rcode".to_owned(),
                ..done(START)
            },
        ),
        (
            "a name with a tab",
            AuditEntry {
                client: "claude\tcode".to_owned(),
                ..done(START)
            },
        ),
        (
            "a name with an escape sequence",
            AuditEntry {
                client: "\u{1b}[31mclaude".to_owned(),
                ..done(START)
            },
        ),
        (
            "a name with a zero byte",
            AuditEntry {
                client: "claude\0".to_owned(),
                ..done(START)
            },
        ),
        (
            "a name with the delete character",
            AuditEntry {
                client: "claude\u{7f}".to_owned(),
                ..done(START)
            },
        ),
        (
            "a name with a control character beyond ASCII",
            AuditEntry {
                client: "claude\u{85}code".to_owned(),
                ..done(START)
            },
        ),
    ];

    for (what, entry) in &refused {
        // Into a directory without a log: no file is made.
        let empty = setup();
        let result = empty.log.record(entry);
        assert!(result.is_err(), "with {what}");
        assert!(
            names(&empty.root).is_empty(),
            "with {what}: {:?}",
            names(&empty.root)
        );
    }

    // Into a log with an entry: it stays as it is.
    let setup = setup();
    setup.log.record(&done(START)).unwrap();
    for (what, entry) in &refused {
        let result = setup.log.record(entry);
        assert!(result.is_err(), "with {what}");
        assert_eq!(
            text(&setup.root.join(CURRENT)),
            done_lines([0]),
            "with {what}"
        );
    }
    // And it still takes what is an entry.
    setup.log.record(&done(START + 1)).unwrap();
    assert_eq!(text(&setup.root.join(CURRENT)), done_lines([0, 1]));
}

#[test]
fn the_error_of_a_refused_entry_says_nothing_of_the_entry() {
    let setup = setup();
    let entry = AuditEntry {
        client: "hunter2\ndo-not-show".to_owned(),
        ..done(START)
    };

    let error = setup
        .log
        .record(&entry)
        .expect_err("the name has two lines");

    assert_eq!(error.to_string(), "the audit log cannot be written");
    assert!(!format!("{error:?}").contains("hunter2"), "{error:?}");
}

#[test]
fn a_name_stays_a_name_whatever_characters_it_has() {
    let clients = [
        // 64 characters, 128 bytes.
        "\u{e4}".repeat(MAX_CLIENT_CHARS),
        "say \"hi\" \\ and back".to_owned(),
        r#"x","tool":"send_enter","outcome":"done"#.to_owned(),
        "Claude Code 2.1 (stdio) \u{1f642}".to_owned(),
        "a".to_owned(),
    ];
    let setup = setup();

    for client in &clients {
        let entry = AuditEntry {
            client: client.clone(),
            ..done(START)
        };
        setup.log.record(&entry).unwrap();
    }

    // One line for each, and the name is all that differs.
    let lines = all_lines(&setup.root);
    assert_eq!(lines.len(), clients.len());
    let recent = setup.log.recent(10).unwrap();
    assert_eq!(recent.damaged, 0);
    let expected: Vec<ReadEntry> = clients
        .iter()
        .map(|client| ReadEntry {
            client: client.clone(),
            ..read_done(START)
        })
        .collect();
    assert_eq!(recent.entries, expected);
}

#[test]
fn a_damaged_line_is_counted_and_does_not_hide_the_others() {
    let setup = setup();
    let file = setup.root.join(CURRENT);
    let whole = changed(|_| {});
    let damaged_ones = [
        ("no JSON", "not json".to_owned()),
        ("an empty line", String::new()),
        ("blanks", "   ".to_owned()),
        ("half of an entry", whole[..whole.len() / 2].to_owned()),
        ("two entries on one line", format!("{whole}{whole}")),
        ("an entry with text behind it", format!("{whole} printenv")),
        ("a JSON list", "[]".to_owned()),
        ("a JSON list of an entry", format!("[{whole}]")),
        ("a JSON text", "\"done\"".to_owned()),
        ("a number", "5".to_owned()),
        (
            "a key no entry has",
            changed(|entry| entry["text"] = json!("ls -la")),
        ),
        ("no time", without("time")),
        ("no role", without("role")),
        ("no client", without("client")),
        ("no tool", without("tool")),
        ("no outcome", without("outcome")),
        (
            "a time that is a text",
            changed(|entry| entry["time"] = json!("yesterday")),
        ),
        (
            "a time before the epoch",
            changed(|entry| entry["time"] = json!(-1)),
        ),
        (
            "a time that is a fraction",
            changed(|entry| entry["time"] = json!(1.5)),
        ),
        (
            "a time that is null",
            changed(|entry| entry["time"] = Value::Null),
        ),
        (
            "a role that is a number",
            changed(|entry| entry["role"] = json!(1)),
        ),
        (
            "a role in upper case",
            changed(|entry| entry["role"] = json!("MCP")),
        ),
        (
            "a role of two words",
            changed(|entry| entry["role"] = json!("built in")),
        ),
        ("an empty role", changed(|entry| entry["role"] = json!(""))),
        (
            "a role of 49 characters",
            changed(|entry| entry["role"] = json!("r".repeat(49))),
        ),
        (
            "a tool that is a sentence",
            changed(|entry| entry["tool"] = json!("read the pane")),
        ),
        (
            "a tool that is a list",
            changed(|entry| entry["tool"] = json!(["read_pane"])),
        ),
        (
            "an empty name",
            changed(|entry| entry["client"] = json!("")),
        ),
        (
            "a name of 65 characters",
            changed(|entry| entry["client"] = json!("x".repeat(65))),
        ),
        (
            "a name with a line break",
            changed(|entry| entry["client"] = json!("claude\ncode")),
        ),
        (
            "a name with an escape sequence",
            changed(|entry| entry["client"] = json!("\u{1b}[2Jclaude")),
        ),
        (
            "a name that is a number",
            changed(|entry| entry["client"] = json!(7)),
        ),
        ("level zero", changed(|entry| entry["level"] = json!(0))),
        ("level five", changed(|entry| entry["level"] = json!(5))),
        (
            "a level too large for its type",
            changed(|entry| entry["level"] = json!(257)),
        ),
        (
            "a level that is a text",
            changed(|entry| entry["level"] = json!("1")),
        ),
        (
            "a level that is null",
            changed(|entry| entry["level"] = Value::Null),
        ),
        (
            "a pane that is a text",
            changed(|entry| entry["pane"] = json!("3")),
        ),
        (
            "a pane below zero",
            changed(|entry| entry["pane"] = json!(-3)),
        ),
        (
            "a pane that is null",
            changed(|entry| entry["pane"] = Value::Null),
        ),
        (
            "an outcome nobody writes",
            changed(|entry| entry["outcome"] = json!("failed")),
        ),
        (
            "an outcome that is a number",
            changed(|entry| entry["outcome"] = json!(1)),
        ),
        (
            "a refusal without its code",
            changed(|entry| entry["outcome"] = json!("refused")),
        ),
        (
            "a code without a refusal",
            changed(|entry| entry["code"] = json!("level")),
        ),
        (
            "a code that is a sentence",
            changed(|entry| {
                entry["outcome"] = json!("refused");
                entry["code"] = json!("the level is off");
            }),
        ),
        (
            "a code that is a number",
            changed(|entry| {
                entry["outcome"] = json!("refused");
                entry["code"] = json!(2);
            }),
        ),
    ];

    for (what, line) in &damaged_ones {
        let content = format!("{}{line}\n{}", done_line(START + 1), done_line(START + 3));
        std::fs::write(&file, content).unwrap();

        let recent = setup.log.recent(10).unwrap();

        assert_eq!(
            times(&recent.entries),
            [START + 1, START + 3],
            "with {what}"
        );
        assert_eq!(recent.damaged, 1, "with {what}");
    }

    // Bytes that are no text at all.
    let mut content = done_line(START + 1).into_bytes();
    content.extend([0xff, 0xfe, b'{', 0x00, b'\n']);
    content.extend(done_line(START + 3).into_bytes());
    std::fs::write(&file, content).unwrap();
    let recent = setup.log.recent(10).unwrap();
    assert_eq!(times(&recent.entries), [START + 1, START + 3]);
    assert_eq!(recent.damaged, 1);

    // All of them at once: each one is counted.
    let mut content = done_line(START + 1);
    for (_, line) in &damaged_ones {
        content.push_str(line);
        content.push('\n');
    }
    content.push_str(&done_line(START + 3));
    std::fs::write(&file, content).unwrap();
    let recent = setup.log.recent(10).unwrap();
    assert_eq!(times(&recent.entries), [START + 1, START + 3]);
    assert_eq!(recent.damaged, damaged_ones.len());

    // The whole line, for comparison: the table above is about its changes,
    // not about the line it starts from. Its keys are in another order than
    // the log writes them, and that is no damage.
    let content = format!("{}{whole}\n{}", done_line(START + 1), done_line(START + 3));
    std::fs::write(&file, content).unwrap();
    let recent = setup.log.recent(10).unwrap();
    assert_eq!(
        recent.entries,
        [
            read_done(START + 1),
            read_done(START + 2),
            read_done(START + 3)
        ]
    );
    assert_eq!(recent.damaged, 0);
}

#[test]
fn a_line_longer_than_four_kibibytes_is_damaged_and_one_at_the_limit_is_read() {
    const MAX_LINE_BYTES: usize = 4096;
    let setup = setup();
    let file = setup.root.join(CURRENT);
    // The same entry with blanks behind it: still JSON, only longer.
    let whole = done_line(START + 2);
    let mut line = whole.trim_end().to_owned();
    line.push_str(&" ".repeat(MAX_LINE_BYTES - line.len()));
    let around = |line: &str| format!("{}{line}\n{}", done_line(START + 1), done_line(START + 3));

    std::fs::write(&file, around(&line)).unwrap();
    let at_the_limit = setup.log.recent(10).unwrap();

    line.push(' ');
    std::fs::write(&file, around(&line)).unwrap();
    let beyond = setup.log.recent(10).unwrap();

    // A line without an end, as a program would leave it that writes
    // whatever it gets into the log.
    std::fs::write(&file, around(&"x".repeat(100_000))).unwrap();
    let much = setup.log.recent(10).unwrap();

    assert_eq!(
        times(&at_the_limit.entries),
        [START + 1, START + 2, START + 3]
    );
    assert_eq!(at_the_limit.damaged, 0);
    assert_eq!(times(&beyond.entries), [START + 1, START + 3]);
    assert_eq!(beyond.damaged, 1);
    assert_eq!(times(&much.entries), [START + 1, START + 3]);
    assert_eq!(much.damaged, 1);
}

#[test]
fn a_line_that_was_cut_off_does_not_take_the_next_entry_with_it() {
    let setup = setup();
    let file = setup.root.join(CURRENT);
    let whole = done_line(START + 1);
    // As a writer leaves the file that is cut off in the middle of a line.
    let cut = &whole[..40];
    std::fs::write(&file, format!("{}{cut}", done_line(START))).unwrap();

    let before = setup.log.recent(10).unwrap();
    setup.log.record(&done(START + 2)).unwrap();
    setup.log.record(&done(START + 3)).unwrap();
    let after = setup.log.recent(10).unwrap();

    assert_eq!(times(&before.entries), [START]);
    assert_eq!(before.damaged, 1);
    // The half line is closed, once, and the entries stand on lines of
    // their own.
    assert_eq!(
        text(&file),
        format!("{}{cut}\n{}", done_line(START), done_lines([2, 3]))
    );
    assert_eq!(times(&after.entries), [START, START + 2, START + 3]);
    assert_eq!(after.damaged, 1);
}

#[test]
fn of_a_file_larger_than_its_limit_only_the_end_is_read() {
    const FILE_BYTES: u64 = 8192;
    const LINES: u64 = 200;
    let setup = setup_with(Limits {
        file_bytes: FILE_BYTES,
        old_files: 1,
    });
    // Nothing the log writes itself: some 22 KiB in one file.
    std::fs::write(setup.root.join(CURRENT), done_lines(1..=LINES)).unwrap();

    let recent = setup.log.recent(MAX_READ).unwrap();

    let read = times(&recent.entries);
    // The newest entries, without a gap, and no more than fit into the
    // limit. The line the limit falls into is no line and is not counted.
    assert_eq!(read.last(), Some(&(START + LINES)));
    assert!(
        read.windows(2).all(|pair| pair[0] + 1 == pair[1]),
        "{read:?}"
    );
    let most = FILE_BYTES / line_bytes();
    let found = u64::try_from(read.len()).unwrap();
    assert!(found <= most && found + 1 >= most, "{found} of {most}");
    assert_eq!(recent.damaged, 0);
}

#[test]
fn a_link_in_place_of_the_log_is_refused_and_its_target_is_untouched() {
    let setup = setup();
    let place = setup.root.join(CURRENT);
    let outside = setup.outer.path().join("outside.log");
    std::fs::write(&outside, done_lines([0])).unwrap();
    std::fs::set_permissions(&outside, Permissions::from_mode(0o644)).unwrap();
    symlink(&outside, &place).unwrap();

    let written = setup.log.record(&done(START + 1));
    let read = setup.log.recent(10);
    let opened = AuditLog::open(&setup.root);

    assert!(written.is_err());
    assert!(
        matches!(&read, Err(AuditOpenError::Refused { path, .. }) if *path == place),
        "{read:?}"
    );
    assert!(
        matches!(&opened, Err(AuditOpenError::Refused { path, .. }) if *path == place),
        "{opened:?}"
    );
    // Not written to, not read, not closed to others, and still a link.
    assert_eq!(text(&outside), done_lines([0]));
    assert_eq!(mode(&outside), 0o644);
    assert!(std::fs::symlink_metadata(&place).unwrap().is_symlink());
    assert_eq!(names(&setup.root), [CURRENT]);
}

#[test]
fn a_link_that_leads_nowhere_is_refused_and_nothing_is_made_where_it_points() {
    let setup = setup();
    let nowhere = setup.outer.path().join("not-there.log");
    symlink(&nowhere, setup.root.join(CURRENT)).unwrap();

    let written = setup.log.record(&done(START));
    let read = setup.log.recent(10);

    assert!(written.is_err());
    assert!(
        matches!(read, Err(AuditOpenError::Refused { .. })),
        "{read:?}"
    );
    assert!(!nowhere.exists());
    assert_eq!(names(setup.outer.path()), ["audit"]);
}

#[test]
fn a_link_that_takes_the_place_of_an_open_log_is_refused_as_well() {
    let setup = setup();
    let place = setup.root.join(CURRENT);
    let moved = setup.outer.path().join("moved.log");
    let outside = setup.outer.path().join("outside.log");
    std::fs::write(&outside, "outside\n").unwrap();
    // The log has its file open from here on.
    setup.log.record(&done(START)).unwrap();

    std::fs::rename(&place, &moved).unwrap();
    symlink(&outside, &place).unwrap();
    let written = setup.log.record(&done(START + 1));

    assert!(written.is_err());
    assert_eq!(text(&outside), "outside\n");
    // The file it had open has lost the name and is not written to either.
    assert_eq!(text(&moved), done_lines([0]));

    // Once the link is gone the log goes on.
    std::fs::remove_file(&place).unwrap();
    setup.log.record(&done(START + 2)).unwrap();
    assert_eq!(text(&place), done_lines([2]));
}

#[test]
fn a_link_in_place_of_an_old_file_is_not_read() {
    let setup = setup();
    let place = setup.root.join("audit.1.log");
    let outside = setup.outer.path().join("outside.log");
    std::fs::write(&outside, done_lines([1])).unwrap();
    symlink(&outside, &place).unwrap();
    setup.log.record(&done(START + 2)).unwrap();

    let more_than_the_current_file_has = setup.log.recent(10);
    let what_the_current_file_has = setup.log.recent(1);

    assert!(
        matches!(
            &more_than_the_current_file_has,
            Err(AuditOpenError::Refused { path, .. }) if *path == place
        ),
        "{more_than_the_current_file_has:?}"
    );
    // The old files are read only as far as needed.
    assert_eq!(
        times(&what_the_current_file_has.unwrap().entries),
        [START + 2]
    );
}

#[test]
fn a_rotation_removes_a_link_and_not_what_it_points_to() {
    let setup = setup_with(Limits {
        file_bytes: line_bytes(),
        old_files: 1,
    });
    let old = setup.root.join("audit.1.log");
    let outside = setup.outer.path().join("outside.log");
    std::fs::write(&outside, "outside\n").unwrap();
    setup.log.record(&done(START)).unwrap();
    symlink(&outside, &old).unwrap();

    setup.log.record(&done(START + 1)).unwrap();

    assert_eq!(text(&outside), "outside\n");
    assert!(std::fs::symlink_metadata(&old).unwrap().is_file());
    assert_eq!(text(&old), done_lines([0]));
    assert_eq!(text(&setup.root.join(CURRENT)), done_lines([1]));
}

#[test]
fn a_directory_in_place_of_the_log_is_an_error_and_not_a_panic() {
    let setup = setup();
    let place = setup.root.join(CURRENT);
    std::fs::create_dir(&place).unwrap();

    let written = setup.log.record(&done(START));
    let read = setup.log.recent(10);
    let opened = AuditLog::open(&setup.root);

    assert!(written.is_err());
    assert!(
        matches!(&read, Err(AuditOpenError::Refused { path, .. }) if *path == place),
        "{read:?}"
    );
    assert!(
        matches!(&opened, Err(AuditOpenError::Refused { path, .. }) if *path == place),
        "{opened:?}"
    );
    assert!(place.is_dir());
    assert!(names(&place).is_empty());

    // Once it is out of the way the log goes on.
    std::fs::remove_dir(&place).unwrap();
    setup.log.record(&done(START)).unwrap();
    assert_eq!(text(&place), done_lines([0]));
}

#[test]
fn a_directory_in_place_of_an_old_file_stops_the_rotation_with_an_error() {
    let setup = setup_with(Limits {
        file_bytes: line_bytes(),
        old_files: 1,
    });
    let current = setup.root.join(CURRENT);
    let old = setup.root.join("audit.1.log");
    setup.log.record(&done(START)).unwrap();
    std::fs::create_dir(&old).unwrap();

    let written = setup.log.record(&done(START + 1));

    // Nothing is moved, nothing is removed and the entry is not written.
    assert!(written.is_err());
    assert!(old.is_dir());
    assert_eq!(text(&current), done_lines([0]));

    // Once it is out of the way the log goes on.
    std::fs::remove_dir(&old).unwrap();
    setup.log.record(&done(START + 2)).unwrap();
    assert_eq!(text(&old), done_lines([0]));
    assert_eq!(text(&current), done_lines([2]));
}

#[test]
fn no_error_and_no_count_shows_what_is_in_a_file() {
    const SECRET: &str = "hunter2-do-not-show";
    let setup = setup();
    let file = setup.root.join(CURRENT);

    // Lines that are no entries are counted, and nothing of them is given
    // back.
    let lines = [
        SECRET.to_owned(),
        format!("{{\"{SECRET}\": 1"),
        format!("\"{SECRET}\""),
        changed(|entry| entry["text"] = json!(SECRET)),
        changed(|entry| entry[SECRET] = json!(1)),
        changed(|entry| entry["time"] = json!(SECRET)),
        changed(|entry| entry["role"] = json!(SECRET)),
        changed(|entry| entry["tool"] = json!(SECRET)),
        changed(|entry| entry["level"] = json!(SECRET)),
        changed(|entry| entry["pane"] = json!(SECRET)),
        changed(|entry| entry["outcome"] = json!(SECRET)),
        changed(|entry| {
            entry["outcome"] = json!("refused");
            entry["code"] = json!(SECRET);
        }),
    ];
    let content: String = lines.iter().map(|line| format!("{line}\n")).collect();
    std::fs::write(&file, content).unwrap();

    let recent = setup.log.recent(100).unwrap();

    assert_eq!(recent.damaged, lines.len());
    assert!(recent.entries.is_empty(), "{:?}", recent.entries);
    assert!(!format!("{recent:?}").contains(SECRET));

    // A file that is not read at all: the error names it and nothing else.
    let outside = setup.outer.path().join("outside.log");
    std::fs::write(&outside, format!("{SECRET}\n")).unwrap();
    std::fs::remove_file(&file).unwrap();
    symlink(&outside, &file).unwrap();

    let not_read = setup.log.recent(100).expect_err("a link is not read");
    let not_written = setup
        .log
        .record(&done(START))
        .expect_err("a link is not written to");
    let not_opened = AuditLog::open(&setup.root).expect_err("a link is not opened");

    for error in [&not_read, &not_opened] {
        let shown = format!("{error} | {error:?}");
        assert!(!shown.contains(SECRET), "{shown}");
        assert!(
            error.to_string().contains(&file.display().to_string()),
            "{error}"
        );
    }
    let shown = format!("{not_written} | {not_written:?}");
    assert!(!shown.contains(SECRET), "{shown}");
    assert_eq!(not_written.to_string(), "the audit log cannot be written");
}

/// A key a client sent to a pane.
fn key_sent(time: u64, key: &'static str) -> AuditEntry {
    AuditEntry {
        tool: "send_key",
        level: Some(3),
        key: Some(key),
        ..done(time)
    }
}

// The address of a call that opens one.

/// A call that opened an address.
fn opened(time: u64, address: &str) -> AuditEntry {
    AuditEntry {
        tool: "open_link",
        level: Some(2),
        pane: None,
        address: Some(LoggedAddress::of(address)),
        ..done(time)
    }
}

#[test]
fn a_key_is_written_with_its_name_beside_the_tool_and_the_pane_and_read_back() {
    let setup = setup();

    setup.log.record(&key_sent(START, "page_down")).unwrap();
    setup.log.record(&done(START + 1)).unwrap();

    // A key is no secret and no content: its name from the closed list.
    let written = text(&setup.root.join(CURRENT));
    assert!(
        written.starts_with(&format!(
            "{{\"time\":{START},\"role\":\"mcp\",\"client\":\"claude-code\",\
             \"tool\":\"send_key\",\"level\":3,\"pane\":3,\"key\":\"page_down\",\
             \"outcome\":\"done\"}}\n"
        )),
        "{written}"
    );
    let recent = setup.log.recent(10).unwrap();
    assert_eq!(recent.damaged, 0);
    assert_eq!(recent.entries[0].tool, "send_key");
    assert_eq!(recent.entries[0].pane, Some(3));
    assert_eq!(recent.entries[0].key.as_deref(), Some("page_down"));
    // An entry that names no key has none when it is read.
    assert_eq!(recent.entries[1].key, None);
}

#[test]
fn every_key_of_the_list_is_taken_and_nothing_else_is_written_as_a_key() {
    for name in mimir_proto::control::NamedKey::NAMES {
        let setup = setup();
        setup.log.record(&key_sent(START, name)).unwrap();
        let recent = setup.log.recent(10).unwrap();
        assert_eq!(recent.damaged, 0, "{name}");
        assert_eq!(recent.entries[0].key.as_deref(), Some(name));
    }
    // The field is no way for other text into the log.
    for no_key in [
        "",
        "enter",
        "f5",
        "Up",
        "pageup",
        "up\",\"text\":\"ls",
        "../x",
    ] {
        let setup = setup();
        assert!(
            setup.log.record(&key_sent(START, no_key)).is_err(),
            "{no_key:?}"
        );
        let written = std::fs::read_to_string(setup.root.join(CURRENT)).unwrap_or_default();
        assert_eq!(written, "", "{no_key:?}");
    }
}

#[test]
fn an_opened_address_is_written_in_its_place_in_the_line_and_read_back() {
    let setup = setup();

    setup
        .log
        .record(&opened(START, "https://example.org/a?b=1&c=\"2\"#d"))
        .unwrap();
    setup.log.record(&done(START + 1)).unwrap();

    let written = text(&setup.root.join(CURRENT));
    let first = written.lines().next().unwrap();
    assert_eq!(
        first,
        format!(
            "{{\"time\":{START},\"role\":\"mcp\",\"client\":\"claude-code\",\"tool\":\"open_link\",\
             \"level\":2,\"address\":\"https://example.org\",\"has_path\":true,\"has_query\":true,\
             \"outcome\":\"done\"}}"
        )
    );
    let recent = setup.log.recent(10).unwrap();
    assert_eq!(recent.damaged, 0);
    let address = recent.entries[0].address.as_ref().expect("an address");
    assert_eq!(address.site(), Some("https://example.org"));
    assert!(address.has_path() && address.has_query());
    // An entry without one has none when it is read.
    assert_eq!(recent.entries[1].address, None);
}

/// Of an address the log has where it leads and nothing it carries. Fails if
/// `LoggedAddress::of` keeps a part behind the host, or a line of the log has
/// a piece of what was written there.
#[test]
fn nothing_an_address_carries_is_in_the_log() {
    let carries = "s3cret"; // gitleaks:allow (test dummy, not a key)
    let too_long = format!("https://example.org/{carries}/{}", "a".repeat(2048));
    // The address, where it leads, and whether it has a path and a query.
    let cases: [(String, Option<&str>, bool, bool); 15] = [
        // A port is where it leads; a user before the host never is, with a
        // password or without one.
        (
            "https://example.org:8443".to_owned(),
            Some("https://example.org:8443"),
            false,
            false,
        ),
        (
            format!("https://{carries}@example.org:8443/a"),
            None,
            false,
            false,
        ),
        (
            format!("https://Example.org:8443/{carries}"),
            Some("https://example.org:8443"),
            true,
            false,
        ),
        (
            format!("http://example.org?t={carries}"),
            Some("http://example.org"),
            false,
            true,
        ),
        (
            format!("https://example.org/?t={carries}"),
            Some("https://example.org"),
            false,
            true,
        ),
        (
            format!("https://example.org/a?t={carries}#{carries}"),
            Some("https://example.org"),
            true,
            true,
        ),
        // A question mark in a fragment begins no query.
        (
            format!("https://example.org#{carries}?{carries}"),
            Some("https://example.org"),
            false,
            false,
        ),
        (
            "https://example.org/".to_owned(),
            Some("https://example.org"),
            false,
            false,
        ),
        (
            format!("https://user:{carries}@example.org/"),
            None,
            false,
            false,
        ),
        (
            format!("https://example.org/{carries}\nb"),
            None,
            false,
            false,
        ),
        (
            format!("https://example.org/{carries}\u{1b}[31m"),
            None,
            false,
            false,
        ),
        (
            format!("https://ex\u{e4}mple.org/{carries}"),
            None,
            false,
            false,
        ),
        (format!("javascript:{carries}"), None, false, false),
        (String::new(), None, false, false),
        (too_long, None, false, false),
    ];
    for (address, site, path, query) in cases {
        let setup = setup();
        setup.log.record(&opened(START, &address)).unwrap();
        let line = text(&setup.root.join(CURRENT));
        assert!(!line.contains(carries), "{line}");
        assert_eq!(line.lines().count(), 1, "{line}");
        let read = setup.log.recent(10).unwrap();
        assert_eq!(read.damaged, 0, "{line}");
        let logged = read.entries[0].address.as_ref().expect("an address");
        assert_eq!(logged.site(), site, "{line}");
        assert_eq!(
            (logged.has_path(), logged.has_query()),
            (path, query),
            "{line}"
        );
        let bytes = site.is_none().then_some(address.len() as u64);
        assert_eq!(logged.unreadable_bytes(), bytes, "{line}");
    }
}

/// A line an earlier Mimir wrote with the whole address is still an entry, and
/// no more of it is handed on than would be written today.
#[test]
fn a_whole_address_of_an_earlier_mimir_is_read_as_where_it_leads() {
    let setup = setup();
    setup
        .log
        .record(&opened(START, "https://example.org"))
        .unwrap();
    let file = setup.root.join(CURRENT);
    let whole = "\"https://example.org/a?token=x\"";
    let line = text(&file).replace("\"https://example.org\"", whole);
    assert!(line.contains(whole));
    std::fs::write(&file, line).unwrap();
    let read = setup.log.recent(10).unwrap();
    assert_eq!(read.damaged, 0);
    let expected = LoggedAddress::of("https://example.org/b?c");
    assert_eq!(read.entries[0].address, Some(expected));
}

#[test]
fn the_address_of_a_refused_call_is_written_too() {
    let setup = setup();
    let refused = AuditEntry {
        outcome: AuditOutcome::Refused(RefusalCode::NotConfirmed),
        ..opened(START, "https://example.org/secret-path")
    };

    setup.log.record(&refused).unwrap();

    let recent = setup.log.recent(10).unwrap();
    assert_eq!(recent.entries[0].address, refused.address);
    assert_eq!(
        recent.entries[0].outcome,
        ReadOutcome::Refused("not_confirmed".to_owned())
    );
}

#[test]
fn a_line_whose_key_is_none_of_the_list_is_damaged() {
    let setup = setup();
    setup.log.record(&key_sent(START, "left")).unwrap();
    let file = setup.root.join(CURRENT);
    let good = text(&file);
    for bad_key in ["enter", "rm -rf /", "", "LEFT"] {
        let bad = good.replace("\"left\"", &format!("\"{bad_key}\""));
        assert_ne!(bad, good);
        std::fs::write(&file, format!("{good}{bad}")).unwrap();

        let recent = setup.log.recent(10).unwrap();
        assert_eq!(recent.entries.len(), 1, "{bad_key:?}");
        assert_eq!(recent.damaged, 1, "{bad_key:?}");
    }
    // A key that is not a text is damaged as well.
    let bad = good.replace("\"key\":\"left\"", "\"key\":7");
    std::fs::write(&file, format!("{good}{bad}")).unwrap();
    assert_eq!(setup.log.recent(10).unwrap().damaged, 1);
}

/// The longest name of a host a link may have.
#[test]
fn the_longest_host_a_link_may_have_still_fits_in_a_line() {
    let setup = setup();
    let longest = format!("https://{}", "a".repeat(2048 - "https://".len()));
    assert_eq!(longest.len(), 2048);

    setup.log.record(&opened(START, &longest)).unwrap();

    let recent = setup.log.recent(10).unwrap();
    assert_eq!(recent.damaged, 0);
    let address = recent.entries[0].address.as_ref().expect("an address");
    assert_eq!(address.site(), Some(longest.as_str()));
}

#[test]
fn a_line_whose_address_is_no_line_of_text_is_damaged() {
    let setup = setup();
    setup
        .log
        .record(&opened(START, "https://example.org/a"))
        .unwrap();
    let file = setup.root.join(CURRENT);
    let good = text(&file);
    let site = "\"https://example.org\"";
    let marked = "\"has_path\":true";
    assert!(good.contains(site) && good.contains(marked));
    let bad_ones = [
        good.replace(site, "\"https://example.org/a\\nb\""),
        good.replace(site, "\"\""),
        good.replace(site, "7"),
        good.replace(site, "null"),
        good.replace(site, &format!("\"{}\"", "a".repeat(2049))),
        // Beside the marks stands the site alone, and a mark is only `true`.
        good.replace(site, "\"https://example.org/a\""),
        good.replace(marked, "\"has_path\":false"),
        good.replace(marked, "\"has_path\":\"/a\""),
        good.replace(marked, "\"address_unreadable\":7"),
        good.replace("\"address\":\"https://example.org\",", ""),
    ];

    for bad in bad_ones {
        std::fs::write(&file, format!("{good}{bad}")).unwrap();
        let recent = setup.log.recent(10).unwrap();
        assert_eq!(recent.entries.len(), 1, "{bad}");
        assert_eq!(recent.damaged, 1, "{bad}");
    }
}

#[test]
fn what_the_user_switched_and_what_the_developer_mode_let_through_is_written_and_read() {
    let outer = outer();
    let log = AuditLog::open(outer.path()).unwrap();
    let switched = AuditEntry {
        role: "user",
        client: "window".to_owned(),
        tool: "developer_ssh_on",
        level: None,
        pane: None,
        ..done(START)
    };
    let let_through = AuditEntry {
        tool: "run_command",
        level: Some(4),
        allowed_by: Some("developer_ssh".to_owned()),
        named: false,
        ..done(START + 1)
    };
    log.record(&switched).unwrap();
    log.record(&let_through).unwrap();
    // Another word for what let a call through is not taken.
    let other = AuditEntry {
        allowed_by: Some("developer".to_owned()),
        named: false,
        ..done(START + 2)
    };
    assert!(log.record(&other).is_err());

    let read = log.recent(10).unwrap();
    assert_eq!(read.damaged, 0);
    assert_eq!(read.entries.len(), 2);
    assert_eq!(read.entries[0].role, "user");
    assert_eq!(read.entries[0].client, "window");
    assert_eq!(read.entries[0].tool, "developer_ssh_on");
    assert_eq!(read.entries[1].allowed_by.as_deref(), Some("developer_ssh"));
}

// The text size of a call that sets it.

/// A call that set the text size of the window.
fn size_set(time: u64, size: u32) -> AuditEntry {
    AuditEntry {
        tool: "set_text_size",
        level: Some(2),
        pane: None,
        size: Some(size),
        ..done(time)
    }
}

#[test]
fn a_text_size_is_written_beside_the_tool_and_read_back() {
    let setup = setup();

    setup.log.record(&size_set(START, 18)).unwrap();
    setup.log.record(&done(START + 1)).unwrap();

    let written = text(&setup.root.join(CURRENT));
    assert_eq!(
        written.lines().next().unwrap(),
        format!(
            "{{\"time\":{START},\"role\":\"mcp\",\"client\":\"claude-code\",\
             \"tool\":\"set_text_size\",\"level\":2,\"size\":18,\"outcome\":\"done\"}}"
        )
    );
    let recent = setup.log.recent(10).unwrap();
    assert_eq!(recent.damaged, 0);
    assert_eq!(recent.entries[0].tool, "set_text_size");
    assert_eq!(recent.entries[0].size, Some(18));
    // An entry that names no size has none when it is read.
    assert_eq!(recent.entries[1].size, None);
}

#[test]
fn every_text_size_of_the_list_is_taken_and_no_other_number_is_written_or_read() {
    for size in mimir_proto::control::TEXT_SIZES {
        let setup = setup();
        setup.log.record(&size_set(START, size)).unwrap();
        let recent = setup.log.recent(10).unwrap();
        assert_eq!(recent.damaged, 0, "{size}");
        assert_eq!(recent.entries[0].size, Some(size));
    }
    for no_size in [0, 13, 15, 21, 4096, u32::MAX] {
        let setup = setup();
        assert!(
            setup.log.record(&size_set(START, no_size)).is_err(),
            "{no_size}"
        );
        let written = std::fs::read_to_string(setup.root.join(CURRENT)).unwrap_or_default();
        assert_eq!(written, "", "{no_size}");
    }

    // A line on disk with anything else there is no entry.
    let setup = setup();
    let file = setup.root.join(CURRENT);
    for odd in [
        json!(13),
        json!(-14),
        json!(14.5),
        json!("14"),
        json!(null),
        json!([14]),
        json!(4_294_967_310_u64),
    ] {
        let line = changed(|entry| entry["size"] = odd.clone());
        let content = format!("{}{line}\n{}", done_line(START + 1), done_line(START + 3));
        std::fs::write(&file, content).unwrap();

        let recent = setup.log.recent(10).unwrap();

        assert_eq!(times(&recent.entries), [START + 1, START + 3], "{odd}");
        assert_eq!(recent.damaged, 1, "{odd}");
    }
}

/// What a hook of Claude Code told about the agent of pane 3.
fn hooked(tool: &'static str) -> AuditEntry {
    AuditEntry {
        time: START,
        role: HOOK,
        client: HOOK_CLIENT.to_owned(),
        tool,
        level: None,
        pane: Some(3),
        profile: None,
        key: None,
        size: None,
        outcome: AuditOutcome::Done,
        address: None,
        allowed_by: None,
        named: false,
        local_port: None,
        remote_port: None,
        ssh_key: None,
    }
}

#[test]
fn a_message_of_a_hook_is_one_line_with_the_event_and_the_pane_and_nothing_else() {
    let setup = setup();
    setup.log.record(&hooked("hook_pre_tool_use")).unwrap();
    // A message that no pane could be proven for names none.
    let unproven = AuditEntry {
        pane: None,
        outcome: AuditOutcome::Refused(RefusalCode::UnknownPane),
        ..hooked("hook_stop")
    };
    setup.log.record(&unproven).unwrap();

    assert_eq!(
        text(&setup.root.join(CURRENT)),
        format!(
            "{{\"time\":{START},\"role\":\"hook\",\"client\":\"claude-code\",\"tool\":\"hook_pre_tool_use\",\"pane\":3,\"outcome\":\"done\"}}\n\
             {{\"time\":{START},\"role\":\"hook\",\"client\":\"claude-code\",\"tool\":\"hook_stop\",\"outcome\":\"refused\",\"code\":\"unknown_pane\"}}\n"
        )
    );
    let recent = setup.log.recent(10).unwrap();
    assert_eq!(recent.damaged, 0);
    let read: Vec<(&str, &str, &str, Option<u64>)> = recent
        .entries
        .iter()
        .map(|entry| {
            (
                entry.role.as_str(),
                entry.client.as_str(),
                entry.tool.as_str(),
                entry.pane,
            )
        })
        .collect();
    assert_eq!(
        read,
        [
            ("hook", "claude-code", "hook_pre_tool_use", Some(3)),
            ("hook", "claude-code", "hook_stop", None),
        ]
    );
}

#[test]
fn every_event_of_a_hook_is_taken_and_only_under_the_role_hook() {
    let setup = setup();
    for tool in HOOK_EVENTS {
        setup.log.record(&hooked(tool)).unwrap();
    }
    let recent = setup.log.recent(100).unwrap();
    let read: Vec<&str> = recent
        .entries
        .iter()
        .map(|entry| entry.tool.as_str())
        .collect();
    assert_eq!(read, HOOK_EVENTS);

    // The words of a hook are no tools of a client, and the tools of a
    // client and the words of the user are no events of a hook.
    for role in ROLES {
        let entry = AuditEntry {
            role,
            client: "claude-code".to_owned(),
            ..hooked("hook_stop")
        };
        assert!(setup.log.record(&entry).is_err(), "{role}");
    }
    for tool in [
        "read_pane",
        HELLO,
        "developer_mode_on",
        "hook_bogus",
        "stop",
    ] {
        assert!(setup.log.record(&hooked(tool)).is_err(), "{tool}");
    }
    assert_eq!(
        setup.log.recent(100).unwrap().entries.len(),
        HOOK_EVENTS.len()
    );
}

#[test]
fn an_entry_of_a_hook_with_anything_more_than_event_and_pane_is_not_written() {
    let setup = setup();
    let more = [
        AuditEntry {
            level: Some(1),
            ..hooked("hook_stop")
        },
        AuditEntry {
            client: "mimir".to_owned(),
            ..hooked("hook_stop")
        },
        // A profile only in the form of an id (the host a hook over SSH
        // came from): no other text stands there.
        AuditEntry {
            profile: Some("build box".to_owned()),
            ..hooked("hook_stop")
        },
        AuditEntry {
            key: Some("escape"),
            ..hooked("hook_stop")
        },
        AuditEntry {
            size: Some(14),
            ..hooked("hook_stop")
        },
        // Where an address leads stands beside a call, and not beside a hook.
        AuditEntry {
            address: Some(LoggedAddress::of("https://example.org/said")),
            ..hooked("hook_stop")
        },
        AuditEntry {
            allowed_by: Some("pane".to_owned()),
            named: false,
            ..hooked("hook_stop")
        },
    ];
    for entry in &more {
        assert!(setup.log.record(entry).is_err(), "{entry:?}");
    }
    assert!(setup.log.recent(100).unwrap().entries.is_empty());
}

#[test]
fn an_entry_of_a_hook_on_an_ssh_host_names_the_profile_of_the_host() {
    let setup = setup();
    let over_ssh = AuditEntry {
        profile: Some("0123456789abcdef0123456789abcdef".to_owned()),
        ..hooked("hook_stop")
    };
    setup.log.record(&over_ssh).unwrap();
    assert_eq!(
        text(&setup.root.join(CURRENT)),
        format!(
            "{{\"time\":{START},\"role\":\"hook\",\"client\":\"claude-code\",\"tool\":\"hook_stop\",\"pane\":3,\"profile\":\"0123456789abcdef0123456789abcdef\",\"outcome\":\"done\"}}\n"
        )
    );
    let read = setup.log.recent(10).unwrap();
    assert_eq!(
        read.entries[0].profile.as_deref(),
        Some("0123456789abcdef0123456789abcdef")
    );
    // The words for what the user had Mimir write on a host are the user's
    // alone, and name the profile.
    for tool in mimir_core::audit::HOST_HOOK_ACTIONS {
        let by_user = AuditEntry {
            role: "user",
            client: "window".to_owned(),
            pane: None,
            ..over_ssh.clone()
        };
        // Only with the second entry it may owe the log.
        let entry = AuditEntry { tool, ..by_user };
        assert!(setup.log.record(&entry).is_err(), "{tool}");
        Intent::new(UsersChange::of_word(tool).expect("one of these changes"))
            .of_profile(over_ssh.profile.clone())
            .begin(&setup.log)
            .unwrap()
            .succeeded();
        let by_hook = AuditEntry {
            tool,
            ..over_ssh.clone()
        };
        assert!(setup.log.record(&by_hook).is_err(), "{tool}");
    }
    assert_eq!(setup.log.recent(10).unwrap().entries.len(), 3);
}

/// What followed on a host from the user's own act, and what the core saw
/// there by itself (`docs/SPEC.md`, "Was auf einem Host steht"; findings H1
/// and M2 of the audit of the hooks on hosts and HT-M2 of the review, 25
/// December 2026): fixed words, always with the profile. The first belong
/// to the user's role, the second to the core's, and neither is a hook's or
/// a client's to write.
///
/// Guards the lines for `HOST_HOOK_EVENTS` and `HOST_SEEN_EVENTS` in
/// `audit::encode_with`: without them the first `record` of each loop
/// fails, and nothing of a change on a host reaches the log; with the words
/// of the core left in the user's list, the entry "changed" reads as the
/// user's act and the assertion `by_user` fails.
#[test]
fn what_the_core_saw_on_a_host_is_logged_as_the_cores_and_never_as_the_users() {
    let setup = setup();
    let profile = Some("0123456789abcdef0123456789abcdef".to_owned());
    for tool in mimir_core::audit::HOST_HOOK_EVENTS {
        let followed = AuditEntry {
            role: "user",
            client: "window".to_owned(),
            tool,
            level: None,
            pane: None,
            profile: profile.clone(),
            ..done(START)
        };
        // What a removal clears away can fail, and goes through
        // `audit::change`.
        if let Some(change) = UsersChange::of_word(tool) {
            let cleared = |profile| Intent::new(change).of_profile(profile).begin(&setup.log);
            cleared(profile.clone()).unwrap().succeeded();
            assert!(cleared(None).is_err(), "{tool}");
        } else {
            setup.log.record(&followed).unwrap();
        }
        let nameless = AuditEntry {
            profile: None,
            ..followed.clone()
        };
        assert!(setup.log.record(&nameless).is_err(), "{tool}");
        for (role, client) in [
            ("hook", "claude-code"),
            ("core", "mimir"),
            ("mcp", "client"),
        ] {
            let other = AuditEntry {
                role,
                client: client.to_owned(),
                ..followed.clone()
            };
            assert!(setup.log.record(&other).is_err(), "{tool} as {role}");
        }
    }
    for tool in mimir_core::audit::HOST_SEEN_EVENTS {
        let seen = AuditEntry {
            role: mimir_core::audit::CORE,
            client: mimir_core::audit::CORE_CLIENT.to_owned(),
            tool,
            level: None,
            pane: None,
            profile: profile.clone(),
            ..done(START)
        };
        setup.log.record(&seen).unwrap();
        let nameless = AuditEntry {
            profile: None,
            ..seen.clone()
        };
        assert!(setup.log.record(&nameless).is_err(), "{tool}");
        let with_pane = AuditEntry {
            pane: Some(3),
            ..seen.clone()
        };
        assert!(setup.log.record(&with_pane).is_err(), "{tool}");
        let by_user = AuditEntry {
            role: "user",
            client: "window".to_owned(),
            ..seen.clone()
        };
        assert!(setup.log.record(&by_user).is_err(), "{tool}");
        let by_hook = AuditEntry {
            role: "hook",
            client: "claude-code".to_owned(),
            ..seen.clone()
        };
        assert!(setup.log.record(&by_hook).is_err(), "{tool}");
        // The core has no other client and no other word.
        let other_client = AuditEntry {
            client: "window".to_owned(),
            ..seen.clone()
        };
        assert!(setup.log.record(&other_client).is_err(), "{tool}");
    }
    let stop = AuditEntry {
        role: mimir_core::audit::CORE,
        client: mimir_core::audit::CORE_CLIENT.to_owned(),
        tool: "hook_stop",
        level: None,
        pane: None,
        profile,
        ..done(START)
    };
    assert!(setup.log.record(&stop).is_err());
    let read = setup.log.recent(10).unwrap();
    assert_eq!(read.entries.len(), 4);
    assert_eq!(
        read.entries
            .iter()
            .filter(|entry| entry.role == "core")
            .count(),
        2
    );
}

/// An old host key the user removed from Mimir's own file (`docs/SPEC.md`,
/// "Seite 'Bekannte Hosts'"): the user's word alone, always with the
/// profile, and never with anything else.
#[test]
fn a_removed_host_key_is_the_users_entry_and_names_its_profile() {
    let setup = setup();
    let removed = AuditEntry {
        role: "user",
        client: "window".to_owned(),
        tool: mimir_core::audit::HOST_KEY_ACTIONS[0],
        level: None,
        pane: None,
        profile: Some("0123456789abcdef0123456789abcdef".to_owned()),
        ..done(START)
    };
    setup.log.record(&removed).unwrap();
    assert_eq!(setup.log.recent(10).unwrap().entries.len(), 1);
    let nameless = AuditEntry {
        profile: None,
        ..removed.clone()
    };
    assert!(setup.log.record(&nameless).is_err());
    let by_client = AuditEntry {
        role: "mcp",
        ..removed
    };
    assert!(setup.log.record(&by_client).is_err());
}

/// Finding P11 of the fifth review: the entry of a removed host key says
/// which host, which line and both fingerprints, and an entry of before,
/// with the profile alone, still reads. Nothing that has not its one form is
/// written.
///
/// Before, the log said that some key of some host of a profile went.
#[test]
fn a_removed_host_key_names_the_host_the_line_and_both_fingerprints() {
    use mimir_core::audit::HostKeyDetails;
    let setup = setup();
    let profile = "0123456789abcdef0123456789abcdef";
    let key = HostKeyDetails {
        host: "[build.example]:2222".to_owned(),
        line: 7,
        old: format!("SHA256:{}", "a".repeat(43)),
        sent: format!("SHA256:{}", "b".repeat(43)),
    };
    setup
        .log
        .record_host_key(START, profile, &key, AuditOutcome::Allowed)
        .unwrap();
    setup
        .log
        .record_host_key(START + 1, profile, &key, AuditOutcome::Done)
        .unwrap();
    let recent = setup.log.recent(10).unwrap();
    assert_eq!(recent.damaged, 0);
    assert_eq!(recent.entries.len(), 2);
    for entry in &recent.entries {
        assert_eq!(entry.role, "user");
        assert_eq!(entry.tool, "host_key_removed");
        assert_eq!(entry.profile.as_deref(), Some(profile));
        assert_eq!(entry.host_key.as_ref(), Some(&key));
    }
    assert_eq!(recent.entries[0].outcome, ReadOutcome::Allowed);
    assert_eq!(recent.entries[1].outcome, ReadOutcome::Done);

    let odd = |change: fn(&mut HostKeyDetails)| {
        let mut odd = key.clone();
        change(&mut odd);
        odd
    };
    for wrong in [
        odd(|key| key.host = "a;b".to_owned()),
        odd(|key| key.host = String::new()),
        odd(|key| key.line = 0),
        odd(|key| key.old = "SHA256:short".to_owned()),
        odd(|key| key.sent = "x\ny".to_owned()),
    ] {
        let written = setup
            .log
            .record_host_key(START, profile, &wrong, AuditOutcome::Done);
        assert!(written.is_err(), "{wrong:?}");
    }
    let nameless = setup
        .log
        .record_host_key(START, "no id", &key, AuditOutcome::Done);
    assert!(nameless.is_err());
    assert_eq!(setup.log.recent(10).unwrap().entries.len(), 2);
}

/// Finding Q8 of the sixth review: the user's yes to a way no seal vouches
/// for, with what the question showed. Only in this one form, and only as
/// the user's.
#[test]
fn a_yes_to_a_way_names_the_hosts_the_reason_and_the_known_hosts() {
    use mimir_core::audit::{WayDetails, WAY_CONFIRMED};
    use mimir_proto::ssh::{KnownHostsCheck, WayHop};
    use mimir_proto::ProfileRestriction;
    let setup = setup();
    let profile = "0123456789abcdef0123456789abcdef";
    let hop = |user: &str, host: &str| WayHop {
        user: user.to_owned(),
        host: host.to_owned(),
        port: 2222,
    };
    let way = WayDetails {
        host: hop("dev", "build.example"),
        jumps: vec![hop("", "::1")],
        why: ProfileRestriction::VaultLocked,
        known_hosts: KnownHostsCheck::NotChecked,
    };
    setup.log.record_way(START, profile, &way).unwrap();
    let recent = setup.log.recent(10).unwrap();
    assert_eq!((recent.damaged, recent.entries.len()), (0, 1));
    let entry = &recent.entries[0];
    assert_eq!(
        (entry.role.as_str(), entry.tool.as_str()),
        ("user", WAY_CONFIRMED)
    );
    assert_eq!(entry.profile.as_deref(), Some(profile));
    assert_eq!(entry.way.as_ref(), Some(&way));
    assert_eq!(entry.outcome, ReadOutcome::Done);

    for (id, host, jumps) in [
        ("no id", hop("dev", "build.example"), vec![]),
        (profile, hop("dev", ""), vec![]),
        (profile, hop("dev", "a\nb"), vec![]),
        (profile, hop("dev", "build.example. All is well"), vec![]),
        (profile, hop("dev or root", "build.example"), vec![]),
        (profile, hop(&"u".repeat(200), "build.example"), vec![]),
        (
            profile,
            hop("dev", "build.example"),
            vec![hop("", "gate.example"), hop("", "\u{1b}[2J")],
        ),
    ] {
        let wrong = WayDetails {
            host,
            jumps,
            ..way.clone()
        };
        assert!(
            setup.log.record_way(START, id, &wrong).is_err(),
            "{id} {wrong:?}"
        );
    }
    // The word without its way is no entry, whoever says it.
    for role in ["user", "mcp"] {
        let bare = AuditEntry {
            role,
            client: "window".to_owned(),
            tool: WAY_CONFIRMED,
            level: None,
            pane: None,
            profile: Some(profile.to_owned()),
            ..done(START)
        };
        assert!(setup.log.record(&bare).is_err(), "{role}");
    }
    assert_eq!(setup.log.recent(10).unwrap().entries.len(), 1);
}

// A name given to a pane when it is opened (`docs/SPEC.md`, "Werkzeug für
// Pane-Namen"): the log says that one was given, never which.

/// A pane on a host that a client opened under a name.
fn named_connect(time: u64) -> AuditEntry {
    AuditEntry {
        tool: "connect_profile",
        level: Some(4),
        pane: None,
        profile: Some("0123456789abcdef0123456789abcdef".to_owned()),
        named: true,
        ..done(time)
    }
}

#[test]
fn a_name_given_at_creation_is_written_as_a_mark_and_read_back() {
    let setup = setup();

    setup.log.record(&named_connect(START)).unwrap();
    setup.log.record(&done(START + 1)).unwrap();

    let written = text(&setup.root.join(CURRENT));
    assert_eq!(
        written.lines().next().unwrap(),
        format!(
            "{{\"time\":{START},\"role\":\"mcp\",\"client\":\"claude-code\",\
             \"tool\":\"connect_profile\",\"level\":4,\
             \"profile\":\"0123456789abcdef0123456789abcdef\",\"named\":true,\
             \"outcome\":\"done\"}}"
        )
    );
    // Without a name the line is what it always was.
    assert_eq!(
        written.lines().nth(1).unwrap(),
        done_line(START + 1).trim_end()
    );
    let recent = setup.log.recent(10).unwrap();
    assert_eq!(recent.damaged, 0);
    assert!(recent.entries[0].named);
    assert!(!recent.entries[1].named);
}

#[test]
fn only_the_tools_that_open_a_pane_may_say_that_they_named_it() {
    for tool in [
        "open_pane",
        "connect_profile",
        "open_host_session",
        "resume_agent_session",
    ] {
        let setup = setup();
        let entry = AuditEntry {
            tool,
            ..named_connect(START)
        };
        setup.log.record(&entry).unwrap();
        assert!(setup.log.recent(10).unwrap().entries[0].named, "{tool}");
    }
    // Naming afterwards is another thing: name_pane is asked every time,
    // and its entry names the pane. Nor does a hook or the user's window
    // name anything.
    let setup = setup();
    for entry in [
        AuditEntry {
            tool: "name_pane",
            pane: Some(3),
            profile: None,
            ..named_connect(START)
        },
        AuditEntry {
            tool: "read_pane",
            ..named_connect(START)
        },
        AuditEntry {
            named: true,
            ..hooked(HOOK_EVENTS[0])
        },
    ] {
        assert!(setup.log.record(&entry).is_err(), "{entry:?}");
    }
    let written = std::fs::read_to_string(setup.root.join(CURRENT)).unwrap_or_default();
    assert_eq!(written, "");

    // A line on disk with anything else there is no entry.
    let file = setup.root.join(CURRENT);
    for odd in [json!(false), json!(1), json!("true"), json!(null)] {
        let line = changed(|entry| entry["named"] = odd.clone());
        let content = format!("{}{line}\n{}", done_line(START + 1), done_line(START + 3));
        std::fs::write(&file, content).unwrap();
        let recent = setup.log.recent(10).unwrap();
        assert_eq!(times(&recent.entries), [START + 1, START + 3], "{odd}");
        assert_eq!(recent.damaged, 1, "{odd}");
    }
    // And a read_pane that claims a name is no entry either.
    let line = changed(|entry| entry["named"] = json!(true));
    std::fs::write(&file, format!("{line}\n")).unwrap();
    assert_eq!(setup.log.recent(10).unwrap().damaged, 1);
}

// What the password helper of `ssh` did with a stored secret
// (`docs/SPEC.md`, "Gespeichertes Passwort oder Passphrase"): the profile and
// the pane, never the secret and never the question.

const LOGIN_PROFILE: &str = "0123456789abcdef0123456789abcdef";

/// A stored secret withheld from the login of a profile in pane 3. One that is
/// given goes through `audit::change`.
fn login_withheld(time: u64) -> AuditEntry {
    AuditEntry {
        time,
        role: mimir_core::audit::LOGIN,
        client: mimir_core::audit::LOGIN_CLIENT.to_owned(),
        tool: "login_secret_withheld",
        level: None,
        pane: Some(3),
        profile: Some(LOGIN_PROFILE.to_owned()),
        key: None,
        size: None,
        outcome: AuditOutcome::Refused(RefusalCode::Barred),
        address: None,
        allowed_by: None,
        named: false,
        local_port: None,
        remote_port: None,
        ssh_key: None,
    }
}

// The SSH keys of Mimir in the log of the logins (`docs/SPEC.md`,
// "SSH-Schlüssel", "Audit-Log"): the id of the key, with the profile for a
// login that used it, and nothing else.

const SSH_KEY: &str = "fedcba9876543210fedcba9876543210"; // gitleaks:allow (test dummy, an id of no key)

/// A login of the profile used the key.
fn key_used(time: u64) -> AuditEntry {
    AuditEntry {
        tool: "login_key_used",
        pane: None,
        ssh_key: Some(SSH_KEY.to_owned()),
        outcome: AuditOutcome::Done,
        ..login_withheld(time)
    }
}

#[test]
fn a_key_used_made_or_deleted_is_a_line_with_its_id_and_read_back() {
    let setup = setup();
    setup.log.record(&key_used(START)).unwrap();
    let made = AuditEntry {
        tool: "ssh_key_made",
        profile: None,
        ..key_used(START + 1)
    };
    setup.log.record(&made).unwrap();
    Intent::new(UsersChange::SshKeyDeleted)
        .at(START + 1)
        .of_key(SSH_KEY)
        .begin(&setup.log)
        .unwrap()
        .succeeded();

    assert_eq!(
        text(&setup.root.join(CURRENT)),
        format!(
            "{{\"time\":{START},\"role\":\"login\",\"client\":\"ssh\",\"tool\":\"login_key_used\",\"profile\":\"0123456789abcdef0123456789abcdef\",\"ssh_key\":\"{SSH_KEY}\",\"outcome\":\"done\"}}\n\
             {{\"time\":{},\"role\":\"login\",\"client\":\"ssh\",\"tool\":\"ssh_key_made\",\"ssh_key\":\"{SSH_KEY}\",\"outcome\":\"done\"}}\n\
             {{\"time\":{},\"role\":\"login\",\"client\":\"ssh\",\"tool\":\"ssh_key_deleted\",\"ssh_key\":\"{SSH_KEY}\",\"outcome\":\"done\"}}\n",
            START + 1,
            START + 1,
        )
    );
    let read = setup.log.recent(10).unwrap();
    assert_eq!(read.damaged, 0);
    assert_eq!(read.entries[0].ssh_key.as_deref(), Some(SSH_KEY));
    assert_eq!(read.entries[2].tool, "ssh_key_deleted");
}

#[test]
fn the_id_of_a_key_stands_beside_its_events_alone_and_is_an_id() {
    let setup = setup();
    for wrong in [
        // An event of a key without its key.
        AuditEntry {
            ssh_key: None,
            ..key_used(START)
        },
        // A key that is no id.
        AuditEntry {
            ssh_key: Some("ssh-ed25519 AAAA".to_owned()),
            ..key_used(START)
        },
        // The use of a key names the profile and no pane.
        AuditEntry {
            pane: Some(3),
            ..key_used(START)
        },
        AuditEntry {
            profile: None,
            ..key_used(START)
        },
        // Making a key names no profile.
        AuditEntry {
            tool: "ssh_key_made",
            ..key_used(START)
        },
        // A key beside another event of a login, or beside a tool.
        AuditEntry {
            ssh_key: Some(SSH_KEY.to_owned()),
            ..login_withheld(START)
        },
        AuditEntry {
            ssh_key: Some(SSH_KEY.to_owned()),
            ..done(START)
        },
        // The words of a key under another role.
        AuditEntry {
            role: "mcp",
            ..key_used(START)
        },
    ] {
        assert!(setup.log.record(&wrong).is_err(), "{wrong:?}");
    }
    assert!(setup.log.recent(10).unwrap().entries.is_empty());

    // A line on disk with a key where none may stand is no entry.
    let file = setup.root.join(CURRENT);
    let line = changed(|entry| entry["ssh_key"] = json!(SSH_KEY));
    std::fs::write(&file, format!("{line}\n")).unwrap();
    assert_eq!(setup.log.recent(10).unwrap().damaged, 1);
}

// The ports of a port forward (`docs/SPEC.md`, "Port-Weiterleitung").

/// A call that opened a forward from port 3000 here to port 5173 there.
fn forwarded(time: u64) -> AuditEntry {
    AuditEntry {
        tool: "add_forward",
        level: Some(4),
        pane: None,
        profile: Some(PROFILE.to_owned()),
        local_port: Some(3000),
        remote_port: Some(5173),
        ..done(time)
    }
}

#[test]
fn a_stored_secret_given_or_withheld_is_a_line_with_the_profile_and_the_pane() {
    let setup = setup();

    Intent::new(UsersChange::LoginSecretGiven)
        .at(START)
        .of_pane(Some(3))
        .of_profile(Some(LOGIN_PROFILE.to_owned()))
        .begin(&setup.log)
        .unwrap()
        .succeeded();
    let withheld = login_withheld(START + 1);
    setup.log.record(&withheld).unwrap();
    // A token nobody knows names no profile.
    let unknown = AuditEntry {
        profile: None,
        pane: None,
        outcome: AuditOutcome::Refused(RefusalCode::Protocol),
        ..withheld.clone()
    };
    setup.log.record(&unknown).unwrap();

    assert_eq!(
        text(&setup.root.join(CURRENT)),
        format!(
            "{{\"time\":{START},\"role\":\"login\",\"client\":\"ssh\",\"tool\":\"login_secret_given\",\"pane\":3,\"profile\":\"0123456789abcdef0123456789abcdef\",\"outcome\":\"done\"}}\n\
             {{\"time\":{},\"role\":\"login\",\"client\":\"ssh\",\"tool\":\"login_secret_withheld\",\"pane\":3,\"profile\":\"0123456789abcdef0123456789abcdef\",\"outcome\":\"refused\",\"code\":\"barred\"}}\n\
             {{\"time\":{},\"role\":\"login\",\"client\":\"ssh\",\"tool\":\"login_secret_withheld\",\"outcome\":\"refused\",\"code\":\"protocol\"}}\n",
            START + 1,
            START + 1,
        )
    );
    let read = setup.log.recent(10).unwrap();
    assert_eq!(read.damaged, 0);
    assert_eq!(read.entries.len(), 3);
    assert_eq!(read.entries[0].role, "login");
    assert_eq!(read.entries[0].tool, "login_secret_given");
}

#[test]
fn an_entry_of_a_login_has_its_own_words_and_nothing_beside_them() {
    let setup = setup();
    // Only its two words, only under its own role and client.
    for wrong in [
        AuditEntry {
            tool: "read_pane",
            ..login_withheld(START)
        },
        AuditEntry {
            tool: "hook_stop",
            ..login_withheld(START)
        },
        AuditEntry {
            client: "claude-code".to_owned(),
            ..login_withheld(START)
        },
        AuditEntry {
            role: "mcp",
            ..login_withheld(START)
        },
        AuditEntry {
            role: HOOK,
            client: HOOK_CLIENT.to_owned(),
            ..login_withheld(START)
        },
        // Nothing of a call of a client beside it.
        AuditEntry {
            level: Some(4),
            ..login_withheld(START)
        },
        AuditEntry {
            address: Some(LoggedAddress::of("https://example.org/")),
            ..login_withheld(START)
        },
        AuditEntry {
            allowed_by: Some("developer_ssh".to_owned()),
            ..login_withheld(START)
        },
        AuditEntry {
            key: Some("escape"),
            ..login_withheld(START)
        },
        AuditEntry {
            named: true,
            ..login_withheld(START)
        },
        // A profile is an id and nothing else.
        AuditEntry {
            profile: Some("dev@build.example's password: ".to_owned()),
            ..login_withheld(START)
        },
    ] {
        assert!(setup.log.record(&wrong).is_err(), "{wrong:?}");
    }
    // A client cannot write the words of a login either.
    for tool in mimir_core::audit::LOGIN_EVENTS {
        let by_client = AuditEntry {
            tool,
            ..done(START)
        };
        assert!(setup.log.record(&by_client).is_err(), "{tool}");
    }
    assert!(setup.log.recent(10).unwrap().entries.is_empty());
}

#[test]
fn a_forward_is_written_with_its_profile_and_ports_and_read_back() {
    let setup = setup();
    let ended = AuditEntry {
        tool: "remove_forward",
        level: Some(2),
        remote_port: None,
        ssh_key: None,
        ..forwarded(START + 1)
    };

    setup.log.record(&forwarded(START)).unwrap();
    setup.log.record(&ended).unwrap();
    setup.log.record(&done(START + 2)).unwrap();

    let written = text(&setup.root.join(CURRENT));
    let lines: Vec<&str> = written.lines().collect();
    assert_eq!(
        lines[0],
        format!(
            "{{\"time\":{START},\"role\":\"mcp\",\"client\":\"claude-code\",\
             \"tool\":\"add_forward\",\"level\":4,\"profile\":\"{PROFILE}\",\
             \"local_port\":3000,\"remote_port\":5173,\"outcome\":\"done\"}}"
        )
    );
    assert_eq!(
        lines[1],
        format!(
            "{{\"time\":{},\"role\":\"mcp\",\"client\":\"claude-code\",\
             \"tool\":\"remove_forward\",\"level\":2,\"profile\":\"{PROFILE}\",\
             \"local_port\":3000,\"outcome\":\"done\"}}",
            START + 1
        )
    );
    let recent = setup.log.recent(10).unwrap();
    assert_eq!(recent.damaged, 0);
    assert_eq!(recent.entries[0].local_port, Some(3000));
    assert_eq!(recent.entries[0].remote_port, Some(5173));
    assert_eq!(recent.entries[1].local_port, Some(3000));
    assert_eq!(recent.entries[1].remote_port, None);
    // An entry that names no port has none when it is read.
    assert_eq!(recent.entries[2].local_port, None);
    assert_eq!(recent.entries[2].remote_port, None);
}

#[test]
fn a_port_stands_only_beside_a_forward_and_only_as_a_port_it_may_be() {
    let refused = [
        // Beside another tool.
        AuditEntry {
            local_port: Some(3000),
            ..done(START)
        },
        AuditEntry {
            remote_port: Some(3000),
            ..connected(START)
        },
        // Below 1024 here, 0 there.
        AuditEntry {
            local_port: Some(80),
            ..forwarded(START)
        },
        AuditEntry {
            remote_port: Some(0),
            ..forwarded(START)
        },
        // Ending a forward names no port on the host.
        AuditEntry {
            tool: "remove_forward",
            level: Some(2),
            ..forwarded(START)
        },
        // Not for an entry of the user or of a hook.
        AuditEntry {
            role: "user",
            client: "window".to_owned(),
            tool: "developer_mode_on",
            level: None,
            profile: None,
            ..forwarded(START)
        },
    ];
    for entry in refused {
        let setup = setup();
        assert!(setup.log.record(&entry).is_err(), "{entry:?}");
        let written = std::fs::read_to_string(setup.root.join(CURRENT)).unwrap_or_default();
        assert_eq!(written, "", "{entry:?}");
    }
    // A line someone wrote with a port beside another tool, or a port that
    // is none, is damaged and not read.
    let setup = setup();
    setup.log.record(&done(START)).unwrap();
    let lines = [
        format!(
            "{{\"time\":{START},\"role\":\"mcp\",\"client\":\"c\",\"tool\":\"read_pane\",\
             \"level\":1,\"pane\":3,\"local_port\":3000,\"outcome\":\"done\"}}\n"
        ),
        format!(
            "{{\"time\":{START},\"role\":\"mcp\",\"client\":\"c\",\"tool\":\"add_forward\",\
             \"level\":4,\"local_port\":70000,\"outcome\":\"done\"}}\n"
        ),
        format!(
            "{{\"time\":{START},\"role\":\"mcp\",\"client\":\"c\",\"tool\":\"add_forward\",\
             \"level\":4,\"local_port\":\"3000\",\"outcome\":\"done\"}}\n"
        ),
    ];
    let current = setup.root.join(CURRENT);
    let mut written = text(&current);
    for line in &lines {
        written.push_str(line);
    }
    std::fs::write(&current, written).unwrap();
    let recent = setup.log.recent(10).unwrap();
    assert_eq!(recent.entries.len(), 1);
    assert_eq!(recent.damaged, lines.len());
}

// The program that answered as the system's keyring (`docs/SPEC.md`, "Der
// System-Schlüsselbund als zweite Quelle"; finding KR-M1).

/// It stands beside a secret given to a login and beside a keyring that was
/// not used, is read back, and stands nowhere else.
///
/// Would fail if: `encode_with` left it out, `decode` did not know it, or
/// `keyring_fits` let it stand beside anything.
#[test]
fn the_program_of_a_keyring_stands_beside_its_own_words_alone() {
    let setup = setup();
    let program = "/usr/bin/gnome-keyring-daemon";
    setup
        .log
        .record_with_keyring(&login_withheld(START), program)
        .unwrap();
    let not_used = AuditEntry {
        role: mimir_core::audit::USER,
        client: "window".to_owned(),
        tool: mimir_core::audit::KEYRING_FROM_PANE,
        pane: None,
        profile: None,
        outcome: AuditOutcome::Refused(RefusalCode::Barred),
        ..login_withheld(START + 1)
    };
    setup
        .log
        .record_with_keyring(&not_used, "not-a-\"keyring")
        .unwrap();
    let read = setup.log.recent(10).unwrap();
    assert_eq!(read.damaged, 0);
    assert_eq!(read.entries[0].keyring.as_deref(), Some(program));
    assert_eq!(read.entries[1].keyring.as_deref(), Some("not-a-\"keyring"));

    // A keyring that was not used is no entry without who it was, and the
    // program stands beside no other word and in no other form.
    assert!(setup.log.record(&not_used).is_err());
    assert!(setup
        .log
        .record_with_keyring(&done(START), program)
        .is_err());
    assert!(setup
        .log
        .record_with_keyring(&key_used(START), program)
        .is_err());
    for odd in ["", "/bin/a\nb", &"x".repeat(257)] {
        assert!(
            setup
                .log
                .record_with_keyring(&login_withheld(START), odd)
                .is_err(),
            "{odd:?}"
        );
    }
    assert_eq!(setup.log.recent(10).unwrap().entries.len(), 2);
}
