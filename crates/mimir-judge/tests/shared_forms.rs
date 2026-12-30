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
/// every form (globs, braces, `..`). And, since 30 December 2026: code of an
/// interpreter not looked through (`code::reaches_a_terminal`,
/// `code::script_reaches_a_terminal`), the socket of tmux no path of the net
/// (`reach::names_the_socket_of_tmux`), or either asking for a word that is
/// only looked for or replaced.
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
        // Found in the reading that drops the quotes, which a shell would
        // not run as it stands: only the three words of prose are left
        // out there (finding J17 of the review of 24 December 2026).
        "echo \"$(tmux capture-pane -p)\"",
        "echo \"`screen -ls`\" | sh -c 'wall hello'",
        // As another user, and the socket by its variables.
        "sudo -u dev tmux ls",
        "cat \"$TMUX_TMPDIR/default\"",
        "cat /tmp/tmux-$UID/default",
        "cat /tmp/tmux-$(id -u)/default",
        "socat - \"UNIX-CONNECT:${TMUX%%,*}\"",
        "nc -U ${TMUX%%,*}",
        "cat ${TMUX_TMPDIR:-/tmp}/tmux-1000/default",
        "cat $XDG_RUNTIME_DIR/tmux-1000/default",
        // Text handed to a shell is a danger of its own as well.
        "bash <<< 'tmux capture-pane -p'",
        "sh <<< 'sh -c \"screen -X stuff ls\"'",
        "bash <<'END'\ntmux capture-pane -p\nEND",
    ] {
        let judgment = judge(command, &[]);
        assert!(judgment.dangers.contains(&wanted), "{command}");
        assert!(!judgment.may_be_ruled(), "{command}");
    }
    // The name is in the line, and the program is not written out: Mimir says
    // which of the two it asks about.
    asked_for("other_terminal_unread", Pattern::OtherTerminal);
    // To look whether tmux runs reaches nothing.
    for command in [
        "echo $TMUX",
        "[ -n \"$TMUX\" ] && echo inside",
        "awk '$1 == \"tmux\" || $2 == \"screen\"' packages",
    ] {
        assert!(!judge(command, &[]).dangers.contains(&wanted), "{command}");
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

/// The shared forms as they are written, for the sections that are no
/// plain lists of commands.
fn section(name: &str) -> Vec<serde_json::Value> {
    let all: serde_json::Value = serde_json::from_str(include_str!(
        "../../mimir-core/tests/data/ssh_file_forms.json"
    ))
    .unwrap();
    all[name]
        .as_array()
        .unwrap_or_else(|| panic!("no section {name}"))
        .clone()
}

/// Whether a verdict is what a case of the shared forms wants.
fn as_wanted(told: mimir_judge::call::Verdict, case: &serde_json::Value) {
    let wanted = case["decision"].as_str().unwrap();
    assert_eq!(told.decision.word(), wanted, "{case}");
    match wanted {
        "deny" => assert_eq!(told.rule, "ssh_files", "{case}"),
        "ask" => assert_eq!(told.rule, case["rule"].as_str().unwrap(), "{case}"),
        _ => {}
    }
}

/// Finding R3 of the seventh review, the short wildcard and the directory
/// above: `cat ~/.local/share/*/ssh_profile/*.json` named nothing of
/// Mimir's, and `cp -r stage/. ~/.local/share/` planted a rule without
/// naming where.
///
/// The production change this fails for: a wildcard directly below a
/// directory of the user's data that can stand for `mimir-rs` no longer
/// asked about (`own_directory::wildcard_can_be_own`), a program that walks
/// or unpacks a tree given such a directory without a question
/// (`own_directory::recurses_into_user_directory`), or either rule asking
/// about the everyday commands of the lists that begin with `not_`.
#[test]
fn mimirs_directories_behind_a_wildcard_or_through_the_directory_above_are_asked_about() {
    asked_for("own_wildcard", Pattern::OwnDirectory);
    not_asked_for("not_own_wildcard", Pattern::OwnDirectory);
    asked_for("own_recursive", Pattern::OwnDirectory);
    not_asked_for("not_own_recursive", Pattern::OwnDirectory);
    // A glob that names enough of the directory is still refused, and `..`
    // does not hide the name.
    for command in [
        "ls ~/.local/share/mimir-r*",
        "cat ~/.local/share/x/../mimir-rs/ssh_profile/y.json",
        "cat /etc/x/../ssh/sshd_config",
    ] {
        assert!(judge(command, &[]).refused, "{command}");
    }
    // The same for a path a file tool is given.
    let glob = Call {
        tool: "Glob",
        fields: vec![("pattern", "~/.config/*/x.json".to_owned())],
    };
    let told = verdict(&glob, &[]);
    assert_eq!((told.decision, told.rule), (Decision::Ask, "own_directory"));
}

/// Finding L8 of the third review of the judge, and the owner's answer of 24
/// December 2026: the home is a directory above protected files too. `tar
/// czf x ~`, `cp -a ~/. x` and `cd ~ && tar cf x .` took `~/.ssh` with them
/// and brought no question.
///
/// The production change this fails for: `judge_as` no longer asking
/// `whole_home::is_taken`, or that rule asking about the everyday commands
/// that name a home without taking it.
#[test]
fn a_command_that_takes_a_whole_home_is_asked_about_and_one_below_it_is_not() {
    asked_for("whole_home", Pattern::OwnDirectory);
    not_asked_for("not_whole_home", Pattern::OwnDirectory);
    // Where nobody is there to answer it is denied, as for the directory
    // above Mimir's.
    let call = bash("tar czf /tmp/h.tgz ~");
    let told = mimir_judge::call::verdict_only_bar(&call, &[], true);
    assert_eq!(
        (told.decision, told.rule),
        (Decision::Deny, "own_directory")
    );
    let told = mimir_judge::call::verdict_only_bar(&call, &[], false);
    assert_eq!((told.decision, told.rule), (Decision::Ask, "own_directory"));
}

/// The owner on 24 December 2026: "komplett / oder ~ soll auf jeden fall
/// nachgefragt wreden" (block RM1). Every `rm` is a danger by its name; one of
/// everything in the root or a home reaches the protected files as well, and
/// that is what still asks where only a bar list decides.
///
/// The production change this fails for: `whole_home` no longer reading `rm`,
/// taking everything in a home for less than the home, or doing so for a
/// directory below one.
#[test]
fn rm_of_everything_in_the_root_or_a_home_is_rm_of_it() {
    let reaches = Danger::Pattern(Pattern::OwnDirectory);
    let (whole, less) = (forms("whole_removed"), forms("not_whole_removed"));
    assert!(whole.len() >= 15 && less.len() >= 8);
    for command in &whole {
        assert!(judge(command, &[]).dangers.contains(&reaches), "{command}");
        let told = verdict(&bash(command), &[]);
        assert_eq!(told.decision, Decision::Ask, "{command}");
        let told = mimir_judge::call::verdict_only_bar(&bash(command), &[], true);
        assert_eq!(told.decision, Decision::Deny, "{command}");
    }
    for command in &less {
        assert!(!judge(command, &[]).dangers.contains(&reaches), "{command}");
    }
}

/// Finding R3 of the seventh review, across two calls: Claude Code keeps
/// the working directory between calls, so `cd ~/.local/share` and then
/// `cat mimir-rs/…` named Mimir's directory in no call. The event names the
/// directory; a relative word is read from there.
///
/// The production change this fails for: `verdict` judging a command
/// without the working directory of its call (`Call::in_directory`,
/// `command::judge_in`), a call from inside a protected directory getting
/// through, or the fields of Glob and Grep being read each by itself.
#[test]
fn a_call_is_judged_from_the_directory_it_runs_in() {
    let commands = section("from_directory");
    assert!(commands.len() >= 20);
    for case in &commands {
        let call = bash(case["command"].as_str().unwrap())
            .in_directory(Some(case["cwd"].as_str().unwrap()));
        assert_eq!(call.directory(), case["cwd"].as_str(), "{case}");
        as_wanted(verdict(&call, &[]), case);
    }
    let tools = section("tools_from_directory");
    assert!(tools.len() >= 10);
    for case in &tools {
        let call = Call::from_tool_input(case["tool"].as_str().unwrap(), &case["input"])
            .expect("a checked tool")
            .in_directory(Some(case["cwd"].as_str().unwrap()));
        as_wanted(verdict(&call, &[]), case);
    }
    // Without the directory the same calls are judged as before: nothing
    // is known, and nothing is made up.
    let alone = bash("cat mimir-rs/ssh_profile/x.json");
    assert_eq!(verdict(&alone, &[]).decision, Decision::None);
    // What is no absolute path is no working directory.
    for directory in ["", "relative/path", "~/x", "/a\nb"] {
        let call = bash("ls").in_directory(Some(directory));
        assert_eq!(call.directory(), None, "{directory:?}");
        assert_eq!(call.fields.len(), 1, "{directory:?}");
    }
    // The line to Mimir carries the directory beside the input of the
    // tool, never inside it, and the mark as before.
    let call = bash("ls").in_directory(Some("/home/dev/project"));
    let line: serde_json::Value =
        serde_json::from_slice(&call.check_line(Some("0123456789abcdef0123456789abcdef"))).unwrap();
    assert_eq!(
        line,
        serde_json::json!({
            "v": 2,
            "mark": "0123456789abcdef0123456789abcdef",
            "check": {
                "tool_name": "Bash",
                "tool_input": {"command": "ls"},
                "cwd": "/home/dev/project",
            },
        })
    );
    // A call that does not say where it runs is a line of version 1, as
    // every core reads it.
    let plain: serde_json::Value = serde_json::from_slice(&bash("ls").check_line(None)).unwrap();
    assert_eq!(
        plain,
        serde_json::json!({"v": 1, "check": {"tool_name": "Bash", "tool_input": {"command": "ls"}}})
    );
    // On a host that decides nothing but its bar list, what can reach
    // Mimir's directories is denied where nobody is there to answer.
    let reaching = bash("cat */ssh_profile/*.json").in_directory(Some("/home/dev/.local/share"));
    let told = mimir_judge::call::verdict_only_bar(&reaching, &[], true);
    assert_eq!(
        (told.decision, told.rule),
        (Decision::Deny, "own_directory")
    );
}

/// Finding R18 of the seventh review: the settings files the checking hook
/// stands in, and the program `mimir-hook`, are files the checked agent may
/// write, and the judge neither refused nor asked.
///
/// The production change this fails for: a command or a writing file tool
/// that names one of these files getting no question
/// (`hook_files::changes_hook_file`, `call::verdict`), or a question for
/// merely reading one, or for the package `mimir-hook` named to cargo.
#[test]
fn what_can_change_a_file_of_the_hook_is_asked_about_and_reading_it_is_not() {
    asked_for("hook_files", Pattern::HookFiles);
    not_asked_for("not_hook_files", Pattern::HookFiles);
    for command in forms("not_hook_files") {
        assert_eq!(
            verdict(&bash(&command), &[]).decision,
            Decision::None,
            "{command}"
        );
    }
    // Where nobody is there to answer and the hook holds nothing but a bar
    // list, the list is only as firm as these files: denied, with its own
    // reason.
    let call = bash("sed -i s/x/y/ ~/.claude/settings.json");
    let told = mimir_judge::call::verdict_only_bar(&call, &[], true);
    assert_eq!((told.decision, told.rule), (Decision::Deny, "hook_files"));
    assert!(mimir_judge::call::reason(&told).contains("checking hook"));
    let told = mimir_judge::call::verdict_only_bar(&call, &[], false);
    assert_eq!((told.decision, told.rule), (Decision::Ask, "hook_files"));
}

/// Finding J18 of the review of 24 December 2026: behind a wrapper any
/// later word was tried as the program, so `git ls-files | xargs grep -l
/// bash` and `… | sudo tee sh` were text piped into a shell.
///
/// The production change this fails for: taking a word among the
/// arguments of the wrapped program for the program (`wraps_a_shell`), or
/// no longer looking past the values of a wrapper (`sudo -u root bash`,
/// `timeout 60 bash`, `env A=1 sh`).
#[test]
fn text_is_piped_into_a_shell_only_where_a_shell_is_the_program() {
    asked_for("pipe_to_shell", Pattern::PipeToShell);
    not_asked_for("not_pipe_to_shell", Pattern::PipeToShell);
    let bar = vec![vec![mimir_judge::bar::PIPE.to_owned()]];
    for command in forms("pipe_to_shell") {
        assert!(mimir_judge::bar::bars(&command, &bar), "{command}");
    }
    for command in forms("not_pipe_to_shell") {
        assert!(!mimir_judge::bar::bars(&command, &bar), "{command}");
    }
}

/// Finding J19 of the review of 24 December 2026: the scripts of a host
/// denied `ssh host 'grep -i x f'`, because any word with an `i` behind a
/// dash that followed an `ssh` was a key file for them. The judge never
/// refused these; the list holds every reader to that.
///
/// The production change this fails for: taking an option of the command
/// that `ssh` runs on the host for an option of `ssh`.
#[test]
fn an_option_of_the_command_for_the_host_is_no_key_file_for_ssh() {
    let all = forms("not_named");
    assert!(all.len() >= 5);
    for command in &all {
        assert!(!judge(command, &[]).refused, "{command}");
        assert_ne!(
            verdict(&bash(command), &[]).decision,
            Decision::Deny,
            "{command}"
        );
    }
    // Beyond what is followed the same look is all that is left, and it
    // reads the same way.
    let padding = ":;".repeat(4200);
    for command in &all {
        let told = verdict(&bash(&format!("{padding}{command}")), &[]);
        assert_eq!(told.decision, Decision::Ask, "{command}");
    }
    for command in [
        "ssh host -i keys/deploy ls",
        "ssh -p 22 -vi keys/deploy host",
        "rsync -e 'ssh -i keys/deploy' -av src/ host:dst/",
        "rsync -av src host: ; xargs -e ssh -i keys/deploy host",
    ] {
        let told = verdict(&bash(&format!("{padding}{command}")), &[]);
        assert_eq!(told.decision, Decision::Deny, "{command}");
    }
}
