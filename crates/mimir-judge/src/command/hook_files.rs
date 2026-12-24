//! The files the checking hook itself stands in
//! ([`super::Pattern::HookFiles`]; finding R18 of the seventh review;
//! `docs/SPEC.md`, "Hooks prüfen (PreToolUse)", "Die Dateien des Hooks").
//!
//! The hook is an entry in a settings file of Claude Code, and on this
//! machine a program beside Mimir. The agent it checks is the same user
//! and may write both: an entry taken out, `disableAllHooks` in a settings
//! file of the project, or another program in the place of `mimir-hook`,
//! and nothing is checked any more. The judge neither refused nor asked.
//!
//! So a call that can change one of these files is asked about, every
//! time: the file tools that write, and a command that names the file and
//! does not merely read it. A net, as everything here: the one place an
//! agent cannot change is a settings file that belongs to root.

use super::reach::plain_components;
use super::{
    base_name, expand_braces, extglob_as_braces, program_start, ranges_as_wildcards, Glob,
};

/// The directory of Claude Code's settings, in a home and in a project.
const SETTINGS_DIRECTORY: &str = ".claude";
/// The settings files in it that an agent may write and Claude Code reads
/// hooks from (the user's and the project's own, and the project's local
/// one).
const SETTINGS_FILES: [&str; 2] = ["settings.json", "settings.local.json"];
/// The program of the hooks on this machine.
const HOOK_PROGRAM: &str = "mimir-hook";

/// Programs that only read what they are given, and `cd`: a command that
/// begins with one of them changes no file it names. (What it redirects
/// its output into is read apart from its words.)
const READERS: [&str; 30] = [
    "cat",
    "head",
    "tail",
    "less",
    "more",
    "bat",
    "nl",
    "wc",
    "grep",
    "egrep",
    "fgrep",
    "rg",
    "ag",
    "ls",
    "stat",
    "file",
    "diff",
    "cmp",
    "jq",
    "sha256sum",
    "md5sum",
    "readlink",
    "realpath",
    "test",
    "[",
    "cd",
    "pushd",
    "du",
    "tree",
    "strings",
];

/// Whether a part of a path is this name, or a glob that can stand for it.
/// A shell takes a hidden name only for a glob that begins with the dot
/// itself, so `*` is not `.claude`.
fn is_named(name: &str, component: &str) -> bool {
    if component == name {
        return true;
    }
    let hidden = name.starts_with('.') && !component.starts_with('.');
    !hidden && Glob::of(component).is_some_and(|glob| glob.names_of(name).is_some())
}

/// Whether one word without braces names a file of the hook: the directory
/// `.claude` itself (moved away, it takes every entry with it), one of its
/// settings files, or the program `mimir-hook` as a path. Globs count as
/// what they can stand for.
fn written_names(word: &str) -> bool {
    let components = plain_components(word);
    let Some((last, above)) = components.split_last() else {
        return false;
    };
    if is_named(SETTINGS_DIRECTORY, last) {
        return true;
    }
    let in_settings = above
        .last()
        .is_some_and(|directory| is_named(SETTINGS_DIRECTORY, directory));
    if in_settings && SETTINGS_FILES.iter().any(|file| is_named(file, last)) {
        return true;
    }
    // The program by its path, not by its name alone: `cargo build -p
    // mimir-hook` names a package.
    !above.is_empty() && *last == HOOK_PROGRAM
}

/// Whether a word, or the path a file tool is given, names a file of the
/// hook, as it stands, behind its `=`, and with braces written out.
pub(super) fn names_hook_file(word: &str) -> bool {
    [word, word.rsplit('=').next().unwrap_or(word)]
        .into_iter()
        .any(|path| {
            expand_braces(&ranges_as_wildcards(&extglob_as_braces(path)))
                .is_some_and(|written| written.iter().any(|written| written_names(written)))
        })
}

/// Whether one command can change a file of the hook: it redirects into
/// one, or it names one among its words and does not begin with a program
/// that only reads ([`READERS`]). The scripts of the checking hook on a
/// host read it the same way (`hf`).
pub(super) fn changes_hook_file(words: &[String], targets: &[String]) -> bool {
    if targets.iter().any(|target| names_hook_file(target)) {
        return true;
    }
    let reads =
        program_start(words).is_some_and(|start| READERS.contains(&base_name(&words[start])));
    !reads && words.iter().any(|word| names_hook_file(word))
}
