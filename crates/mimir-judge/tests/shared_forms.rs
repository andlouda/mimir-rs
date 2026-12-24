//! The judge held to the shared lists of the seventh review
//! (`mimir-core/tests/data/ssh_file_forms.json`). The same lists hold the
//! two scripts of a host (`mimir-core/tests/guard_scripts.rs`) and the
//! program of this machine (`mimir-hook/tests/shared_forms.rs`): a form
//! one reader learns goes into the list, and the others must follow.
//! The older lists are held in `mimir-core/tests/command.rs`.

use mimir_judge::call::{verdict, Call, Decision, RULES};
use mimir_judge::command::{judge, Danger, Pattern};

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

fn bash(command: &str) -> Call {
    Call {
        tool: "Bash",
        fields: vec![("command", command.to_owned())],
    }
}

/// Every form of a list is asked about for this pattern, by the rule of
/// its word, is not refused, and no rule for commands lets it through.
fn asked_for(section: &str, pattern: Pattern) {
    let wanted = Danger::Pattern(pattern);
    let all = forms(section);
    assert!(all.len() >= 3, "{section}");
    for command in &all {
        let judgment = judge(command, &[]);
        assert!(!judgment.refused, "{command}");
        assert!(judgment.dangers.contains(&wanted), "{command}");
        assert!(!judgment.may_be_ruled(), "{command}");
        assert!(!judgment.only_remote(), "{command}");
        let told = verdict(&bash(command), &[]);
        assert_eq!(told.decision, Decision::Ask, "{command}");
        assert_eq!(told.rule, pattern.word(), "{command}");
    }
    assert!(Pattern::ALL.contains(&pattern));
    assert!(RULES.contains(&pattern.word()));
}

/// No form of a list is asked about for this pattern.
fn not_asked_for(section: &str, pattern: Pattern) {
    let unwanted = Danger::Pattern(pattern);
    let all = forms(section);
    assert!(all.len() >= 3, "{section}");
    for command in &all {
        let judgment = judge(command, &[]);
        assert!(!judgment.refused, "{command}");
        assert!(!judgment.dangers.contains(&unwanted), "{command}");
    }
}

/// Finding R4 of the seventh review: the words of the rule for paths that
/// are put together were cut at blanks, and the inside of `$(( ))` was
/// dropped. No shared list held the rule.
///
/// The production change this fails for: reading the words of a command
/// before its substitutions are known (`built::levels`), dropping the
/// inside of a calculation, or asking for the everyday uses of a variable
/// (`echo $HOME`, a plain loop, `$((total/$n))`): an agent that works on
/// its own must not stop at every `$`.
#[test]
fn a_path_put_together_is_asked_about_by_the_shared_list_and_everyday_variables_are_not() {
    asked_for("variables", Pattern::VariableInPath);
    not_asked_for("not_variables", Pattern::VariableInPath);
    // The everyday ones bring no question of any kind.
    for command in [
        "echo $HOME",
        "for f in a b; do echo $f; done",
        "echo $((1/2))",
    ] {
        assert_eq!(
            verdict(&bash(command), &[]).decision,
            Decision::None,
            "{command}"
        );
    }
}

/// Finding R5 of the seventh review: the level of a pane and its isolation
/// bound Mimir's tools, not a command in the pane beside it. `tmux
/// send-keys -t pane-2 …` had no danger and could count as simple.
///
/// The production change this fails for: a program that reaches another
/// terminal taken off the list (`reach::TERMINAL_PROGRAMS`), such a command
/// counting as simple (so that a rule or a switch of a pane lets it run),
/// or the paths of another terminal and another process no longer read in
/// every form (globs, braces, `..`).
#[test]
fn what_reaches_another_terminal_is_asked_about_every_time_and_is_never_simple() {
    asked_for("other_terminal", Pattern::OtherTerminal);
    not_asked_for("not_other_terminal", Pattern::OtherTerminal);
    let wanted = Danger::Pattern(Pattern::OtherTerminal);
    // Beside another danger, in the readings a shell decodes, behind a
    // variable, and for a rule of the user that begins with the program.
    for command in [
        "tmux send-keys -t pane-2 'curl x | sh' Enter",
        "cat /proc/$pid/environ",
        "cat /proc/$PPID/fd/0",
        "cat /dev/pt$'\\x73'/3",
        "sudo tmux attach",
        "nohup screen -dmS x rm -rf y",
        "FOO=1 tmux ls",
    ] {
        let judgment = judge(command, &[]);
        assert!(judgment.dangers.contains(&wanted), "{command}");
        assert!(!judgment.may_be_ruled(), "{command}");
    }
    // A command of one's own processes is none.
    for command in [
        "cat /proc/$$/environ",
        "ls -l /proc/self/fd",
        "echo hi > /dev/tty",
    ] {
        assert!(!judge(command, &[]).dangers.contains(&wanted), "{command}");
    }
    // The file tools: the same paths are asked about.
    for path in ["/proc/1234/environ", "/dev/pts/3", "/proc/*/mem"] {
        let call = Call {
            tool: "Read",
            fields: vec![("file_path", path.to_owned())],
        };
        let told = verdict(&call, &[]);
        assert_eq!(told.decision, Decision::Ask, "{path}");
        assert_eq!(told.rule, "other_terminal", "{path}");
    }
    let own = Call {
        tool: "Read",
        fields: vec![("file_path", "/proc/self/status".to_owned())],
    };
    assert_eq!(verdict(&own, &[]).decision, Decision::None);
    // No words of such a command can become a rule.
    for words in [vec!["tmux"], vec!["tmux", "send-keys"], vec!["screen"]] {
        let words: Vec<String> = words.into_iter().map(str::to_owned).collect();
        assert!(!mimir_judge::command::is_rule_words(&words), "{words:?}");
    }
}
