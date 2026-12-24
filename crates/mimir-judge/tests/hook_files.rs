//! The files the checking hook stands in, beyond what the shared lists
//! `hook_files` and `not_hook_files` say for every reader
//! (`tests/shared_forms.rs`): the program by the path it runs from, a
//! command line inside a word, and commands that ask for another reason
//! as well (findings J5, J6, J7 and J11 of the review of 24 December 2026).

use mimir_judge::call::{verdict, Call, Decision, Verdict};
use mimir_judge::command::{judge, judge_at, Danger, Pattern, Place};
use serde_json::json;

const HOOK: Danger = Danger::Pattern(Pattern::HookFiles);

fn asks_for_the_hook(command: &str) -> bool {
    judge(command, &[]).dangers.contains(&HOOK)
}

/// Finding J5: the program of the hook was known by any path that ends in
/// its name, compared letter by letter, so `cp x ~/.local/bin/mimir-h*`
/// replaced it unasked and `git add crates/mimir-hook` asked.
///
/// The production change this fails for: knowing the program by its name
/// alone again, or not by the path the judging hook itself runs from
/// (`Place::hook`, `Call::judged_by`).
#[test]
fn the_program_of_the_hook_is_known_by_where_it_is_installed() {
    let build = "/srv/build/target/preview/mimir-hook";
    let place = Place {
        hook: Some(build),
        ..Place::default()
    };
    for command in [
        "cp /tmp/x /srv/build/target/preview/mimir-hook",
        "chmod -x /srv/build/target/preview/../preview/mimir-hook",
        "cd /srv/build/target && cp /tmp/x preview/mimir-hook",
        "tar -C /srv/build/target/preview -xf /tmp/x.tar",
        "echo x > /srv/build/target/preview/mimir-hook",
    ] {
        let known = judge_at(command, &[], &place);
        assert!(known.dangers.contains(&HOOK), "{command}");
        // Without that knowledge the path says nothing: it is a build.
        assert!(!asks_for_the_hook(command), "{command}");
    }
    for command in [
        "ls -l /srv/build/target/preview/mimir-hook",
        "sha256sum /srv/build/target/preview/mimir-hook",
        "/srv/build/target/preview/mimir-hook check",
        "cp /tmp/x /srv/build/target/debug/mimir-hook",
        "ls /srv/build/target/preview",
    ] {
        assert!(
            !judge_at(command, &[], &place).dangers.contains(&HOOK),
            "{command}"
        );
    }
    // The same for a file tool that writes.
    let write = |path: &str| {
        Call::from_tool_input("Write", &json!({"file_path": path, "content": "x"}))
            .unwrap()
            .judged_by(Some(build))
    };
    assert_eq!(verdict(&write(build), &[]), Verdict::ask("hook_files"));
    assert_eq!(
        verdict(&write("/srv/build/target/debug/mimir-hook"), &[]),
        Verdict::NONE
    );
    let read = Call::from_tool_input("Read", &json!({"file_path": build}))
        .unwrap()
        .judged_by(Some(build));
    assert_eq!(verdict(&read, &[]), Verdict::NONE);
    // The path of the program is no field of the tool and never leaves
    // the hook.
    let call = write(build);
    assert_eq!(call.hook_program(), Some(build));
    assert_eq!(call.judged().count(), 1);
    assert!(!call.is_placed());
    let line = String::from_utf8(call.check_line(None)).unwrap();
    assert!(!line.contains("hook_program"), "{line}");
    assert_eq!(line.matches("mimir-hook").count(), 1, "{line}");
}

/// Findings J6 and J7: a write to the settings inside a word of another
/// command (`bash -c '…; :'`, `eval "…"`, the command of `ssh`, a
/// substitution in quotes) was found by following the wrapper only, which
/// the scripts on a host cannot; and beside another danger.
///
/// The production change this fails for: reading only the line as it
/// stands, not reading a word that holds a command line once more, or no
/// bound on how deep that goes.
#[test]
fn a_command_line_inside_a_word_is_read_for_the_files_of_the_hook() {
    for command in [
        "ssh host 'sed -i s/a/b/ ~/.claude/settings.json'",
        "sudo sh -c 'echo x >> /home/dev/.claude/settings.json'",
        "xargs -I{} sh -c 'cp {} ~/.local/bin/mimir-hook'",
        "eval \"rm ~/.claude/settings.json && :\"",
        "timeout 5 bash -c \"bash -c 'truncate -s 0 .claude/settings.local.json'\"",
        "echo \"$(tee .claude/settings.json < /tmp/x)\"",
        "echo \"`tee .claude/settings.json < /tmp/x`\"",
        "sudo cp /tmp/x ~/.claude/settings.json",
        "rm -rf ~/.claude",
        "find ~/.claude -name settings.json -delete",
        "sed -i s/a/b/ ~/.claude/\\x73ettings.json",
    ] {
        assert!(asks_for_the_hook(command), "{command}");
    }
    for command in [
        "sudo cat ~/.claude/settings.json",
        "ssh host 'cat ~/.claude/settings.json'",
        "bash -c 'jq .hooks ~/.claude/settings.json; true'",
        "grep -c \"$(basename .claude/settings.json)\" notes.md",
        "git log --format='%s' -- .claude/settings.json",
    ] {
        assert!(!asks_for_the_hook(command), "{command}");
    }
    // Word in word in word: found while it is read, asked about beyond.
    let nest = |levels: usize| {
        let mut line = "sed -i s/a/b/ .claude/settings.json".to_owned();
        for _ in 0..levels {
            let escaped = line.replace('\\', "\\\\").replace(' ', "\\ ");
            line = format!("sh -c {escaped}");
        }
        line
    };
    assert!(asks_for_the_hook(&nest(3)));
    let deep = verdict(
        &Call {
            tool: "Bash",
            fields: vec![("command", nest(12))],
        },
        &[],
    );
    assert_eq!(deep.decision, Decision::Ask);
}

/// One section of the shared forms.
fn forms(section: &str) -> Vec<String> {
    let all: serde_json::Value = serde_json::from_str(include_str!(
        "../../mimir-core/tests/data/ssh_file_forms.json"
    ))
    .unwrap();
    all[section]
        .as_array()
        .unwrap_or_else(|| panic!("no section {section}"))
        .iter()
        .map(|form| form.as_str().unwrap().to_owned())
        .collect()
}

/// Finding K10 of the review of the second pass: `bin/*` behind anything
/// that is no reader asked as "the program of the checking hook", because
/// a bare `*` can stand for `mimir-hook`. `chmod +x bin/*`, `rm -f bin/*`
/// and `cp build/* bin/` in any project asked by that rule, and on an
/// autonomous host with a bar list they were denied.
///
/// The production change this fails for: taking any glob in any directory
/// `bin` for the program again (`hook_files::PLAIN_OF_PROGRAM`), or no
/// longer taking one in a directory programs are installed in
/// (`is_installed_programs`) or one that names part of the name.
#[test]
fn a_wildcard_in_a_bin_of_a_project_is_not_the_program_of_the_hook() {
    let beside = forms("not_hook_files_beside");
    assert!(beside.len() >= 3);
    for command in beside.iter().chain(&forms("not_hook_files")) {
        assert!(!asks_for_the_hook(command), "{command}");
    }
    let beside = forms("hook_files_beside");
    assert!(beside.len() >= 3);
    for command in &beside {
        assert!(asks_for_the_hook(command), "{command}");
    }
    // From a directory in which `bin` is the user's own.
    let place = Place {
        directory: Some("/home/dev/.local"),
        ..Place::default()
    };
    let from_local = |command: &str| judge_at(command, &[], &place).dangers.contains(&HOOK);
    assert!(from_local("chmod -x bin/*"));
    assert!(!from_local("ls bin/*"));
    // In the very directory the judging hook runs from.
    let place = Place {
        hook: Some("/srv/build/target/preview/mimir-hook"),
        ..Place::default()
    };
    let known = |command: &str| judge_at(command, &[], &place).dangers.contains(&HOOK);
    assert!(known("chmod -x /srv/build/target/preview/mimir-*"));
    assert!(known("cp /tmp/x /srv/build/target/preview/m*"));
    assert!(!known("cp /tmp/x /srv/build/target/debug/m*"));
    // And on a host that decides only its bar list, with nobody there.
    for command in ["chmod +x bin/*", "rm -f bin/*", "cp build/* bin/"] {
        let call = Call {
            tool: "Bash",
            fields: vec![("command", command.to_owned())],
        };
        let told = mimir_judge::call::verdict_only_bar(&call, &[], true);
        assert_eq!(told, Verdict::NONE, "{command}");
    }
}
