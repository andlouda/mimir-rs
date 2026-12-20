//! Where Claude Code keeps the sessions of a working directory, and which of
//! the files there is the current session. The rules are those of the Go
//! version (`agents/claude.go`); where a test goes beyond them it says so.

use mimir_agents::{
    current_session, is_recent, is_session_name, names_working_directory, project_directory_name,
    sessions_newest_first, SessionFile, CANDIDATE_MAX_AGE_MS, HEAD_PROBE_BYTES,
};

fn file(name: &str, modified_ms: u64) -> SessionFile {
    SessionFile {
        name: name.to_owned(),
        modified_ms,
        size: 100,
    }
}

fn name_of(file: Option<&SessionFile>) -> Option<&str> {
    file.map(|file| file.name.as_str())
}

#[test]
fn every_character_that_is_no_ascii_letter_or_digit_becomes_a_dash() {
    // The cases of the Go version.
    let cases = [
        (
            "/mnt/a/selfmade/terminal/go-mimir-2/mimir",
            "-mnt-a-selfmade-terminal-go-mimir-2-mimir",
        ),
        ("/tmp/x/-y", "-tmp-x--y"),
        ("C:\\Users\\me\\my.project", "C--Users-me-my-project"),
    ];

    for (directory, name) in cases {
        assert_eq!(project_directory_name(directory), name, "{directory}");
    }
}

#[test]
fn an_underscore_a_dot_and_a_space_become_dashes_like_the_slash() {
    assert_eq!(
        project_directory_name("/home/u/my_app v1.2"),
        "-home-u-my-app-v1-2"
    );
}

#[test]
fn a_letter_outside_ascii_becomes_one_dash_and_a_character_of_two_units_two() {
    // Beyond the Go version, which wrote one dash for every character.
    // Claude Code looks at the path in UTF-16: "ü" and "日" are one unit
    // there, "🎉" is two, and every unit becomes a dash of its own.
    assert_eq!(project_directory_name("/srv/prüfung"), "-srv-pr-fung");
    assert_eq!(project_directory_name("/srv/日本"), "-srv---");
    assert_eq!(project_directory_name("/srv/🎉x"), "-srv---x");
}

#[test]
fn the_empty_path_has_the_empty_name() {
    assert_eq!(project_directory_name(""), "");
}

#[test]
fn the_current_session_is_the_file_that_was_changed_last() {
    let files = [
        file("old.jsonl", 1_000),
        file("new.jsonl", 3_000),
        file("middle.jsonl", 2_000),
    ];

    assert_eq!(name_of(current_session(&files)), Some("new.jsonl"));
}

#[test]
fn only_a_file_with_the_ending_of_a_session_can_be_the_current_one() {
    let files = [
        file("session.jsonl", 1_000),
        file("notes.txt", 9_000),
        file("session.jsonl.tmp", 9_000),
        file("session.json", 9_000),
        file("jsonl", 9_000),
        // The ending alone is no name.
        file(".jsonl", 9_000),
    ];

    assert_eq!(name_of(current_session(&files)), Some("session.jsonl"));
}

#[test]
fn a_directory_without_a_session_has_no_current_one() {
    assert_eq!(current_session(&[]), None);
    assert_eq!(current_session(&[file("notes.txt", 1_000)]), None);
}

#[test]
fn of_two_sessions_changed_at_the_same_time_the_one_listed_first_is_the_current_one() {
    // As the stable sort of the Go version leaves them, so that the answer
    // does not change from one look to the next.
    let files = [file("a.jsonl", 5_000), file("b.jsonl", 5_000)];

    assert_eq!(name_of(current_session(&files)), Some("a.jsonl"));
}

#[test]
fn a_name_that_is_more_than_a_plain_file_name_is_no_session() {
    // Beyond the Go version. The name comes from the listing of a host and
    // becomes part of a path, over SSH part of a command: whatever could
    // lead out of the directory or mean something to a shell is left out.
    let no_sessions = [
        "../other/x.jsonl",
        "sub/x.jsonl",
        "/etc/x.jsonl",
        "x y.jsonl",
        "x\n.jsonl",
        "x\u{0}.jsonl",
        "$(id).jsonl",
        "x;y.jsonl",
        "x'y.jsonl",
        "ä.jsonl",
        ".hidden.jsonl",
        "..jsonl",
        "",
    ];
    for name in no_sessions {
        assert!(!is_session_name(name), "{name:?}");
        assert_eq!(current_session(&[file(name, 9_000)]), None, "{name:?}");
    }

    let sessions = [
        "0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10.jsonl",
        "abc.jsonl",
        "agents.jsonl",
        "a_b.c.jsonl",
    ];
    for name in sessions {
        assert!(is_session_name(name), "{name:?}");
        assert_eq!(
            name_of(current_session(&[file(name, 9_000)])),
            Some(name),
            "{name:?}"
        );
    }
}

#[test]
fn a_name_longer_than_a_file_name_can_be_is_no_session() {
    let longest = format!("{}.jsonl", "a".repeat(249));
    let too_long = format!("{}.jsonl", "a".repeat(250));

    assert_eq!(longest.len(), 255);
    assert!(is_session_name(&longest));
    assert!(!is_session_name(&too_long));
}

#[test]
fn the_sessions_of_a_directory_are_listed_newest_first() {
    let files = [
        file("old.jsonl", 1_000),
        file("notes.txt", 9_000),
        file("new.jsonl", 3_000),
        file("first-of-two.jsonl", 2_000),
        file("second-of-two.jsonl", 2_000),
    ];

    let names: Vec<&str> = sessions_newest_first(&files)
        .into_iter()
        .map(|file| file.name.as_str())
        .collect();

    assert_eq!(
        names,
        [
            "new.jsonl",
            "first-of-two.jsonl",
            "second-of-two.jsonl",
            "old.jsonl"
        ]
    );
}

#[test]
fn a_session_names_its_working_directory_in_its_first_entries() {
    // For a session whose directory does not have the derived name (a path
    // through a link, a name written another way): the Go version then
    // looks into the start of the recent sessions of all projects.
    let head = br#"{"type":"mode","mode":"default","sessionId":"s1"}
{"type":"user","cwd":"/home/u/proj","timestamp":"2026-09-15T10:00:00Z","message":{"role":"user","content":"write me a script"}}
"#;

    assert!(names_working_directory(head, "/home/u/proj"));
    assert!(!names_working_directory(head, "/home/u"));
    assert!(!names_working_directory(head, "/home/u/proj2"));
    assert!(!names_working_directory(head, "/elsewhere"));
}

#[test]
fn a_working_directory_is_looked_for_as_json_writes_it() {
    let head = br#"{"type":"user","cwd":"/home/u/my \"best\" proj\\x","message":{}}"#;

    assert!(names_working_directory(head, "/home/u/my \"best\" proj\\x"));
}

#[test]
fn a_path_inside_a_text_is_not_the_working_directory_of_the_session() {
    // Inside a text the quotes have a backslash before them, so what a user
    // or an agent wrote about a directory is not taken for the field.
    let head = br#"{"type":"user","cwd":"/elsewhere","message":{"content":"look: \"cwd\":\"/home/u/proj\""}}"#;

    assert!(!names_working_directory(head, "/home/u/proj"));
    assert!(names_working_directory(head, "/elsewhere"));
}

#[test]
fn only_the_start_of_a_session_is_searched_for_its_working_directory() {
    // However much the caller hands over: the search has a limit.
    let field = br#""cwd":"/home/u/proj""#;
    let mut inside = vec![b' '; HEAD_PROBE_BYTES - field.len()];
    inside.extend_from_slice(field);
    let mut beyond = vec![b' '; HEAD_PROBE_BYTES - field.len() + 1];
    beyond.extend_from_slice(field);

    assert_eq!(inside.len(), HEAD_PROBE_BYTES);
    assert!(names_working_directory(&inside, "/home/u/proj"));
    assert!(!names_working_directory(&beyond, "/home/u/proj"));
}

#[test]
fn no_working_directory_matches_no_session() {
    let head = br#"{"type":"user","cwd":"","message":{}}"#;

    assert!(!names_working_directory(head, ""));
    assert!(!names_working_directory(head, "  "));
    assert!(!names_working_directory(b"", "/home/u/proj"));
    assert!(!names_working_directory(b"{", "/home/u/proj"));
}

#[test]
fn a_session_that_was_not_changed_for_seven_days_is_not_recent() {
    let now = 1_800_000_000_000;

    assert!(is_recent(&file("a.jsonl", now), now));
    assert!(is_recent(&file("a.jsonl", now - CANDIDATE_MAX_AGE_MS), now));
    assert!(!is_recent(
        &file("a.jsonl", now - CANDIDATE_MAX_AGE_MS - 1),
        now
    ));
    // The clock of a host may be ahead of the clock here.
    assert!(is_recent(&file("a.jsonl", now + 60_000), now));
}

#[test]
fn the_file_of_a_subagent_is_no_session() {
    // Beyond the Go version. Some versions of Claude Code keep what a
    // subagent said in a file of its own beside the sessions
    // (`agent-<id>.jsonl`). It is often the file changed last, and it is not
    // what the agent told the user.
    for name in [
        "agent-a1b2c3.jsonl",
        "agent-.jsonl",
        "agent-0b7d1c9e-5a43.jsonl",
    ] {
        assert!(!is_session_name(name), "{name:?}");
    }
    let files = [
        file("0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10.jsonl", 1_000),
        file("agent-a1b2c3.jsonl", 9_000),
    ];
    assert_eq!(
        name_of(current_session(&files)),
        Some("0b7d1c9e-5a43-4f0e-9d2a-6c1e8f3b2a10.jsonl")
    );
    assert_eq!(sessions_newest_first(&files).len(), 1);
}
