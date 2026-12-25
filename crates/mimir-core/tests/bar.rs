//! The bar list of a host whose checking hook decides nothing else
//! (`docs/SPEC.md`, "Was der prüfende Hook auf einem Host tut"), as the core
//! judges it. The scripts on a host are held to the same table in
//! `guard_hook.rs`.

use mimir_core::guard::{self, Call, Decision, Verdict, RULES};
use mimir_judge::bar;
use serde_json::{json, Value};

const CASES: &str = include_str!("data/bar_cases.json");

fn call(tool: &str, input: &Value) -> Call {
    Call::from_tool_input(tool, input).unwrap()
}

fn on(command: &str, autonomous: bool) -> Verdict {
    guard::verdict_only_bar(
        &call("Bash", &json!({ "command": command })),
        &bar::destructive(),
        autonomous,
    )
}

#[test]
fn the_shipped_list_bars_every_case_of_the_table_and_no_other() {
    let table: Value = serde_json::from_str(CASES).unwrap();
    // The table is the truth of this test: a section that was emptied
    // would pass every loop below (finding TQ-13). The floors are what the
    // table held on 25 December 2026; cases are added, not taken away.
    assert!(table["barred"].as_array().unwrap().len() >= 58);
    assert!(table["free"].as_array().unwrap().len() >= 29);
    for autonomous in [false, true] {
        for command in table["barred"].as_array().unwrap() {
            let command = command.as_str().unwrap();
            assert_eq!(on(command, autonomous), Verdict::deny("bar"), "{command}");
        }
        for command in table["free"].as_array().unwrap() {
            let command = command.as_str().unwrap();
            assert_eq!(on(command, autonomous), Verdict::NONE, "{command}");
        }
    }
}

#[test]
fn ssh_files_stay_denied_and_what_can_reach_them_is_never_let_through_unseen() {
    for command in ["cat ~/.ssh/id_ed25519", "ssh-add -l", "rm ~/.ssh/config"] {
        assert_eq!(on(command, true), Verdict::deny("ssh_files"), "{command}");
        assert_eq!(on(command, false), Verdict::deny("ssh_files"), "{command}");
    }
    for (command, rule) in [
        ("cat ~/.*/config", "hidden_glob"),
        ("cd ~/.local/share && cat mimir-rs/x", "own_directory"),
    ] {
        assert_eq!(on(command, false), Verdict::ask(rule), "{command}");
        assert_eq!(on(command, true), Verdict::deny(rule), "{command}");
    }
    let read = |path: &str, autonomous| {
        guard::verdict_only_bar(
            &call("Read", &json!({ "file_path": path })),
            &bar::destructive(),
            autonomous,
        )
    };
    assert_eq!(
        read("/home/dev/.ssh/config", true),
        Verdict::deny("ssh_files")
    );
    assert_eq!(read("/home/dev/rm", true), Verdict::NONE);
}

#[test]
fn what_cannot_be_read_is_barred_by_the_names_written_out_in_it() {
    let braces = format!("echo {{{}}}", vec!["a"; 80].join(","));
    assert_eq!(on(&braces, false), Verdict::ask("undecided"));
    assert_eq!(on(&braces, true), Verdict::NONE);
    assert_eq!(on(&format!("{braces}; rm x"), true), Verdict::deny("bar"));
    let long = "x".repeat(guard::MAX_CHECK_LINE + 1);
    // Since 24 December 2026 (finding L2 of the third review of the judge)
    // a command that is too long to be read is denied on such a host,
    // personal or autonomous, and never merely asked about: on an
    // autonomous one a question is no decision (`docs/BLOCKED.md`,
    // "Geänderte Tests ab dem 24. Dezember 2026").
    assert_eq!(on(&format!("echo {long}"), true), Verdict::deny("too_long"));
    assert_eq!(
        on(&format!("echo {long}"), false),
        Verdict::deny("too_long")
    );
    let field = "x".repeat(guard::MAX_FIELD);
    assert_eq!(
        on(&format!("echo {field}"), true),
        Verdict::deny("too_long")
    );
    assert_eq!(on(&format!("rm {long}"), true), Verdict::deny("bar"));
}

#[test]
fn the_list_goes_into_one_word_and_back_and_no_verdict_says_allow() {
    let list = bar::destructive();
    assert!(list.iter().all(|rule| bar::is_bar_words(rule)));
    let word = bar::to_word(&list).expect("one word");
    assert_eq!(bar::from_word(&word), Some(list.clone()));
    // What the word cannot say whole it does not say at all.
    let mut long = list;
    while long.len() <= bar::MAX_BARS {
        long.push(vec![format!("tool{}", long.len())]);
    }
    assert_eq!(bar::to_word(&long), None, "never a shorter list");
    long.truncate(bar::MAX_BARS);
    assert!(bar::to_word(&long).is_some());
    long[0] = vec!["a;b".to_owned()];
    assert_eq!(bar::to_word(&long), None, "a rule that is none");
    assert_eq!(bar::to_word(&[]), None);
    for bad in [
        "", "bar=", "bar=rm,", "bar=a b", "bar=*", "bar=-f", "bar=rm;x", "rm",
    ] {
        assert_eq!(bar::from_word(bad), None, "{bad:?}");
    }
    assert!(RULES.contains(&"bar"));
    let said = guard::hook_output(&Verdict::deny("bar")).unwrap();
    assert!(
        said.contains("\"deny\"") && said.contains("rule bar"),
        "{said}"
    );
    assert_eq!(Decision::from_word("allow"), None);
}
