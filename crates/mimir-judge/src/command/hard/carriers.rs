//! A command line another program is handed: in an option, a setting, a
//! variable or as the rest of its words (`docs/SPEC.md`, "Automodus eines
//! Panes", the fixed list; finding M1 of the review of `cee393bc`).
//!
//! `ssh -o ProxyCommand='…'`, `git -c core.sshCommand='…'`, `PAGER='…' git
//! log`, `systemd-inhibit …`: what runs stands on the line, and the readings
//! of the judge pass it over as an argument. Here it is found and handed back
//! to be judged as the line it is ([`super::programs::Look::carried`]). What
//! names something that does not stand there (a file of options, a variable)
//! is unread, and unread asks.
//!
//! No list of programs is whole. So every program that is not known to take
//! words as data is looked at once more: a long option whose name says that
//! it takes a command is read as one, and an `rm -…`, a `sudo …` or a `sh -c
//! …` among its words is asked about, whatever the program does with it
//! ([`runs_in_its_words`]).
//!
//! `env`, `xargs`, `find -exec`, `timeout` and their like are followed by
//! [`super::super::program::walk`], which every reading of the judge shares.
//! This is for auto mode alone: the scripts of a host hold the same tables as
//! `walk`, and nothing here is in them.

use super::super::recalled::is_filled_in;
use super::super::{base_name, is_assignment, is_short_cluster, SHELLS, WRAPPERS};
use super::ssh::is_ssh;
use super::variables::{handed, Handed};
use super::{git, ssh};

/// The words behind a program: their values, and as they were written.
#[derive(Debug, Clone, Copy)]
pub(super) struct Words<'a> {
    pub(super) texts: &'a [&'a str],
    pub(super) raws: &'a [&'a str],
}

impl<'a> Words<'a> {
    pub(super) fn from(self, at: usize) -> Self {
        let at = at.min(self.texts.len());
        Self {
            texts: &self.texts[at..],
            raws: &self.raws[at..],
        }
    }

    pub(super) fn to(self, end: usize) -> Self {
        let end = end.min(self.texts.len());
        Self {
            texts: &self.texts[..end],
            raws: &self.raws[..end],
        }
    }
}

/// A command line that was found.
#[derive(Debug)]
pub(super) struct Line {
    pub(super) text: String,
    /// It runs where the command stands that carries it.
    pub(super) stands_here: bool,
}

/// What one command carries.
#[derive(Debug, Default)]
pub(super) struct Carried {
    pub(super) lines: Vec<Line>,
    /// Something it runs does not stand on the line.
    pub(super) unread: bool,
}

impl Carried {
    /// A command line in a word. `raw`: the word as it was written; where
    /// the shell fills something in, the line is not the one that is read.
    pub(super) fn line(&mut self, text: &str, raw: &str) {
        self.unread |= is_filled_in(raw);
        if !text.trim().is_empty() {
            self.lines.push(Line {
                text: text.to_owned(),
                stands_here: false,
            });
        }
    }

    /// These words are a command of their own, run where this one stands.
    pub(super) fn rest(&mut self, words: Words<'_>) {
        if !words.raws.is_empty() {
            self.lines.push(Line {
                text: words.raws.join(" "),
                stands_here: true,
            });
        }
    }

    /// These words are put together and read by a shell once more.
    pub(super) fn words_as_a_line(&mut self, words: Words<'_>) {
        self.line(&words.texts.join(" "), &words.raws.join(" "));
    }

    /// A variable set for the command (`NAME=value` in front of it).
    pub(super) fn assigned(&mut self, text: &str, raw: &str) {
        let Some((name, value)) = text.split_once('=') else {
            return;
        };
        let name = name.trim_end_matches('+');
        match handed(name, value) {
            Handed::Nothing => self.unread |= holds_a_command(value),
            Handed::Line(line) => self.line(line, raw),
            Handed::Unread => self.unread = true,
        }
    }
}

/// Whether a word is this long option, also by a beginning of it, as getopt
/// takes it, and with a value behind `=`.
pub(super) fn is_option(word: &str, name: &str) -> bool {
    let given = word.split('=').next().unwrap_or(word);
    given.len() >= 4 && given.starts_with("--") && name.starts_with(given)
}

/// The values of these options, each with the place of the word it stands
/// in: `letters` are short ones, `long` long ones. `with_value`: every short
/// option of the program that takes a value.
pub(super) fn option_values<'a>(
    texts: &[&'a str],
    letters: &str,
    with_value: &str,
    long: &[&str],
) -> Vec<(usize, &'a str)> {
    let mut values = Vec::new();
    let mut at = 0;
    while let Some(word) = texts.get(at).copied() {
        let own = at;
        at += 1;
        if word == "--" {
            break;
        }
        if word.starts_with("--") {
            if !long.iter().any(|name| is_option(word, name)) {
                continue;
            }
            if let Some((_, value)) = word.split_once('=') {
                values.push((own, value));
            } else if let Some(value) = texts.get(at) {
                values.push((at, *value));
                at += 1;
            }
            continue;
        }
        if !is_short_cluster(word) {
            continue;
        }
        for (offset, letter) in word.char_indices().skip(1) {
            let is_wanted = letters.contains(letter);
            if !is_wanted && !with_value.contains(letter) {
                continue;
            }
            let glued = &word[offset + letter.len_utf8()..];
            let value = if glued.is_empty() {
                at += 1;
                texts.get(at - 1).map(|value| (at - 1, *value))
            } else {
                Some((own, glued))
            };
            if is_wanted {
                values.extend(value);
            }
            break;
        }
    }
    values
}

/// Programs whose words are text and never run.
const WORDS_ARE_TEXT: [&str; 29] = [
    "echo", "printf", "grep", "egrep", "fgrep", "zgrep", "rg", "ag", "ack", "man", "which", "type",
    "whereis", "whatis", "apropos", "command", "builtin", "test", "[", "[[", "for", "case",
    "select", "export", "declare", "typeset", "local", "alias", "read",
];

/// Programs with a subcommand called like a program (`docker rm -f x`), or
/// whose words are a message: an `rm` among their words is their own.
const OWN_VERBS: [&str; 24] = [
    "git",
    "docker",
    "podman",
    "nerdctl",
    "docker-compose",
    "kubectl",
    "npm",
    "pnpm",
    "yarn",
    "apt",
    "apt-get",
    "pip",
    "pip3",
    "brew",
    "gh",
    "glab",
    "hg",
    "jj",
    "svn",
    "aws",
    "gcloud",
    "helm",
    "find",
    "eval",
];

/// Programs whose first word that is no option is the program they run.
const RUN_THE_REST: [&str; 34] = [
    "systemd-inhibit",
    "systemd-cat",
    "valgrind",
    "heaptrack",
    "rlwrap",
    "numactl",
    "cpulimit",
    "cgexec",
    "trickle",
    "bwrap",
    "proot",
    "entr",
    "watchexec",
    "catchsegv",
    "choom",
    "dotenv",
    "cross-env",
    "npx",
    "bunx",
    "pnpx",
    "uvx",
    "pipx",
    "ccache",
    "sccache",
    "distcc",
    "doppler",
    "start-stop-daemon",
    "daemonize",
    "tini",
    "dumb-init",
    "caffeinate",
    "memusage",
    "gtimeout",
    "gnice",
];

/// The same behind a subcommand: the program, the subcommands, and how many
/// words of their own stand in front of what they run.
const RUN_BEHIND_A_VERB: [(&str, &[&str], usize); 16] = [
    ("perf", &["stat", "record", "trace"], 0),
    ("uv", &["run", "x"], 0),
    ("poetry", &["run"], 0),
    ("pipenv", &["run"], 0),
    ("pdm", &["run"], 0),
    ("hatch", &["run"], 0),
    ("rye", &["run"], 0),
    ("bundle", &["exec"], 0),
    ("npm", &["exec", "x"], 0),
    ("pnpm", &["exec", "dlx"], 0),
    ("yarn", &["exec", "dlx"], 0),
    ("nix", &["run", "develop", "shell"], 0),
    ("conda", &["run"], 0),
    ("direnv", &["exec"], 1),
    ("rustup", &["run"], 1),
    ("mise", &["exec", "x"], 1),
];

/// Programs of which every word that is no option is a command line.
const EVERY_WORD_IS_A_LINE: [&str; 3] = ["hyperfine", "concurrently", "nodemon"];

/// Options that take a command line: the programs, the letters of the short
/// ones, every short one with a value, the long ones.
type Taking = (
    &'static [&'static str],
    &'static str,
    &'static str,
    &'static [&'static str],
);
const OPTIONS: [Taking; 9] = [
    (&["rsync"], "e", "eTfMB@", &["--rsh", "--rsync-path"]),
    (&["mosh"], "", "p", &["--ssh", "--client"]),
    (
        &["tar", "bsdtar", "gtar"],
        "IF",
        super::written::TAR_VALUES,
        &[
            "--use-compress-program",
            "--rsh-command",
            "--info-script",
            "--new-volume-script",
        ],
    ),
    (&["split"], "", "abClnt", &["--filter"]),
    (&["sort"], "", "kStTo", &["--compress-program"]),
    (&["rg"], "", "efgtTmABCjMrdE", &["--pre", "--hostname-bin"]),
    (&["man"], "PH", "CREmMSeLpP", &["--pager", "--html"]),
    (&["fzf"], "", "defmnq", &["--preview", "--bind"]),
    (&["nix-shell"], "", "Ap", &["--run"]),
];

/// Options that name a file with options or commands in it: what it says
/// nobody read. As [`OPTIONS`].
const FILES_OF_OPTIONS: [Taking; 4] = [
    (&["curl"], "K", "AbcCdDeEFhHKmoPQrtTuUwxXyYz", &["--config"]),
    (&["wget"], "", "aAeiBDIlOoPQRtTUwX", &["--config"]),
    (
        &["nc", "ncat", "netcat"],
        "ec",
        "cegimpqswx",
        &["--exec", "--sh-exec"],
    ),
    (
        &["cc", "gcc", "g++", "c++", "clang", "clang++"],
        "B",
        "BoILDUxlWfm",
        &[],
    ),
];

/// Programs with a language of their own in which this runs a command.
const MARKS: [(&[&str], &[&str]); 6] = [
    (
        &["vim", "vi", "nvim", "view", "ex", "gvim"],
        &["+!", "+:!", "!"],
    ),
    (&["less", "more"], &["+!"]),
    (&["sqlite3"], &[".shell", ".system"]),
    (&["psql", "mysql", "mariadb"], &["\\!"]),
    (&["gdb", "lldb"], &["shell ", "!", "python", "pipe "]),
    (&["socat"], &["exec:", "system:"]),
];

/// Whether the name of a long option says that it takes a command. (`--no-…`
/// takes none.)
fn sounds_like_a_command(option: &str) -> bool {
    let name = option
        .split('=')
        .next()
        .unwrap_or(option)
        .to_ascii_lowercase();
    if name.starts_with("--no-") {
        return false;
    }
    if !name.starts_with("--") {
        // Go and the compilers write their long options with one dash.
        return matches!(name.as_str(), "-exec" | "-toolexec" | "-wrapper");
    }
    [
        "exec", "command", "cmd", "pager", "editor", "askpass", "rsh", "runner", "wrapper",
        "linker", "shell", "hook",
    ]
    .iter()
    .any(|part| name.contains(part))
}

/// The values of the options that sound like it.
fn by_the_sound(words: Words<'_>, found: &mut Carried) {
    for (at, word) in words.texts.iter().enumerate() {
        if *word == "--" {
            return;
        }
        if !word.starts_with('-') || !sounds_like_a_command(word) {
            continue;
        }
        // `gcc -wrapper rm,-rf,x`
        let plain = |value: &str| match *word {
            "-wrapper" => value.replace(',', " "),
            _ => value.to_owned(),
        };
        if let Some((_, value)) = word.split_once('=') {
            found.line(value, words.raws[at]);
        } else if let Some(value) = words.texts.get(at + 1) {
            if !value.starts_with('-') {
                found.line(&plain(value), words.raws[at + 1]);
            }
        }
    }
}

/// Where the program can stand among the words of one that runs another:
/// the first word that is no option, and every word in front of it that may
/// be the value of one.
fn starts(words: Words<'_>, mut own: usize, found: &mut Carried) -> Vec<usize> {
    let mut places = Vec::new();
    let mut behind_option = false;
    for (at, word) in words.texts.iter().enumerate() {
        if word.starts_with('-') {
            behind_option = true;
            continue;
        }
        if is_assignment(word) {
            found.assigned(word, words.raws[at]);
            continue;
        }
        let may_be_a_value = std::mem::take(&mut behind_option)
            || word.starts_with(|first: char| first.is_ascii_digit());
        if may_be_a_value {
            places.push(at);
            continue;
        }
        if own > 0 {
            own -= 1;
            continue;
        }
        places.push(at);
        break;
    }
    places
}

/// Whether these words begin a command that is asked about whoever runs it.
fn begins_a_command(words: &[&str]) -> bool {
    let Some((program, behind)) = words.split_first() else {
        return false;
    };
    let next = behind.first().copied();
    let is_option = |word: &str| word.len() > 1 && word.starts_with('-');
    match base_name(program) {
        "rm" => next.is_some_and(|word| {
            (is_short_cluster(word) && word.contains(['r', 'R', 'f', 'd', 'i', 'v']))
                || word.starts_with("--r")
                || word.starts_with("--f")
        }),
        "sudo" | "doas" | "pkexec" | "shred" => next.is_some(),
        "shutdown" | "reboot" | "poweroff" | "halt" => true,
        "kill" | "pkill" | "killall" => next.is_some_and(is_option),
        "dd" => behind.iter().any(|word| word.starts_with("of=")),
        name if name.starts_with("mkfs") => next.is_some(),
        name if SHELLS.contains(&name) => {
            next.is_some_and(|word| is_short_cluster(word) && word.contains('c'))
        }
        _ => false,
    }
}

/// Whether a text of several words begins such a command, at its beginning
/// or behind an operator.
fn holds_a_command(text: &str) -> bool {
    let words: Vec<&str> = text.split_whitespace().collect();
    (0..words.len()).any(|at| {
        let begins = at == 0
            || matches!(words[at - 1], "&&" | "||" | ";" | "|" | "&")
            || words[at - 1].ends_with(';');
        begins && begins_a_command(&words[at..])
    })
}

/// Whether a program nobody knows is handed a command that is asked about,
/// as words of its own or in one of them.
fn runs_in_its_words(texts: &[&str]) -> bool {
    (0..texts.len()).any(|at| {
        if texts[at].contains(char::is_whitespace) {
            holds_a_command(texts[at])
        } else {
            begins_a_command(&texts[at..])
        }
    })
}

/// `cargo`: settings for one command, and the lines `cargo watch` runs.
fn of_cargo(words: Words<'_>, found: &mut Carried) {
    for (_, value) in option_values(words.texts, "", "FjpZ", &["--config"]) {
        let value = value.to_ascii_lowercase();
        let runs = [
            "runner",
            "linker",
            "wrapper",
            "rustc",
            "rustdoc",
            "alias",
            "credential",
            "include",
        ];
        // Without a `=` it is a file.
        found.unread |= !value.contains('=') || runs.iter().any(|part| value.contains(part));
    }
    if words.texts.first() == Some(&"watch") {
        every_word(words.from(1), found);
    }
}

fn every_word(words: Words<'_>, found: &mut Carried) {
    for (text, raw) in words.texts.iter().zip(words.raws) {
        let line = match text.strip_prefix('-') {
            Some(option) => option.split_once('=').map(|(_, value)| value),
            None => Some(*text),
        };
        if let Some(line) = line {
            found.line(line, raw);
        }
    }
}

/// `tar` and `make` and the others with a form of their own.
fn by_its_own_form(program: &str, words: Words<'_>, found: &mut Carried) {
    let has = |fits: &dyn Fn(&str) -> bool| words.texts.iter().any(|word| fits(word));
    match program {
        "git" => git::carried(words, found),
        "scp" | "sftp" => ssh::carried(program, words, found),
        "sshfs" => ssh::mounting(words, found),
        // The letters of the first word without a dash: `tar cIf zstd x y`.
        "tar" | "bsdtar" | "gtar" => {
            let first = words.texts.first().copied().unwrap_or_default();
            found.unread |= !first.starts_with('-') && first.contains(['I', 'F']);
        }
        "make" | "gmake" | "remake" => {
            for (text, raw) in words.texts.iter().zip(words.raws) {
                if is_assignment(text) {
                    found.assigned(text, raw);
                }
            }
            found.unread |= has(&|word| is_option(word, "--eval") || word.starts_with("-E"));
        }
        "cargo" => of_cargo(words, found),
        "rustc" => found.unread |= has(&|word| word.contains("linker=")),
        // It runs `rm` and others by itself.
        "cmake" => found.unread |= has(&|word| word == "-E"),
        "zip" => found.unread |= has(&|word| word.starts_with("-TT")),
        "wget" => {
            // A line of its settings; the usual one only leaves a file out.
            for (_, value) in option_values(words.texts, "e", "aAeiBDIlOoPQRtTUwX", &["--execute"])
            {
                found.unread |= !value.trim_start().starts_with("robots");
            }
        }
        "gcc" | "g++" | "cc" | "c++" | "clang" | "clang++" => {
            found.unread |= has(&|word| word.starts_with("-fplugin") || word.starts_with("-specs"));
        }
        "run-parts" => found.unread = true,
        _ => {}
    }
}

/// Every command line this program is handed.
pub(super) fn carried(program: &str, words: Words<'_>) -> Carried {
    let mut found = Carried::default();
    if is_ssh(program) {
        ssh::carried(program, words, &mut found);
        return found;
    }
    by_its_own_form(program, words, &mut found);
    for (programs, letters, with_value, long) in &OPTIONS {
        if programs.contains(&program) {
            for (at, value) in option_values(words.texts, letters, with_value, long) {
                found.line(value, words.raws[at]);
            }
        }
    }
    for (programs, letters, with_value, long) in &FILES_OF_OPTIONS {
        if programs.contains(&program) {
            found.unread |= !option_values(words.texts, letters, with_value, long).is_empty();
        }
    }
    for (programs, marks) in &MARKS {
        let is_marked = |word: &&str| {
            let word = word.to_ascii_lowercase();
            marks.iter().any(|mark| word.contains(mark))
        };
        found.unread |= programs.contains(&program) && words.texts.iter().any(is_marked);
    }
    if EVERY_WORD_IS_A_LINE.contains(&program) {
        every_word(words, &mut found);
    }
    if RUN_THE_REST.contains(&program) {
        for at in starts(words, 0, &mut found) {
            found.rest(words.from(at));
        }
    }
    for (name, verbs, own) in &RUN_BEHIND_A_VERB {
        let verb = words.texts.iter().position(|word| verbs.contains(word));
        if let Some(verb) = verb.filter(|_| *name == program) {
            let behind = words.from(verb + 1);
            for at in starts(behind, *own, &mut found) {
                found.rest(behind.from(at));
            }
        }
    }
    if WORDS_ARE_TEXT.contains(&program) {
        return found;
    }
    by_the_sound(words, &mut found);
    // What a wrapper runs is followed word by word already.
    if !OWN_VERBS.contains(&program) && !WRAPPERS.contains(&program) {
        found.unread |= runs_in_its_words(words.texts);
    }
    found
}
