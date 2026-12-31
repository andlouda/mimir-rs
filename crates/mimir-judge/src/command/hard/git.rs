//! What Git is handed to run (findings M1 and M3 of the review of
//! `cee393bc`): settings for one command (`git -c core.sshCommand=…`), the
//! options and subcommands that take a command line (`rebase -x`, `submodule
//! foreach`, `bisect run`), and addresses that are one (`ext::…`).

use super::carriers::{is_option, option_values, Carried, Words};

/// Sections in which every key names a program, or settings that can.
const SECTIONS: [&str; 7] = [
    "alias.",
    "filter.",
    "credential.",
    "diff.",
    "merge.",
    "include",
    "pager.",
];

/// How a key ends whose value is a program or a command line, whatever its
/// section (`mergetool.x.cmd`, `gpg.ssh.program`, `trailer.x.command`).
const PROGRAMS: [&str; 21] = [
    "command",
    "cmd",
    "sshcommand",
    "pager",
    "editor",
    "askpass",
    "fsmonitor",
    "program",
    "external",
    "textconv",
    "driver",
    "clean",
    "smudge",
    "process",
    "helper",
    "difffilter",
    "gitproxy",
    "uploadpack",
    "receivepack",
    "defaultkeycommand",
    "packobjectshook",
];

/// Keys that run nothing, by how they begin. One that is in neither list is
/// asked about where it is set for one command.
const HARMLESS: [&str; 41] = [
    "user.",
    "author.",
    "committer.",
    "color.",
    "column.",
    "commit.",
    "push.",
    "pull.",
    "fetch.",
    "log.",
    "init.default",
    "advice.",
    "format.",
    "status.",
    "branch.",
    "rerere.",
    "blame.",
    "http.",
    "gc.",
    "pack.",
    "index.",
    "feature.",
    "rebase.",
    "tag.",
    "stash.",
    "checkout.",
    "clone.",
    "transfer.",
    "core.autocrlf",
    "core.quotepath",
    "core.filemode",
    "core.ignorecase",
    "core.symlinks",
    "core.abbrev",
    "core.longpaths",
    "core.compression",
    "core.whitespace",
    "core.safecrlf",
    "core.eol",
    "core.preloadindex",
    "core.untrackedcache",
];

/// Keys of the sections `diff` and `merge` that only say how a difference
/// or a merge looks.
const LOOKS: [&str; 15] = [
    "diff.algorithm",
    "diff.renames",
    "diff.renamelimit",
    "diff.context",
    "diff.colormoved",
    "diff.mnemonicprefix",
    "diff.noprefix",
    "diff.wserrorhighlight",
    "diff.submodule",
    "diff.ignoresubmodules",
    "merge.ff",
    "merge.conflictstyle",
    "merge.log",
    "merge.renames",
    "merge.renamelimit",
];

/// The name of a key without its value, in small letters.
fn name_of(key: &str) -> String {
    key.split('=').next().unwrap_or(key).to_ascii_lowercase()
}

/// Whether the value of a key is a program or a command line.
fn names_a_program(name: &str) -> bool {
    let last = name.rsplit('.').next().unwrap_or(name);
    name.contains('.') && (name.starts_with("alias.") || PROGRAMS.contains(&last))
}

/// Whether Git runs what a key holds, or reads settings from there: for a key
/// that is written into settings (`git config`), where it stays.
pub(super) fn is_a_key_that_runs(key: &str) -> bool {
    let name = name_of(key);
    SECTIONS.iter().any(|section| name.starts_with(section))
        || names_a_program(&name)
        || name.starts_with("url.")
        || matches!(name.as_str(), "core.hookspath" | "sequence.editor")
}

/// A setting for one command, `key=value`.
fn setting(text: &str, raw: &str, found: &mut Carried) {
    let (key, value) = text.split_once('=').unwrap_or((text, ""));
    let name = name_of(key);
    if names_a_program(&name) {
        match value.strip_prefix('!') {
            Some(command) => found.line(command, raw),
            // An alias without the mark is a subcommand with its words.
            None if name.starts_with("alias.") => found.line(&format!("git {value}"), raw),
            None => found.line(value, raw),
        }
        return;
    }
    let is_off = value.is_empty() || value == "/dev/null";
    let is_harmless = HARMLESS.iter().any(|begin| name.starts_with(begin))
        || LOOKS.contains(&name.as_str())
        || (name == "core.hookspath" && is_off);
    found.unread |= !is_harmless;
}

/// The options of `git filter-branch` that take a command.
const FILTERS: [&str; 8] = [
    "--setup",
    "--env-filter",
    "--tree-filter",
    "--index-filter",
    "--parent-filter",
    "--msg-filter",
    "--commit-filter",
    "--tag-name-filter",
];

/// Where the subcommand stands: behind the options of Git itself, which are
/// read on the way.
fn subcommand(words: Words<'_>, found: &mut Carried) -> usize {
    let mut at = 0;
    while let Some(word) = words.texts.get(at) {
        let value = words.texts.get(at + 1).copied();
        match *word {
            "-c" => {
                if let Some(value) = value {
                    setting(value, words.raws[at + 1], found);
                }
                at += 2;
            }
            "-C" | "--git-dir" | "--work-tree" | "--namespace" | "--attr-source" => at += 2,
            // The value stands in a variable.
            "--config-env" => {
                found.unread = true;
                at += 2;
            }
            option if option.starts_with('-') => {
                // The programs of Git come from there.
                found.unread |=
                    option.starts_with("--exec-path=") || option.starts_with("--config-env=");
                at += 1;
            }
            _ => break,
        }
    }
    at
}

/// What a `git` runs that its words hand it.
pub(super) fn carried(words: Words<'_>, found: &mut Carried) {
    let at = subcommand(words, found);
    for (text, raw) in words.texts.iter().zip(words.raws) {
        if let Some(command) = text.strip_prefix("ext::") {
            found.line(command, raw);
        }
    }
    let Some(verb) = words.texts.get(at) else {
        return;
    };
    let behind = words.from(at + 1);
    let mut lines = |letters: &str, with_value: &str, long: &[&str]| {
        for (at, value) in option_values(behind.texts, letters, with_value, long) {
            found.line(value, behind.raws[at]);
        }
    };
    match *verb {
        "clone" => {
            lines("u", "bcjou", &["--upload-pack"]);
            for (at, value) in option_values(behind.texts, "c", "bcjou", &["--config"]) {
                setting(value, behind.raws[at], found);
            }
            // The hooks of the new repository come from there.
            found.unread |= behind
                .texts
                .iter()
                .any(|word| is_option(word, "--template"));
        }
        "init" => {
            found.unread |= behind
                .texts
                .iter()
                .any(|word| is_option(word, "--template"));
        }
        "fetch" | "pull" | "ls-remote" | "fetch-pack" => {
            lines("", "", &["--upload-pack", "--exec"]);
        }
        "push" | "send-pack" | "archive" => lines("", "", &["--receive-pack", "--exec"]),
        "rebase" => lines("x", "CsXx", &["--exec"]),
        "difftool" => lines("x", "tx", &["--extcmd"]),
        "grep" => lines("O", "ABCefmO", &["--open-files-in-pager"]),
        "filter-branch" => lines("", "", &FILTERS),
        "send-email" => lines(
            "",
            "",
            &["--smtp-server", "--sendmail-cmd", "--to-cmd", "--cc-cmd"],
        ),
        "bisect" if behind.texts.first() == Some(&"run") => found.rest(behind.from(1)),
        "submodule" => {
            let Some(each) = behind.texts.iter().position(|word| *word == "foreach") else {
                return;
            };
            let mut command = behind.from(each + 1);
            while command
                .texts
                .first()
                .is_some_and(|word| word.starts_with("--"))
            {
                command = command.from(1);
            }
            found.words_as_a_line(command);
        }
        // They run commands for others, or for every repository.
        "for-each-repo" | "daemon" | "remote-ext" | "cvsserver" | "instaweb" => {
            found.unread = true;
        }
        _ => {}
    }
}

/// The files a `git` writes outside its repository because an option or a
/// word says so.
pub(super) fn writes<'a>(arguments: &[&'a str]) -> Vec<&'a str> {
    let after = |verb: &str| arguments.iter().position(|word| *word == verb);
    let writes = ["archive", "format-patch", "diff", "log", "show"];
    let mut files = Vec::new();
    if let Some(at) = writes.iter().find_map(|verb| after(verb)) {
        let long = ["--output", "--output-directory"];
        let behind = &arguments[at + 1..];
        files.extend(
            option_values(behind, "o", "o", &long)
                .into_iter()
                .map(|(_, value)| value),
        );
    }
    if let Some(at) = after("bundle") {
        if arguments.get(at + 1) == Some(&"create") {
            let named = arguments[at + 2..]
                .iter()
                .find(|word| !word.starts_with('-'));
            files.extend(named.copied());
        }
    }
    files
}

/// The working tree `git worktree remove` deletes.
pub(super) fn removes<'a>(arguments: &[&'a str]) -> Option<&'a str> {
    let at = arguments.iter().position(|word| *word == "worktree")?;
    let behind = &arguments[at + 1..];
    if behind.first() != Some(&"remove") {
        return None;
    }
    behind[1..]
        .iter()
        .copied()
        .find(|word| !word.starts_with('-'))
}
