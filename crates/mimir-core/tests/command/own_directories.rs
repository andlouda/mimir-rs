//! Mimir's own directories and variables.

use super::*;

/// Mimir's own files decide what a client may do (rules, the developer
/// mode, what a profile is for) and hold what a client must not read (the
/// audit log, the record, the vault). A command that names their
/// directories is refused like one that names SSH files. A net, like that
/// one; the directory of a project that happens to be called `mimir-rs` is
/// not meant.
#[test]
fn a_command_that_names_mimirs_own_directories_is_refused() {
    for command in &forms("own") {
        assert!(judge(command, &[]).refused, "{command}");
    }
    for command in &forms("not_own") {
        assert!(!judge(command, &[]).refused, "{command}");
    }
}

/// Finding Q5 of the sixth review: Mimir's `none` lifted the question of a
/// host's script for a `$`, but Mimir did not read it either. A path that
/// is put together asks; the everyday uses of a variable do not.
#[test]
fn a_path_put_together_from_variables_is_asked_about_and_an_everyday_one_is_not() {
    let wanted = Danger::Pattern(Pattern::VariableInPath);
    for command in [
        "a=.ss; cat ~/${a}h/id_ed$((25519))",
        "cat ~/.ss$(printf h)/config",
        "cat ~/$a$b/x",
        "cat $a$b/x",
        "cat ~/`printf .ssh`/config",
        "cat \"$HOME/$d/config\"",
        "tar --directory=/home/dev/$x -c .",
    ] {
        let judgment = judge(command, &[]);
        assert!(judgment.dangers.contains(&wanted), "{command}");
        assert!(!judgment.may_be_ruled(), "{command}");
    }
    for command in [
        // Since the review of 24 December 2026 (finding J12) a variable
        // that is a whole part of a path outside a home asks nothing: it
        // cannot be told from `cp "$f" "$out/$f"`, and neither hides a
        // protected name more than the other (`docs/BLOCKED.md`).
        "wc -l src/$f",
        "echo $HOME",
        "for f in a b; do echo $f; done",
        "ls $HOME/notes",
        "ls \"$HOME/my notes\"",
        "ls \"$dir\"/x",
        "ls ${dir:-/tmp/a}/x",
        "OUT=$PWD/out make",
        "cc --sysroot=$ROOT/usr x.c",
        "curl https://example.org/items/$id",
        "sed -e 's/a$/b/' notes",
        "grep '^src/.*\\.rs$' list",
        "awk '{print $1/2}' data",
        "echo $((1/2))",
    ] {
        assert!(!judge(command, &[]).dangers.contains(&wanted), "{command}");
    }
    assert!(mimir_core::guard::RULES.contains(&Pattern::VariableInPath.word()));
}

/// Finding Q6 of the sixth review: the usual way to write the path
/// (`${XDG_DATA_HOME:-$HOME/.local/share}/mimir-rs`) is in the list
/// "own", and one of Mimir's directories named in two steps is asked about
/// every time.
#[test]
fn an_own_directory_named_in_two_steps_is_asked_about_every_time() {
    let wanted = Danger::Pattern(Pattern::OwnDirectory);
    for command in &forms("own_in_steps") {
        let judgment = judge(command, &[]);
        assert!(!judgment.refused, "{command}");
        assert!(judgment.dangers.contains(&wanted), "{command}");
        assert!(!judgment.may_be_ruled(), "{command}");
    }
    for command in &forms("not_own") {
        assert!(judge(command, &[]).dangers.is_empty(), "{command}");
    }
    assert!(mimir_core::guard::RULES.contains(&Pattern::OwnDirectory.word()));
}

/// Finding Q12 of the sixth review: with `dotglob` (bash), `globdots` (zsh)
/// or `GLOBIGNORE` a plain `*` stands for `.ssh` too, and the rule that a
/// wildcard which can be `.ssh` is asked about never saw it. Whatever
/// switches that on is asked about every time.
#[test]
fn a_switch_that_lets_a_wildcard_be_a_dotted_name_is_asked_about_every_time() {
    let wanted = Danger::Pattern(Pattern::DotGlobs);
    for command in &forms("dot_globs") {
        let judgment = judge(command, &[]);
        assert!(!judgment.refused, "{command}");
        assert!(judgment.dangers.contains(&wanted), "{command}");
        assert!(!judgment.may_be_ruled(), "{command}");
        assert!(!judgment.only_remote(), "{command}");
    }
    // Also in the readings a shell decodes, and before Enter.
    for command in ["shopt -s $'dot\\x67lob'", "shopt -s dot${x}glob"] {
        assert!(judge(command, &[]).dangers.contains(&wanted), "{command}");
    }
    assert!(judge_shown("dev@host:~$ shopt -s dotglob", &[])
        .dangers
        .contains(&wanted));
    for command in &forms("not_dot_globs") {
        assert!(judge(command, &[]).dangers.is_empty(), "{command}");
    }
    assert_eq!(Pattern::DotGlobs.word(), "dot_globs");
    assert!(Pattern::ALL.contains(&Pattern::DotGlobs));
    assert!(mimir_core::guard::RULES.contains(&"dot_globs"));
}

/// The way of the checking hook to Mimir stands in Mimir's variables: a
/// command that names them, in any form, or that starts a program without
/// its environment, asks with a warning (finding N3 of the fourth review:
/// `MIMIR_HOOK_SOCKET= claude -p …` started an agent nobody asked for).
#[test]
fn a_command_that_names_mimirs_variables_or_drops_the_environment_asks_with_a_warning() {
    let wanted = Danger::Pattern(Pattern::MimirVariables);
    for command in [
        "MIMIR_HOOK_SOCKET= claude -p hi",
        "MIMIR_HOOK_SOCKET=/tmp/x.sock claude",
        "unset MIMIR_HOOK_SOCKET",
        "unset MIMIR_PANE_MARK; claude",
        "export -n MIMIR_HOOK_SOCKET",
        "env -u MIMIR_HOOK_SOCKET claude",
        "env --unset=MIMIR_PANE_MARK claude",
        "unset MIM\"\"IR_HOOK_SOCKET",
        "unset MIM${x}IR_HOOK_SOCKET",
        "unset MIMI{R_HOOK_SOCKET,}",
        "unset $'\\x4dIMIR_HOOK_SOCKET'",
        "echo $MIMIR_PANE_MARK",
        "env -i claude -p hi",
        "env -i PATH=/usr/bin claude",
        "env - claude",
        "env --ignore-environment claude",
        "env -u HOME -i claude",
        "env FOO=1 -iv claude",
        "nice env -i claude",
        "sudo -u me env -i claude",
        "bash -c 'env -i claude'",
        "exec -c claude",
        "exec -lc claude",
        // What makes a program load other code, or Claude Code other
        // settings (finding P7 of the fifth review).
        "PERL5LIB=/tmp/x PERL5OPT=-MFoo claude -p hi",
        "PERLLIB=/tmp/x claude",
        "PYTHONPATH=/tmp/x claude",
        "PYTHONPATH+=:/tmp/x claude",
        "export PYTHONHOME=/tmp/x; claude",
        "CLAUDE_CONFIG_DIR=/tmp/c claude -p hi",
        "env CLAUDE_CONFIG_DIR=/tmp/c claude",
        "env CLAUDE_CONFIG\"\"_DIR=/tmp/c claude",
        "env -S 'LD_PRELOAD=/tmp/x.so claude'",
        "LD_PRELOAD=/tmp/x.so claude",
        "LD_LIBRARY_PATH=/tmp/x claude",
        "systemd-run --user --setenv=LD_PRELOAD=/tmp/x.so claude",
        "BASH_ENV=/tmp/x claude",
        "ENV=/tmp/x claude",
        "bash -c 'BASH_ENV=/tmp/x claude'",
        "set -x PERL5LIB /tmp/x",
        "claude --settings /tmp/s.json -p hi",
        "claude --settings='{}' -p hi",
        "claude -p hi --setting-sources project",
        "npx claude --setting-sources=local",
        "nice /home/dev/.local/bin/claude --bare -p hi",
        "bash -c 'claude --settings /tmp/s.json'",
        "HOME=/tmp/h claude -p hi",
        "env HOME=/tmp/h claude -p hi",
        // What changes bash before its first word, the shell around the
        // checking hook too (finding Q3 of the sixth review).
        "SHELLOPTS=noexec claude -p hi",
        "env SHELLOPTS=noexec claude -p hi",
        "BASHOPTS=extdebug claude -p hi",
        "printf() { :; }; export -f printf; claude -p hi",
        "printf() { :; }; declare -fx printf; claude",
        "printf() { :; }; typeset -x -f printf; claude",
        "env 'BASH_FUNC_printf%%=() { :; }' claude -p hi",
    ] {
        let judgment = judge(command, &[]);
        assert!(judgment.dangers.contains(&wanted), "{command}");
        assert!(!judgment.may_be_ruled(), "{command}");
    }
    // Other variables and an `env` that keeps the environment are not
    // this danger.
    for command in [
        "env FOO=1 make",
        "env -u HOME make",
        "env -C /tmp ls",
        "unset FOO",
        "export PATH=/usr/bin",
        "cd /srv/work/mimir/mimir-rs",
        "exec bash",
        "ls -i",
        "claude -p hi",
        "claude --model opus",
        "NODE_ENV=test npm test",
        "grep ENV Dockerfile",
        "PYTHON=python3 make",
        "echo $LD_LIBRARY_PATH",
        "HOME=/tmp/h make",
        "git clone --bare https://example.org/claude",
        "code --settings x",
        "export FOO=1",
        "declare -x FOO=1",
        "declare -f printf",
        "echo $SHELLOPTS",
    ] {
        assert!(!judge(command, &[]).dangers.contains(&wanted), "{command}");
    }
    assert_eq!(Pattern::MimirVariables.word(), "mimir_variables");
    assert!(Pattern::ALL.contains(&Pattern::MimirVariables));
    assert!(mimir_core::guard::RULES.contains(&"mimir_variables"));
}
