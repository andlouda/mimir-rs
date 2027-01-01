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

/// Findings J4 and J8 of the review of 24 December 2026: the line says
/// where the call runs in version 2, with the homes of its user, and a
/// version the core does not read yet gets a word of its own.
///
/// The production change this fails for: `read_check_line` refusing
/// version 2 or `home` (every call of a hook of today would be asked
/// about), dropping the homes (a working directory in a home that no
/// spelling tells would say nothing again), taking a home that is no
/// absolute path, or answering a newer version with `unreadable` (a newer
/// hook could not tell a core of before from a line that is broken).
#[test]
fn the_core_reads_the_homes_of_a_check_and_names_a_version_it_does_not_read() {
    let line = r#"{"v":2,"check":{"tool_name":"Bash","tool_input":{"command":"rg host"},"cwd":"/var/home/dev/.config","home":["/var/home/dev"]}}"#;
    let call = checked(line);
    assert_eq!(call.homes(), ["/var/home/dev"]);
    assert_eq!(call.directory(), Some("/var/home/dev/.config"));
    assert_eq!(verdict(&call, &[]), Verdict::ask("own_directory"));
    // The same without the home names no directory of the user's data.
    let line = r#"{"v":2,"check":{"tool_name":"Bash","tool_input":{"command":"rg host"},"cwd":"/var/home/dev/.config"}}"#;
    assert_eq!(verdict(&checked(line), &[]), Verdict::NONE);
    // Two homes, where the one of the database resolves to another path.
    let line = r#"{"v":2,"check":{"tool_name":"Bash","tool_input":{"command":"ls"},"home":["/home/dev","/var/home/dev"]}}"#;
    assert_eq!(checked(line).homes(), ["/home/dev", "/var/home/dev"]);
    // A line of version 2 that says nothing more than one of version 1.
    let line = r#"{"v":2,"check":{"tool_name":"Bash","tool_input":{"command":"ls"}}}"#;
    assert_eq!(verdict(&checked(line), &[]), Verdict::NONE);

    for line in [
        r#"{"v":2,"check":{"tool_name":"Bash","tool_input":{"command":"ls"},"home":"/home/dev"}}"#,
        r#"{"v":2,"check":{"tool_name":"Bash","tool_input":{"command":"ls"},"home":[]}}"#,
        r#"{"v":2,"check":{"tool_name":"Bash","tool_input":{"command":"ls"},"home":["/a","/b","/c"]}}"#,
        r#"{"v":2,"check":{"tool_name":"Bash","tool_input":{"command":"ls"},"home":["relative"]}}"#,
        r#"{"v":2,"check":{"tool_name":"Bash","tool_input":{"command":"ls"},"home":[7]}}"#,
        r#"{"v":2,"check":{"tool_name":"Bash","tool_input":{"command":"ls","home":["/a"]}}}"#,
    ] {
        match read_check_line(line.as_bytes()) {
            CheckLine::Unreadable(verdict) => {
                assert_eq!(verdict, Verdict::ask("unreadable"), "{line}");
            }
            other => panic!("{line}: {other:?}"),
        }
    }
    for line in [
        r#"{"v":5,"check":{"tool_name":"Bash","tool_input":{"command":"ls"}}}"#,
        r#"{"v":9,"check":{"tool_name":"Bash","tool_input":{"command":"ls"},"where":{"x":1}}}"#,
    ] {
        match read_check_line(line.as_bytes()) {
            CheckLine::Unreadable(verdict) => assert_eq!(verdict, Verdict::ask("newer"), "{line}"),
            other => panic!("{line}: {other:?}"),
        }
    }
}
