//! The working directory of a call on the line of a check (finding R3 of
//! the seventh review; `docs/SPEC.md`, "Mimirs Verzeichnisse ohne ihren
//! Namen"): the core reads it strictly and judges the call from there.

use mimir_core::guard::{read_check_line, verdict, CheckLine, Decision, Verdict};

/// The call of a line that must be a check.
fn checked(line: &str) -> mimir_core::guard::Call {
    match read_check_line(line.as_bytes()) {
        CheckLine::Check { call, .. } => call,
        other => panic!("no check: {other:?}"),
    }
}

/// The production change this fails for: `read_check_line` refusing a line
/// with `cwd` (every call of a hook that sends it would be asked about),
/// dropping it (the two-call form would go through the core again), or
/// taking a `cwd` that is no absolute path.
#[test]
fn the_core_reads_the_working_directory_of_a_check_and_judges_from_there() {
    let line = r#"{"v":1,"check":{"tool_name":"Bash","tool_input":{"command":"cat mimir-rs/ssh_profile/x.json"},"cwd":"/home/dev/.local/share"}}"#;
    let call = checked(line);
    assert_eq!(call.directory(), Some("/home/dev/.local/share"));
    assert_eq!(
        call.field("command"),
        Some("cat mimir-rs/ssh_profile/x.json")
    );
    assert_eq!(verdict(&call, &[]), Verdict::deny("ssh_files"));

    // The same command from the directory of a project names a project.
    let line = r#"{"v":1,"check":{"tool_name":"Bash","tool_input":{"command":"cat mimir-rs/ssh_profile/x.json"},"cwd":"/srv/work"}}"#;
    assert_eq!(verdict(&checked(line), &[]).decision, Decision::None);

    // Without the directory a line is read as before.
    let line = r#"{"v":1,"check":{"tool_name":"Bash","tool_input":{"command":"ls"}}}"#;
    assert_eq!(checked(line).directory(), None);

    // A file tool that looks from a directory of the user's data.
    let line = r#"{"v":1,"check":{"tool_name":"Glob","tool_input":{"pattern":"mimir-rs/**"},"cwd":"/home/dev/.config"}}"#;
    assert_eq!(verdict(&checked(line), &[]), Verdict::deny("ssh_files"));

    // What is no absolute path of plain characters is no check that can
    // be read: asked about.
    for line in [
        r#"{"v":1,"check":{"tool_name":"Bash","tool_input":{"command":"ls"},"cwd":"relative"}}"#,
        r#"{"v":1,"check":{"tool_name":"Bash","tool_input":{"command":"ls"},"cwd":7}}"#,
        r#"{"v":1,"check":{"tool_name":"Bash","tool_input":{"command":"ls"},"cwd":"/a\nb"}}"#,
        r#"{"v":1,"check":{"tool_name":"Bash","tool_input":{"command":"ls","cwd":"/a"}}}"#,
    ] {
        match read_check_line(line.as_bytes()) {
            CheckLine::Unreadable(verdict) => assert_eq!(verdict, Verdict::ask("unreadable")),
            other => panic!("{line}: {other:?}"),
        }
    }
}
