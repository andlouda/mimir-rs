//! The files the checking hook itself stands in
//! ([`super::Pattern::HookFiles`]; finding R18 of the seventh review,
//! findings J5, J6, J7 and J11 of the review of 24 December 2026;
//! `docs/SPEC.md`, "Hooks prüfen (PreToolUse)", "Die Dateien des Hooks").
//!
//! The hook is an entry in a settings file of Claude Code, and on this
//! machine a program beside Mimir. The agent it checks is the same user
//! and may write both: an entry taken out, `disableAllHooks` in a settings
//! file of the project, or another program in the place of `mimir-hook`,
//! and nothing is checked any more.
//!
//! So a call that can change one of these files is asked about, every
//! time: the file tools that write, and a command that names the file and
//! does not merely read it.
//!
//! - **Which files.** A settings file in a directory `.claude`; the
//!   program `mimir-hook` where it is installed (a directory `bin`, or the
//!   very path the hook that judges runs from, [`Place::hook`]; a glob
//!   only where it names part of the name or the directory is one that
//!   programs are installed in, so `chmod +x bin/*` in a project is
//!   nothing); and the
//!   two directories themselves, `.claude` and the directory of the
//!   program, for a command that moves, removes, replaces or unpacks
//!   there. Each name as a glob that can stand for it as well
//!   ([`stands_for`]). A path that merely ends in `mimir-hook`
//!   (`crates/mimir-hook`, `target/debug/mimir-hook`) is the source or a
//!   build, and working on it asks nothing.
//! - **Which commands.** One that names such a file and whose program is
//!   not known to leave what it is given as it is ([`is_quiet`]), or that
//!   redirects into one.
//! - **Which readings.** As a shell splits the line, in each of its forms
//!   (escapes decoded, variables left out), cut at backticks, with a
//!   relative word read from where the command runs, and with every word
//!   that holds a command line of its own read once more (`bash -c '…'`,
//!   `eval "…"`, what `ssh` runs), to a depth beyond which it is asked
//!   about. The scripts of the checking hook on a host read it the same
//!   way (`hf`).
//!
//! A net, as everything here. What holds against a program that is
//! replaced is that Mimir compares what the entry names with what was
//! installed (`mimir_core::hook_program`); the one place an agent cannot
//! change is a settings file that belongs to root.

use super::named::{named_of, stands_for};
use super::own_directory::{is_home, written_out};
use super::place::{self, Bases, Place};
use super::reach::plain_components;
use super::{
    base_name, decode_escapes, is_short_cluster, lex, program_start, without_variables, Danger,
    Found, Pattern,
};
use crate::limits::Limit;

/// The directory of Claude Code's settings, in a home and in a project.
const SETTINGS_DIRECTORY: &str = ".claude";
/// The settings files in it that an agent may write and Claude Code reads
/// hooks from (the user's and the project's own, and the project's local
/// one).
const SETTINGS_FILES: [&str; 2] = ["settings.json", "settings.local.json"];
/// The program of the hooks on this machine.
const HOOK_PROGRAM: &str = "mimir-hook";
/// What the directory is called that programs are installed in.
const PROGRAMS: &str = "bin";
/// How many characters of the name of the hook's program a glob must name
/// itself to be taken for it in a directory `bin` of which nothing else
/// is known (`bin/mimir-h*`). A bare `*` there is every file of a
/// project's `bin` (`chmod +x bin/*`, `rm -f bin/*`), and on a host there
/// is no `mimir-hook` at all (finding K10 of the review of the second
/// pass, 24 December 2026).
const PLAIN_OF_PROGRAM: usize = 4;

/// How deep a word that holds a command line of its own is read again.
const MAX_NESTING: usize = Limit::Depth.bound();

/// What stands in the place of a backtick while a line is read: outside of
/// quotes the line breaks around it cut the command there, inside of them
/// it stays in the word and says that a command stands in it.
const SUBSTITUTION: char = '\u{1}';

/// Programs that leave what they are given as it is, with any arguments:
/// a command that begins with one of them changes no file it names. (What
/// it redirects its output into is read apart from its words.)
const READERS: [&str; 52] = [
    "cat",
    "head",
    "tail",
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
    "sha1sum",
    "sha512sum",
    "md5sum",
    "b3sum",
    "cksum",
    "readlink",
    "realpath",
    "test",
    "[",
    "[[",
    "cd",
    "pushd",
    "du",
    "strings",
    "tac",
    "xxd",
    "od",
    "hexdump",
    "base64",
    "cut",
    "uniq",
    "comm",
    "column",
    "basename",
    "dirname",
    "echo",
    "printf",
    "mkdir",
    "which",
    "type",
    "export",
    "true",
    ":",
    "pwd",
];

/// Programs that read unless an option names a file to write
/// (`less -o log`, `tree -o out`, `sort -o out`).
const READERS_BUT_FOR_OUTPUT: [&str; 4] = ["less", "more", "tree", "sort"];

/// The subcommands of `git` that leave the files of the working tree as
/// they are.
const GIT_READERS: [&str; 20] = [
    "status",
    "diff",
    "log",
    "show",
    "blame",
    "annotate",
    "add",
    "commit",
    "ls-files",
    "ls-tree",
    "grep",
    "rev-parse",
    "cat-file",
    "check-ignore",
    "describe",
    "shortlog",
    "diff-tree",
    "diff-files",
    "diff-index",
    "count-objects",
];
/// The options of `git` in front of its subcommand that take a value as
/// the next word.
const GIT_VALUE_OPTIONS: [&str; 7] = [
    "-C",
    "-c",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "--super-prefix",
    "--config-env",
];

/// Programs in front of another one that change nothing about what that
/// one does to a file.
const PLAIN_WRAPPERS: [&str; 9] = [
    "sudo", "doas", "command", "builtin", "exec", "env", "nice", "time", "nohup",
];

/// Programs that move, remove, replace or unpack what they are given, or
/// change who may do what with it: given one of the two directories, they
/// are asked about.
const CHANGERS: [&str; 22] = [
    "mv", "rm", "rmdir", "cp", "ln", "install", "rsync", "tar", "bsdtar", "unzip", "cpio", "7z",
    "chmod", "chown", "chgrp", "shred", "unlink", "rename", "truncate", "setfacl", "chattr", "dd",
];
/// Those of them that put a file of one name in another place: given the
/// bare name of the hook's program, they are asked about (`cd /tmp/x && cp
/// mimir-hook ~/.local/bin/`).
const MOVERS: [&str; 5] = ["cp", "mv", "ln", "install", "rsync"];

/// What a word names of the files of the hook.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Names {
    Nothing,
    /// The directory `.claude`, or the one the hook's program lies in.
    Directory,
    /// A settings file, or the program.
    File,
}

/// What one word without braces names. `hook` is the path the hook's
/// program runs from, where whoever judges knows it.
fn written_names(word: &str, hook: Option<&[&str]>) -> Names {
    let components = plain_components(word);
    let Some((last, above)) = components.split_last() else {
        return Names::Nothing;
    };
    let below = |name: &str| above.last().is_some_and(|parent| stands_for(parent, name));
    if below(SETTINGS_DIRECTORY) && SETTINGS_FILES.iter().any(|file| stands_for(last, file)) {
        return Names::File;
    }
    // The program where it is installed, not any path of that name: the
    // source and a build of it are worked on all day. A glob is taken for
    // it where it names enough of the name itself, or in a directory a
    // user's or the system's programs are installed in, where any glob
    // that can stand for it does.
    if below(PROGRAMS) {
        let named = named_of(last, HOOK_PROGRAM);
        if named.is_some_and(|named| named >= PLAIN_OF_PROGRAM || is_installed_programs(above)) {
            return Names::File;
        }
    }
    if let Some((program, directory)) = hook.and_then(|hook| hook.split_last()) {
        if hook == Some(&components[..]) {
            return Names::File;
        }
        // A glob in the very directory the hook runs from.
        if !directory.is_empty() && directory == above && stands_for(last, program) {
            return Names::File;
        }
        if !directory.is_empty() && *directory == components[..] {
            return Names::Directory;
        }
    }
    if stands_for(last, SETTINGS_DIRECTORY) {
        return Names::Directory;
    }
    // `~/.local/bin`, where a user's own programs are installed.
    let programs = stands_for(last, PROGRAMS)
        && below(".local")
        && is_home(&components, components.len().checked_sub(3));
    if programs {
        Names::Directory
    } else {
        Names::Nothing
    }
}

/// Whether these parts are a directory `bin` that programs are installed
/// in, for a user or for the system: `~/.local/bin`, `/usr/local/bin`,
/// `/usr/bin`, `/bin`.
fn is_installed_programs(directory: &[&str]) -> bool {
    match directory {
        ["", "bin"] | ["", "usr", "bin"] | ["", "usr", "local", "bin"] => true,
        [.., local, _] => {
            stands_for(local, ".local") && is_home(directory, directory.len().checked_sub(3))
        }
        _ => false,
    }
}

/// What a word names: as it stands, behind its `=`, and with braces
/// written out.
fn names(word: &str, hook: Option<&[&str]>) -> Names {
    [word, word.rsplit('=').next().unwrap_or(word)]
        .into_iter()
        .filter_map(written_out)
        .flatten()
        .map(|written| written_names(&written, hook))
        .max()
        .unwrap_or(Names::Nothing)
}

/// Whether a path names a file of the hook (a settings file or the
/// program), for a file tool that writes. `hook` is the path the hook's
/// program runs from, if that is known.
pub(super) fn names_hook_file(path: &str, hook: Option<&str>) -> bool {
    let hook = hook.map(plain_components);
    names(path, hook.as_deref()) == Names::File
}

/// The words of a command from its program on, behind assignments,
/// keywords and wrappers that change nothing about what it does
/// (`sudo cat`, `FOO=1 command cat`).
fn from_program(mut words: &[String]) -> &[String] {
    loop {
        let Some(start) = program_start(words) else {
            return &[];
        };
        words = &words[start..];
        match words {
            [wrapper, next, ..]
                if PLAIN_WRAPPERS.contains(&base_name(wrapper)) && !next.starts_with('-') =>
            {
                words = &words[1..];
            }
            _ => return words,
        }
    }
}

/// Whether the program of these words leaves the files it is given as they
/// are: one of [`READERS`], or a program that reads with these arguments
/// (`sed` without `-i`, `sort` without `-o`, a reading subcommand of
/// `git`, `find` without an action, `python3 -m json.tool` with one file).
fn is_quiet(words: &[String]) -> bool {
    let Some((program, arguments)) = from_program(words).split_first() else {
        return false;
    };
    let program = base_name(program);
    let short = |letters: &[char]| {
        arguments
            .iter()
            .any(|word| is_short_cluster(word) && word[1..].contains(letters))
    };
    let long = |start: &str| arguments.iter().any(|word| word.starts_with(start));
    let plain = || arguments.iter().filter(|word| !word.starts_with('-'));
    match program {
        "sed" | "gsed" => !short(&['i']) && !long("--in-place"),
        "git" => {
            let mut index = 0;
            while let Some(option) = arguments.get(index).filter(|word| word.starts_with('-')) {
                index += 1 + usize::from(GIT_VALUE_OPTIONS.contains(&option.as_str()));
            }
            arguments
                .get(index)
                .is_some_and(|subcommand| GIT_READERS.contains(&subcommand.as_str()))
                && !long("--output")
        }
        "find" => !arguments.iter().any(|word| {
            matches!(
                word.as_str(),
                "-delete" | "-exec" | "-execdir" | "-ok" | "-okdir" | "-fls"
            ) || word.starts_with("-fprint")
        }),
        "fd" | "fdfind" => !short(&['x', 'X']) && !long("--exec"),
        // `python3 -m json.tool in` prints; with a second file it writes
        // that one.
        "python" | "python3" => {
            arguments
                .windows(2)
                .any(|pair| pair[0] == "-m" && pair[1] == "json.tool")
                && plain().count() <= 2
        }
        _ if READERS_BUT_FOR_OUTPUT.contains(&program) => {
            !short(&['o', 'O']) && !long("--output") && !long("--log-file")
        }
        _ => READERS.contains(&program),
    }
}

/// Whether some word of a command is one of these programs. Every word is
/// tried: behind a wrapper the program is not the first one.
fn has_program(words: &[String], programs: &[&str]) -> bool {
    words.iter().any(|word| programs.contains(&base_name(word)))
}

/// Whether one command can change a file of the hook, by what its words
/// and the targets of its redirections name (`named`, `targets`: each as
/// it stands, or as it reads from a directory the command runs in): it
/// redirects its output into one; it names one among its words and its program is not
/// known to only read ([`is_quiet`]); it names one of the two directories
/// and moves, removes, replaces or unpacks ([`CHANGERS`]); or it puts a
/// file called like the hook's program somewhere ([`MOVERS`]). What the
/// program is, is read from the words as they stand, and the program
/// itself is not a file the command changes: running the hook asks
/// nothing.
fn changes_hook_file(
    words: &[String],
    named: impl Iterator<Item = Names>,
    mut targets: impl Iterator<Item = Names>,
) -> bool {
    if targets.any(|target| target == Names::File) {
        return true;
    }
    let program_at = words.len() - from_program(words).len();
    let [directory, file] = named.enumerate().filter(|(at, _)| *at != program_at).fold(
        [false; 2],
        |[directory, file], (_, named)| {
            [
                directory || named == Names::Directory,
                file || named == Names::File,
            ]
        },
    );
    let quiet = is_quiet(words);
    // `find` and `fd` with an action change what they find.
    let acts_on_a_tree = !quiet && matches!(program_of(words), Some("find" | "fd" | "fdfind"));
    (file && !quiet)
        || (directory && (has_program(words, &CHANGERS) || acts_on_a_tree))
        || (has_program(words, &MOVERS) && words.iter().any(|word| word == HOOK_PROGRAM))
}

/// The program of a command by its name, behind what stands in front of
/// it ([`from_program`]).
fn program_of(words: &[String]) -> Option<&str> {
    from_program(words)
        .first()
        .map(|program| base_name(program.as_str()))
}

/// Whether a word holds a command line of its own: a blank or what cuts
/// commands. Such a word is read once more where its program may run it,
/// and names no path by itself (`ssh host 'cat ~/.claude/settings.json'`
/// ends in the name of the file and changes nothing).
fn holds_a_line(word: &str) -> bool {
    word.contains([' ', '\t', '\n', ';', '|', '&'])
}

/// What a word names as it reads from a directory, if it is a relative
/// path; as it stands otherwise.
fn names_from(word: &str, base: &str, hook: Option<&[&str]>) -> Names {
    match place::relative_of(word) {
        Some(relative) => names(&format!("{base}/{relative}"), hook),
        None => names(word, hook),
    }
}

/// Whether a line can change a file of the hook, as a shell splits it,
/// with every word that holds a command line of its own read once more.
/// Beyond [`MAX_NESTING`] the rest was not read, which the judgment says
/// (`found.too_deep`).
fn line_changes(
    text: &str,
    directory: Option<&str>,
    hook: Option<&[&str]>,
    depth: usize,
    found: &mut Found,
) -> bool {
    if depth > MAX_NESTING {
        found.too_deep = true;
        return false;
    }
    // A backtick ends one command and begins another: the word around it
    // would hide the name behind it (``echo `sed -i … settings.json` ``).
    let cut = text.replace('`', &format!("\n{SUBSTITUTION}\n"));
    let mut bases = Bases::of(directory);
    for segment in &lex(&cut).segments {
        // Only what a command writes into: `jq . < settings.json` reads.
        let (words, targets) = (&segment.words, &segment.outputs);
        let named = |word: &String| {
            if holds_a_line(word) {
                Names::Nothing
            } else {
                names(word, hook)
            }
        };
        let as_it_stands = changes_hook_file(
            words,
            words.iter().map(named),
            targets.iter().map(|word| names(word, hook)),
        );
        // From every directory the command can run in (`cd ~/.claude &&
        // sed -i … settings.json`).
        let from_a_directory = bases.each().any(|(base, _)| {
            changes_hook_file(
                words,
                words.iter().map(|word| {
                    if holds_a_line(word) {
                        Names::Nothing
                    } else {
                        names_from(word, base, hook)
                    }
                }),
                targets.iter().map(|word| names_from(word, base, hook)),
            )
        });
        if as_it_stands || from_a_directory {
            return true;
        }
        for word in segment.words.iter().chain(&segment.targets) {
            bases.read(word);
        }
        bases.end_of_command();
        // A word that holds a blank is a command line for whoever runs it
        // (`bash -c '…'`, `eval "…"`, what `ssh` runs on the host). Behind
        // a program that only reads it is its text (a filter of `jq`, a
        // message of `git commit`), unless a substitution stands in it,
        // which the shell runs whatever the program.
        let quiet = is_quiet(&segment.words);
        for word in &segment.words {
            let runs = !quiet || word.contains("$(") || word.contains(SUBSTITUTION);
            if holds_a_line(word) && runs && line_changes(word, directory, hook, depth + 1, found) {
                return true;
            }
        }
    }
    false
}

/// Judges a command for the files of the hook ([`Pattern::HookFiles`]), in
/// each of its forms: as it stands, with escapes decoded (`$'…'`, which a
/// shell reads as the letters) and without its variables (finding J6 of
/// the review of 24 December 2026: only the line as it stood was read, and
/// the scripts read every form).
pub(super) fn judge_readings(command: &str, place: &Place, found: &mut Found) {
    let directory = place
        .directory
        .map(|directory| place::at_home(directory, place.homes));
    let hook = place.hook.map(|hook| place::at_home(hook, place.homes));
    let hook = hook.as_deref().map(plain_components);
    let command = place::with_pwd_as_variable(&place::at_home(command, place.homes));
    let decoded = decode_escapes(&command);
    let bare = without_variables(&command);
    let both = without_variables(&decoded);
    let mut forms = vec![command.as_str()];
    for form in [decoded.as_str(), bare.as_str(), both.as_str()] {
        if !forms.contains(&form) {
            forms.push(form);
        }
    }
    for form in forms {
        if line_changes(form, directory.as_deref(), hook.as_deref(), 0, found) {
            found.dangers.push(Danger::Pattern(Pattern::HookFiles));
            return;
        }
    }
}
