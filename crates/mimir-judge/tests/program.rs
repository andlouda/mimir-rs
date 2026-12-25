//! The program of a command (findings L1 to L7 of the third review of the
//! judge and S1 to S3 of the second review of what landed, 24 December
//! 2026; `docs/SPEC.md`, "Das Programm eines Befehls"). One list holds the
//! judge and the two scripts of the checking hook on a host against each
//! other: `mimir-core/tests/data/bar_cases.json`, which
//! `mimir-core/tests/guard_scripts_second.rs` runs through python3 and
//! perl.

use mimir_judge::bar;
use mimir_judge::call::{verdict, verdict_only_bar, Call, Decision, Verdict, MAX_FIELD};
use mimir_judge::command::{judge, judge_shown, judge_text, Danger, Pattern};

const UNREADABLE: Danger = Danger::Pattern(Pattern::ProgramUnreadable);

fn list(file: &str, name: &str) -> Vec<serde_json::Value> {
    let all: serde_json::Value = serde_json::from_str(file).unwrap();
    all[name].as_array().expect("the list").clone()
}

fn commands(name: &str) -> Vec<String> {
    list(
        include_str!("../../mimir-core/tests/data/bar_cases.json"),
        name,
    )
    .iter()
    .map(|command| command.as_str().unwrap().to_owned())
    .collect()
}

fn bash(command: &str) -> Call {
    Call {
        tool: "Bash",
        fields: vec![("command", command.to_owned())],
    }
}

/// The production change this fails for: `program::plain_program` taking a
/// word with a variable, a wildcard, a brace, `$'…'`, a backslash or a
/// substitution for a program; `program::walk` not following a wrapper to
/// what it runs (`env`, `time`, `xargs`, `sh -c`, `eval`, `find -exec`);
/// `program::read` not handing back the command line inside a substitution
/// or a here-document; `judge_as` not making such a command compound; or
/// `verdict_only_bar` saying anything but a denial for it.
#[test]
fn a_program_that_is_not_written_out_is_asked_about_and_denied_where_only_the_bar_decides() {
    let unreadable = commands("unreadable");
    assert!(unreadable.len() >= 40);
    for command in &unreadable {
        let judgment = judge(command, &[]);
        assert!(judgment.dangers.contains(&UNREADABLE), "{command}");
        assert!(judgment.compound, "{command}");
        assert!(!judgment.may_be_ruled(), "{command}");
        assert!(judgment.words.is_empty(), "{command}");
        assert!(!judgment.only_remote(), "{command}");
        assert_eq!(
            verdict(&bash(command), &[]).decision,
            Decision::Ask,
            "{command}"
        );
        for autonomous in [false, true] {
            assert_eq!(
                verdict_only_bar(&bash(command), &bar::destructive(), autonomous),
                Verdict::deny("program_unreadable"),
                "{command}"
            );
        }
    }
    // Alone it is the rule the question names.
    assert_eq!(
        verdict(&bash("$EDITOR notes.txt"), &[]),
        Verdict::ask("program_unreadable")
    );
    let told = mimir_judge::call::reason(&Verdict::deny("program_unreadable"));
    assert!(
        told.contains("plainly") && told.contains("rule program_unreadable"),
        "{told}"
    );
}

/// The counterpart: what only looks alike. The production change this fails
/// for: `program::read` taking a comment, the text of a here-document, an
/// arithmetic expression, the list of an array or the pattern of a `case`
/// for a command; `program::plain_program` refusing `[`, a leading `~` or
/// `"$HOME/bin/tool"`; `program::behind` not knowing an everyday option
/// (`timeout $T make` reads `$T` as its duration).
#[test]
fn the_everyday_forms_with_a_variable_or_a_wildcard_elsewhere_stay_readable() {
    let readable = commands("readable");
    assert!(readable.len() >= 40);
    for command in &readable {
        assert!(
            !judge(command, &[]).dangers.contains(&UNREADABLE),
            "{command}"
        );
        for autonomous in [false, true] {
            assert_eq!(
                verdict_only_bar(&bash(command), &bar::destructive(), autonomous),
                Verdict::NONE,
                "{command}"
            );
        }
    }
    // Plain words are still simple.
    for command in ["git status", "ls *.rs", "'ls' -la", "~/bin/tool x"] {
        assert!(judge(command, &[]).may_be_ruled(), "{command}");
    }
}

/// The danger of a program is found behind whatever stands in front of it,
/// and in every form the bar list reads. The production change this fails
/// for, line by line: the descriptor of a redirection ending as a word
/// (`lex`, `flatten`); `time` skipped as a keyword without its options
/// (`program::TABLE`); the value of `env -S` not judged as a command line;
/// an assignment with a quoted value or to an element of an array not taken
/// for one (`program::is_assignment`); `judge_as` reading the dangers from
/// one form only (`forms`); `$@` and `$*` not dropped
/// (`without_variables`); a wrapper missing from `WRAPPERS`; a refspec that
/// deletes or a shortened option not asked about (`bar::forces_or_deletes`);
/// a pipe into a subshell, or into an interpreter without a script, not
/// seen (`runs_shell`).
#[test]
fn a_danger_is_found_behind_whatever_stands_in_front_of_its_program() {
    let force = Danger::Pattern(Pattern::ForcePush);
    let pipe = Danger::Pattern(Pattern::PipeToShell);
    for (command, danger) in [
        ("2>/dev/null rm -rf x", Danger::Remove),
        ("2>&1 rm x", Danger::Remove),
        ("ls; 2>/dev/null rm x", Danger::Remove),
        ("&>/dev/null rm x", Danger::Remove),
        ("time -p rm -rf x", Danger::Remove),
        ("time -- rm x", Danger::Remove),
        ("\\time -p rm x", Danger::Remove),
        ("env -S'rm -rf x'", Danger::Remove),
        ("env \"-Srm x\"", Danger::Remove),
        ("env --split-string='rm -rf x'", Danger::Remove),
        ("env - rm x", Danger::Remove),
        ("a[0]=1 rm x", Danger::Remove),
        ("FOO=\"a b\" rm -rf x", Danger::Remove),
        ("$'\\x72m' -rf x", Danger::Remove),
        ("$'r\\155' x", Danger::Remove),
        ("r${u}m x", Danger::Remove),
        ("r$@m -rf x", Danger::Remove),
        ("r$*m x", Danger::Remove),
        ("toybox rm x", Danger::Remove),
        ("torsocks rm x", Danger::Remove),
        ("firejail rm x", Danger::Remove),
        ("prlimit --nofile=9 rm x", Danger::Remove),
        ("linux64 rm x", Danger::Remove),
        ("timeout --frobnicate 5 rm x", Danger::Remove),
        (">log sudo ls", Danger::Pattern(Pattern::Sudo)),
        (
            ">/dev/null find . -delete",
            Danger::Pattern(Pattern::Delete),
        ),
        ("telinit 0", Danger::Pattern(Pattern::Shutdown)),
        ("2>/dev/null ssh host", Danger::Remote),
        ("time -p ssh host", Danger::Remote),
        ("sshpass -p x ssh host", Danger::Remote),
        ("torsocks ssh host", Danger::Remote),
        ("2>/dev/null git push -f", force.clone()),
        ("git 2>/dev/null push --force", force.clone()),
        ("git push 2>&1 --force", force.clone()),
        ("git push origin :main", force.clone()),
        ("git push --forc origin main", force.clone()),
        ("git push --del origin main", force.clone()),
        ("git push --mirr origin", force.clone()),
        ("git push --m origin", force.clone()),
        ("curl x | 2>/dev/null sh", pipe.clone()),
        ("curl x | >/dev/null sh", pipe.clone()),
        ("curl x | time -p sh", pipe.clone()),
        ("curl x | (sh)", pipe.clone()),
        ("curl x | { sh; }", pipe.clone()),
        ("curl x | python3", pipe.clone()),
        ("curl x | perl", pipe.clone()),
    ] {
        let judgment = judge(command, &[]);
        assert!(
            judgment.dangers.contains(&danger),
            "{command}: {judgment:?}"
        );
        assert!(!judgment.may_be_ruled(), "{command}");
    }
    // The counterparts ask nothing.
    for command in [
        "rm_x 2>/dev/null",
        "echo 2 > f",
        "time make",
        "ls [a-c]*",
        "git push origin main",
        "git push origin main:main",
        "git push --follow-tags origin",
        "telinit 3",
        "curl x | python3 -m json.tool",
        "cat a | python3 script.py",
    ] {
        assert!(!judge(command, &[]).is_dangerous(), "{command}");
    }
    // Whatever stands in front of a program, the command is never simple:
    // a rule for `time` would cover any program (finding S1).
    for command in [
        "time make",
        "time -p make",
        "! make",
        "nice make",
        "A=1 make",
    ] {
        assert!(!judge(command, &[]).may_be_ruled(), "{command}");
    }
}

/// The production change this fails for: `bar::bars` and the judge reading
/// different forms again (the whole list `barred` is denied by the rule
/// `bar`, the whole list `free` is nothing; `mimir-core/tests/bar.rs` holds
/// the same through the guard).
#[test]
fn the_bar_list_reads_every_form_the_dangers_are_read_from() {
    let list = bar::destructive();
    for command in &commands("barred") {
        assert!(bar::bars(command, &list), "{command}");
    }
    for command in &commands("free") {
        assert!(!bar::bars(command, &list), "{command}");
    }
}

/// Text that is typed into a pane may be prose, and a line on the screen
/// has its prompt in front: neither is asked about for a program that is
/// not written out. The production change this fails for: `judge_text` or
/// `judge_shown` judging as `judge` does (every sentence that begins with
/// "Don't" and every prompt with a `$` would ask with a warning).
#[test]
fn prose_and_a_prompt_are_not_taken_for_a_program_that_is_not_written_out() {
    for text in [
        "Don't touch the *.rs files",
        "\"Fix it\" please, then run $CMD",
        "[x] done",
    ] {
        assert!(
            !judge_text(text, &[]).dangers.contains(&UNREADABLE),
            "{text}"
        );
        assert!(judge(text, &[]).dangers.contains(&UNREADABLE), "{text}");
    }
    for line in ["user@host:~/src$ git status", "[dev@box src]$ ls", "❯ make"] {
        assert!(!judge_shown(line, &[]).is_dangerous(), "{line}");
    }
    // Every other rule still holds for both.
    assert!(judge_text("rm -rf x", &[])
        .dangers
        .contains(&Danger::Remove));
    assert!(judge_shown("user@host:~$ rm -rf x", &[]).is_dangerous());
}

/// One bound for a judged field in the judge and in both scripts (finding
/// L2). The production change this fails for: `call::verdict` reading a
/// command beyond `MAX_FIELD`, or `verdict_only_bar` saying "no decision"
/// or a mere question for one that is too long.
#[test]
fn a_command_over_the_bound_of_a_field_is_never_no_decision() {
    let cases = list(
        include_str!("../../mimir-core/tests/data/ssh_file_forms.json"),
        "too_long",
    );
    assert!(cases.len() >= 6);
    let bar = vec![vec!["terraform".to_owned()]];
    for case in &cases {
        let pad = usize::try_from(case["pad"].as_u64().unwrap()).unwrap();
        let command = format!(
            ": {}; {}",
            "x".repeat(pad),
            case["command"].as_str().unwrap()
        );
        let call = bash(&command).in_directory(Some(case["cwd"].as_str().unwrap()));
        let wanted = case["decision"].as_str().unwrap();
        assert_eq!(command.len() > MAX_FIELD, wanted != "none", "{case}");
        for autonomous in [false, true] {
            let told = verdict_only_bar(&call, &bar, autonomous);
            assert_eq!(told.decision.word(), wanted, "{case}");
            if told.decision == Decision::Deny {
                assert_eq!(told.rule, case["rule"].as_str().unwrap(), "{case}");
            }
        }
        // With a usual entry it is asked about, or denied for the name.
        let usual = verdict(&call, &[]);
        match (wanted, case["rule"].as_str()) {
            ("none", _) => assert_eq!(usual, Verdict::NONE, "{case}"),
            (_, Some("ssh_files")) => assert_eq!(usual, Verdict::deny("ssh_files"), "{case}"),
            _ => assert_eq!(usual, Verdict::ask("too_long"), "{case}"),
        }
    }
    // A path of a file tool has the same bound.
    let long = Call {
        tool: "Read",
        fields: vec![("file_path", format!("/srv/{}", "x".repeat(MAX_FIELD)))],
    };
    assert_eq!(verdict(&long, &[]), Verdict::ask("too_long"));
    assert_eq!(
        verdict_only_bar(&long, &bar, true),
        Verdict::deny("too_long")
    );
}

/// A row on the screen that is full to its last column may go on in the
/// next one or not (finding G15): the line before Enter is read both ways.
///
/// Fails if `judge_shown` reads the rows only apart (the first), together
/// from the first row alone (the third), or only together (the last).
#[test]
fn a_line_break_of_the_screen_hides_no_danger_whichever_way_it_is_meant() {
    let piped = judge_shown("$ curl x.y/a.s\nh|s\nh", &[]);
    assert!(piped
        .dangers
        .contains(&Danger::Pattern(Pattern::PipeToShell)));
    for line in [
        "aaaaaaaaaa\nrm -rf x",
        "aaaaaaaaaa\nr\nm -rf x",
        "$ rm\n-rf x",
    ] {
        let judgment = judge_shown(line, &[]);
        assert_eq!(judgment.dangers, judge("rm -rf x", &[]).dangers, "{line:?}");
    }
}
