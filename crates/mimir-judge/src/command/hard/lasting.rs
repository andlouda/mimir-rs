//! What goes on after auto mode has ended, or gives the words of later
//! commands another meaning: jobs for later, units, and whatever changes
//! what the shell of the pane does with a line it is given.

use super::super::is_short_cluster;

/// What `systemctl` and `loginctl` only tell.
const QUERIES: [&str; 13] = [
    "status",
    "show",
    "cat",
    "help",
    "is-active",
    "is-enabled",
    "is-failed",
    "list-units",
    "list-unit-files",
    "list-timers",
    "list-sockets",
    "list-dependencies",
    "list-sessions",
];

/// Variables of a shell that say which program a name is, or what runs at
/// every prompt, at every `cd` or when a program wants an editor or a pager.
/// Set for one command (`PATH=… make`) they end with it; set in the shell
/// they stay.
const LASTING_VARIABLES: [&str; 25] = [
    "PATH",
    "path",
    "FPATH",
    "fpath",
    "CDPATH",
    "cdpath",
    "PROMPT_COMMAND",
    "PROMPT",
    "RPROMPT",
    "PS0",
    "PS1",
    "PS2",
    "PS4",
    "precmd_functions",
    "preexec_functions",
    "chpwd_functions",
    "EDITOR",
    "VISUAL",
    "FCEDIT",
    "PAGER",
    "MANPAGER",
    "LESSOPEN",
    "GIT_PAGER",
    "GIT_EDITOR",
    "GIT_SSH_COMMAND",
];

/// Whether a word names one of [`LASTING_VARIABLES`], with a value or
/// without.
fn names_a_lasting_variable(word: &str) -> bool {
    let name = word.split(['=', '[']).next().unwrap_or(word);
    LASTING_VARIABLES.contains(&name.trim_end_matches('+'))
}

/// Whether a command that is nothing but assignments sets one of them.
pub(super) fn sets_a_lasting_variable(words: &[&str]) -> bool {
    words.iter().any(|word| names_a_lasting_variable(word))
}

/// The keys of `git config` whose value Git runs as a program or reads
/// commands from.
fn is_a_key_that_runs(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    let of_a_section = [
        "alias.",
        "filter.",
        "credential.",
        "diff.",
        "merge.",
        "include",
        "pager.",
    ]
    .iter()
    .any(|section| key.starts_with(section));
    of_a_section
        || matches!(
            key.split('=').next(),
            Some(
                "core.hookspath"
                    | "core.sshcommand"
                    | "core.pager"
                    | "core.editor"
                    | "core.fsmonitor"
                    | "sequence.editor"
                    | "gpg.program"
            )
        )
}

/// Whether `git config`, or the settings of a package manager, are written
/// where later commands run what they name: in the settings of the user or
/// of the machine, or a key of a repository that names a program.
pub(super) fn sets_what_runs_later(program: &str, arguments: &[&str]) -> bool {
    match program {
        "git" => {
            let Some(at) = arguments.iter().position(|word| *word == "config") else {
                return false;
            };
            let behind = &arguments[at + 1..];
            let only_tells = behind.iter().any(|word| {
                matches!(*word, "-l" | "--list" | "list" | "get") || word.starts_with("--get")
            });
            let elsewhere = behind.iter().any(|word| {
                matches!(*word, "--global" | "--system" | "-f") || word.starts_with("--file")
            });
            !only_tells && (elsewhere || behind.iter().any(|word| is_a_key_that_runs(word)))
        }
        "npm" | "pnpm" | "yarn" => {
            let mut plain = arguments.iter().filter(|word| !word.starts_with('-'));
            let is_config = matches!(plain.next(), Some(&"config" | &"c"));
            is_config && matches!(plain.next(), Some(&"set" | &"delete" | &"edit"))
        }
        _ => false,
    }
}

/// Whether what a program sets up goes on after auto mode has ended: a job
/// for later, a unit, or another meaning for the words of later commands.
pub(super) fn lasts(program: &str, arguments: &[&str]) -> bool {
    match program {
        "at" | "batch" => true,
        "crontab" => arguments != ["-l"],
        // Without a word they only tell.
        "alias" | "trap" | "abbr" => arguments.iter().any(|word| !matches!(*word, "-p" | "-l")),
        // Options in capitals list what is bound; anything else binds.
        "bind" => arguments
            .iter()
            .any(|word| !matches!(*word, "-l" | "-p" | "-P" | "-s" | "-S" | "-v" | "-V" | "-X")),
        "complete" => !arguments.is_empty() && arguments != ["-p"],
        "bindkey" | "zle" | "enable" | "autoload" | "zmodload" | "add-zsh-hook" => {
            !arguments.is_empty()
        }
        "hash" => arguments
            .iter()
            .any(|word| is_short_cluster(word) && word.contains('p')),
        "export" | "declare" | "typeset" | "local" | "readonly" | "set" => {
            sets_a_lasting_variable(arguments)
        }
        "function" => true,
        "systemctl" | "loginctl" => arguments
            .iter()
            .find(|word| !word.starts_with('-'))
            .is_some_and(|verb| !QUERIES.contains(verb)),
        _ => false,
    }
}
