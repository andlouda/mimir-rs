//! Tests of how the checking entries are read ([`super`]).

use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::claude_hooks::{asking_check_command, check_command, check_command_with};

fn program(place: &Path, name: &str, mode: u32) -> PathBuf {
    let file = place.join(name).join(HOOK_PROGRAM);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
    file
}

fn settings(commands: &[&str]) -> String {
    let handlers: Vec<Value> = commands
        .iter()
        .map(|command| serde_json::json!({"type": "command", "command": command}))
        .collect();
    let group = serde_json::json!({"matcher": "Bash", "hooks": handlers});
    serde_json::json!({"hooks": {"PreToolUse": [group]}}).to_string()
}

/// A Claude Code with these files and this in its command line.
fn agent(user: &Path, others: &[PathBuf], written_out: &[String]) -> Agent {
    Agent::made(user.to_owned(), others.to_vec(), written_out.to_vec())
}

/// Finding M1 of the review of `0f95595d..bd596304`. The production change this
/// fails for: the entry of another instance, of another time or in another
/// place not being counted; the same command in two files counting twice; or a
/// program that is gone, or cannot be run, passing for one that speaks.
#[test]
fn every_checking_entry_counts_and_has_to_have_its_program() {
    crate::core::hooks_here::note_the_clock();
    let place = tempfile::tempdir().unwrap();
    let place = place.path();
    let (user, project) = (place.join("user.json"), place.join("project.json"));
    let installed = program(place, "installed", 0o755);
    let dev = program(place, "with a space and 'quotes'", 0o755);
    let closed = program(place, "closed", 0o644);
    let gone = place.join("gone").join(HOOK_PROGRAM);
    let of = |user_says: &str, project_says: &str, line: &[String]| {
        std::fs::write(&user, user_says).unwrap();
        std::fs::write(&project, project_says).unwrap();
        Entries::of(&agent(&user, std::slice::from_ref(&project), line))
    };
    let one = check_command(&installed);
    let before = asking_check_command(&dev);
    let barred = check_command_with(&dev, Some(&[vec!["rm".to_owned()]])).expect("a command");

    let entries = of(&settings(&[&one]), &settings(&[&one]), &[]);
    assert_eq!(entries.count(), Some(1), "one command, run once");
    assert!(!entries.may_ask_in_silence());
    for other in [&before, &barred] {
        let apart = of(&settings(&[&one]), &settings(&[other]), &[]);
        assert_eq!(apart.count(), Some(2), "{other}");
        assert!(!apart.may_ask_in_silence(), "{other}");
        let line = of(&settings(&[&one]), "{}", &[settings(&[other])]);
        assert_eq!(line.count(), Some(2), "in the command line: {other}");
    }
    for silent in [&gone, &closed] {
        for command in [check_command(silent), asking_check_command(silent)] {
            let entries = of(&settings(&[&one, &command]), "{}", &[]);
            assert_eq!(entries.count(), Some(2), "{command}");
            assert!(entries.may_ask_in_silence(), "{command}");
        }
    }
    // Its program changed while the agent ran: before that it may have been
    // away. Not where the agent is younger.
    let entries = of(&settings(&[&one]), "{}", &[]);
    let hour = Duration::from_secs(3600);
    assert!(entries.silent_ago(Some(hour)).is_some());
    assert!(entries.silent_ago(None).is_some(), "nobody knows its age");
    assert_eq!(entries.silent_ago(Some(Duration::ZERO)), None);
    // What reports is none that checks, whatever became of it.
    let reports = crate::claude_hooks::hook_command(&gone);
    let entries = of(
        &settings(&[&one, &reports, "/opt/another check"]),
        "{}",
        &[],
    );
    assert_eq!(entries.count(), Some(1));
    assert!(!entries.may_ask_in_silence());
    assert_eq!(of("{}", "{}", &[]).count(), Some(0));
}

/// The production change this fails for: a place or an entry that nobody can
/// read passing for one without a hook.
#[test]
fn what_cannot_be_read_is_not_none() {
    let place = tempfile::tempdir().unwrap();
    let file = place.path().join("user.json");
    let unclear = |text: &str, line: &[String]| {
        std::fs::write(&file, text).unwrap();
        let entries = Entries::of(&agent(&file, &[], line));
        assert_eq!(entries.count(), None, "{text} {line:?}");
        assert!(entries.may_ask_in_silence(), "{text} {line:?}");
    };
    unclear("no settings", &[]);
    for command in [
        "$HOME/bin/mimir-hook check",
        "\"$HOME/mimir-hook\" check",
        "~/bin/mimir-hook check",
        "bin/mimir-hook check",
        "/opt/mimir-hook-of-mine check",
        "sh -c '/opt/mimir-hook check'",
        "/opt/mimir-hook 'check",
    ] {
        unclear(&settings(&[command]), &[]);
    }
    unclear("{}", &["{ mimir-hook".to_owned()]);
}

/// The production change this fails for: a word being split or joined another
/// way than the shell does it.
#[test]
fn the_words_of_a_command_are_those_of_the_shell() {
    let words = |command: &str| {
        words_of(command).map(|words| {
            words
                .into_iter()
                .map(|word| (word.text, word.is_plain))
                .collect::<Vec<_>>()
        })
    };
    let plain = |text: &str| (text.to_owned(), true);
    assert_eq!(
        words("a  'b c'd \"e f\" g\\ h 'i'\\''j'"),
        Some(vec![
            plain("a"),
            plain("b cd"),
            plain("e f"),
            plain("g h"),
            plain("i'j"),
        ])
    );
    assert_eq!(
        words("'$HOME' $HOME").map(|words| words.iter().map(|word| word.1).collect::<Vec<_>>()),
        Some(vec![true, false])
    );
    assert_eq!(words("a 'b"), None);
    assert_eq!(words("a \"b"), None);
}
