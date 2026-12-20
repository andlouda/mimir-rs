//! The one function of this crate that touches the file system: it lists
//! the directory it is given, takes the current session and reads its end.
//! The directories here are temporary and the sessions made up; no test
//! looks at a directory of the user.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use mimir_agents::{
    last_answer, project_directory_name, read_current_session, state, AgentState, Ending,
    FilesError, Part, Role, MAX_READ_BYTES,
};

/// A directory for one test.
///
/// Below the target directory and not below `/tmp`: one of these tests
/// writes a file of 17 MiB, and on the development machine `/tmp` is an SD
/// card.
fn outer() -> tempfile::TempDir {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR"));
    fs::create_dir_all(base).unwrap();
    tempfile::tempdir_in(base).unwrap()
}

/// Writes a file that was last changed `modified_s` seconds after the Unix
/// epoch, with the directories above it.
fn write(file: &Path, content: &[u8], modified_s: u64) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, content).unwrap();
    let handle = fs::OpenOptions::new().write(true).open(file).unwrap();
    handle
        .set_modified(UNIX_EPOCH + Duration::from_secs(modified_s))
        .unwrap();
}

/// A session in which the agent answered a prompt with `text`.
fn answered(text: &str) -> String {
    format!(
        "{}\n{}\n",
        r#"{"type":"user","message":{"role":"user","content":"which one are you?"}}"#,
        serde_json::json!({
            "type": "assistant",
            "message": {"id": "m1", "stop_reason": "end_turn", "content": [{"type": "text", "text": text}]}
        })
    )
}

#[test]
fn the_session_changed_last_in_the_directory_of_a_project_is_read() {
    // The directory as Claude Code would name it below its own, here below
    // a made-up home.
    let home = outer();
    let project = home
        .path()
        .join(".claude")
        .join("projects")
        .join(project_directory_name("/home/u/proj"));
    let newest = answered("the new one");
    write(
        &project.join("old.jsonl"),
        answered("the old one").as_bytes(),
        1_800_000_000,
    );
    write(&project.join("new.jsonl"), newest.as_bytes(), 1_800_003_600);
    write(&project.join("notes.txt"), b"no session", 1_800_007_200);

    let found = read_current_session(&project)
        .unwrap()
        .expect("the directory has sessions");

    assert_eq!(found.file.name, "new.jsonl");
    assert_eq!(found.file.modified_ms, 1_800_003_600_000);
    assert_eq!(found.file.size, newest.len() as u64);
    assert_eq!(found.transcript.turns.len(), 2);
    assert_eq!(found.transcript.skipped, 0);
    assert_eq!(
        last_answer(&found.transcript).as_deref(),
        Some("the new one")
    );
    assert_eq!(found.ending, Ending::Answer);
    assert_eq!(state(&found.transcript, found.ending), AgentState::Done);
}

#[test]
fn a_directory_that_is_not_there_has_no_session() {
    // Claude Code makes the directory with the first session in it.
    let outer = outer();

    let found = read_current_session(&outer.path().join("no-such-project"));

    assert!(matches!(found, Ok(None)), "{found:?}");
}

#[test]
fn a_directory_without_a_session_file_has_no_session() {
    let outer = outer();
    let project = outer.path().join("project");
    fs::create_dir(&project).unwrap();

    let empty = read_current_session(&project);
    assert!(matches!(empty, Ok(None)), "{empty:?}");

    write(&project.join("notes.txt"), b"no session", 1_800_000_000);
    write(&project.join("session.json"), b"{}", 1_800_000_000);
    let without = read_current_session(&project);
    assert!(matches!(without, Ok(None)), "{without:?}");
}

#[test]
fn what_is_no_directory_gives_an_error_that_names_the_path() {
    let outer = outer();
    let file = outer.path().join("a-file");
    fs::write(&file, b"x").unwrap();

    let error = read_current_session(&file).expect_err("a file cannot be listed");

    let FilesError::Io { path, .. } = &error;
    assert_eq!(path, &file);
    assert!(error.to_string().contains("a-file"), "{error}");
}

#[test]
fn a_link_and_a_directory_with_the_ending_of_a_session_are_not_read() {
    // A link could lead anywhere, also to something that keeps a reader
    // waiting. Both are newer than the file here, and the file behind the
    // link is newer still.
    let outer = outer();
    let project = outer.path().join("project");
    let elsewhere = outer.path().join("elsewhere.jsonl");
    write(
        &project.join("real.jsonl"),
        answered("the real one").as_bytes(),
        1_000,
    );
    write(
        &elsewhere,
        answered("from elsewhere").as_bytes(),
        2_000_000_000,
    );
    symlink(&elsewhere, project.join("link.jsonl")).unwrap();
    fs::create_dir(project.join("directory.jsonl")).unwrap();

    let found = read_current_session(&project)
        .unwrap()
        .expect("the directory has a session");

    assert_eq!(found.file.name, "real.jsonl");
    assert_eq!(
        last_answer(&found.transcript).as_deref(),
        Some("the real one")
    );
}

#[test]
fn a_directory_with_nothing_but_a_link_has_no_session() {
    let outer = outer();
    let project = outer.path().join("project");
    let elsewhere = outer.path().join("elsewhere.jsonl");
    write(&elsewhere, answered("from elsewhere").as_bytes(), 1_000);
    fs::create_dir(&project).unwrap();
    symlink(&elsewhere, project.join("link.jsonl")).unwrap();

    let found = read_current_session(&project);

    assert!(matches!(found, Ok(None)), "{found:?}");
}

#[test]
fn a_file_that_is_being_written_is_read_up_to_its_last_whole_line() {
    // Bytes that are no UTF-8 in one line, and half a line at the end.
    let mut content =
        br#"{"type":"assistant","message":{"content":[{"type":"text","text":"caf"#.to_vec();
    content.extend_from_slice(&[0xff]);
    content.extend_from_slice(b"\"}]}}\n");
    content.extend_from_slice(br#"{"type":"assistant","message":{"content":[{"type":"te"#);
    let outer = outer();
    let project = outer.path().join("project");
    write(&project.join("session.jsonl"), &content, 1_800_000_000);

    let found = read_current_session(&project)
        .unwrap()
        .expect("the directory has a session");

    assert_eq!(found.transcript.turns.len(), 1);
    assert_eq!(found.transcript.turns[0].role, Role::Agent);
    assert_eq!(
        found.transcript.turns[0].parts,
        [Part::Text("caf\u{fffd}".to_owned())]
    );
    assert_eq!(found.transcript.skipped, 1);
}

#[test]
fn an_empty_session_file_is_a_session_without_turns() {
    let outer = outer();
    let project = outer.path().join("project");
    write(&project.join("session.jsonl"), b"", 1_800_000_000);

    let found = read_current_session(&project)
        .unwrap()
        .expect("the directory has a session");

    assert_eq!(found.file.size, 0);
    assert!(found.transcript.turns.is_empty());
    assert_eq!(found.transcript.skipped, 0);
    assert_eq!(found.ending, Ending::Nothing);
    assert_eq!(state(&found.transcript, found.ending), AgentState::Unknown);
}

#[test]
fn of_a_file_longer_than_the_limit_only_the_end_is_read_and_the_cut_is_counted() {
    // Seventeen lines of 1 MiB: the cut falls just between two lines, and
    // is counted all the same.
    let start = r#"{"type":"assistant","message":{"content":[{"type":"text","text":""#;
    let end = "\"}]}}\n";
    let mut content = Vec::with_capacity(17 << 20);
    for number in 0..17 {
        let digits = format!("{number:04}");
        let fill = (1 << 20) - start.len() - digits.len() - end.len();
        content.extend_from_slice(start.as_bytes());
        content.resize(content.len() + fill, b'a');
        content.extend_from_slice(digits.as_bytes());
        content.extend_from_slice(end.as_bytes());
    }
    assert_eq!(content.len(), MAX_READ_BYTES + (1 << 20));
    let outer = outer();
    let project = outer.path().join("project");
    write(&project.join("session.jsonl"), &content, 1_800_000_000);

    let found = read_current_session(&project)
        .unwrap()
        .expect("the directory has a session");

    assert_eq!(found.file.size, content.len() as u64);
    assert_eq!(found.transcript.turns.len(), 16);
    let first = match found.transcript.turns[0].parts.as_slice() {
        [Part::Text(text)] => text,
        other => panic!("one text, not {other:?}"),
    };
    assert!(first.ends_with("0001"));
    assert_eq!(found.transcript.skipped, 1);
}
