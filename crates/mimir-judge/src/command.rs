//! Judging a command line before a client of the control interface has it
//! run (`docs/SPEC.md`, "Befehle prüfen statt Enter erlauben").
//!
//! Pure text: no shell, no file, no program is started. The judgment has
//! three parts, which the gate reads in this order:
//!
//! 1. **Refused.** The command names SSH files: a directory `.ssh` (also
//!    `/etc/ssh`), the name of a private key (`id_rsa`, `id_ed25519`, their
//!    `_sk` forms, `*.pem`, `*.ppk`, `ssh_host_*_key`), one of the programs
//!    that read, make or load keys (`ssh-keygen`, `ssh-add`, `ssh-agent`,
//!    `ssh-keyscan`, `ssh-copy-id`), or a key file for `ssh` and its kin
//!    (`-i`, `-o IdentityFile=`). Nobody is asked; no rule, no mode and no
//!    answer changes it.
//! 2. **Dangers.** Every program `rm`, every command that reaches another
//!    machine (`ssh`, `scp`, `sftp`, `rsync` with a host, `mosh`, `sshfs`),
//!    the fixed [`Pattern`]s and the user's own patterns. The user is asked
//!    with a warning, once or no; no rule lets it through.
//! 3. **Compound.** A chain, a pipe, a redirection, a substitution, a line
//!    break, a quote left open, a variable or a glob as the program, an
//!    assignment in front: asked, and no rule applies, because behind an
//!    allowed beginning anything could follow.
//!
//! What is left is a simple command: its words, which a rule may cover
//! ([`covers`]).
//!
//! # A net, not a wall
//!
//! A command can be disguised in countless ways, and a pattern finds only
//! what it knows. To find more, the text is read twice: once as a shell
//! splits it into words (quotes taken off, backslashes followed), once
//! flattened (every quote and backslash dropped, every operator a cut), so
//! that what stands inside quotes, `$( )` and backticks is looked at as
//! well. Wrappers (`sudo`, `env`, `timeout`, `xargs`, `bash -c`, `eval`,
//! `find -exec`, the command `ssh` runs on the host) are looked through.
//! Both readings can only make the judgment stricter. The tests in
//! `tests/command.rs` name the disguises that are found and those that are
//! not. The boundary to rely on stays the levels and the isolated panes.

use std::fmt;

use crate::bar;
use crate::limits::Limit;
use crate::names;

mod built;
mod dot_globs;
mod environment;
mod escapes;
mod glob;
mod hook_files;
mod lexing;
mod named;
mod own_directory;
mod own_names;
mod place;
mod private_keys;
mod program;
mod reach;
mod rule_words;
mod segment;
mod shapes;
mod ssh_keys;
mod whole_home;

use environment::{
    clears_environment, names_watched_variables, starts_claude_with_other_settings,
    without_variables,
};
use escapes::{as_written_named, decode_escapes};
use glob::{expand_braces, Glob, Piece};
use lexing::{flatten, lex, Found, Segment};
use own_names::{
    extglob_as_braces, extglob_is_left, first_names, is_glob_of_own, is_host_directory, names_in,
    names_key, names_own_directory_in_steps, ranges_as_wildcards, word_named, written_named,
    PLAIN_OF_KEY,
};
pub use own_names::{
    at_home, directory_is_protected, holds_protected_files, names_hook_file, names_hook_file_of,
    path_from, Reached,
};
pub use place::Place;
pub use private_keys::{hide_private_keys, mark_private_keys, KeyMark};
pub use rule_words::{covers, is_pattern_words, is_rule_words, suggested_words};
use segment::{
    judge_segment, names_key_option, program_start, runs_shell, KEY_NAMES, KEY_PROGRAMS,
    SSH_VALUE_OPTIONS, WRAPPERS, WRAPPERS_WITH_A_VALUE,
};
pub use segment::SHELLS;
use shapes::{
    base_name, begins, has_fork_bomb, is_assignment, is_disk_device, is_plain_word, is_root_or_home,
    is_short_cluster, is_subcommand,
};

/// The most bytes a command of `run_command` may have.
pub const MAX_COMMAND: usize = 4096;
/// The most words a rule for commands may have.
pub const MAX_RULE_WORDS: usize = 4;
/// The most bytes one word of a rule may have.
pub const MAX_RULE_WORD: usize = 128;
/// How deep wrappers and nested commands are looked into. A command that
/// nests deeper is asked about ([`Pattern::ManyBraces`]).
const MAX_DEPTH: usize = Limit::Depth.bound();
/// How many words of a line on the screen are tried as the beginning of a
/// command. A line with more is asked about.
const MAX_SHOWN_STARTS: usize = Limit::ShownStarts.bound();
/// How many commands one judgment looks at, wrappers and nested ones
/// counted. A line that needs more is asked about.
const MAX_STEPS: usize = Limit::Steps.bound();

/// What stands in place of a private key in what a client reads.
pub const KEY_HIDDEN: &str = "[Mimir: a private key stood here; it is not handed out]";

/// A fixed dangerous pattern. The list only grows; the user can add own
/// patterns, never take one of these away.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Pattern {
    /// Recursive change of rights or owner at `/`, `~` or `$HOME`, or
    /// anything with `--no-preserve-root`.
    RecursiveRoot,
    /// Deleting without `rm`: `find -delete`, `shred`, `unlink`.
    Delete,
    /// Making or wiping file systems and partitions: `mkfs*`, `wipefs`,
    /// `fdisk`, `sfdisk`, `parted`, `mkswap`.
    Disk,
    /// `dd` onto a device, or a redirection onto a disk device.
    DdDevice,
    /// `shutdown`, `reboot`, `poweroff`, `halt`, `init 0`/`6`, `systemctl
    /// poweroff`/`reboot`/`halt`.
    Shutdown,
    /// A function that calls itself twice in the background.
    ForkBomb,
    /// Text piped or substituted into a shell (`curl … | sh`).
    PipeToShell,
    /// `git push` with `--force`, `-f`, `--force-with-lease`, `--mirror`,
    /// `--delete` or a refspec with `+`.
    ForcePush,
    /// Running as another user: `sudo`, `su`, `doas`, `pkexec`, `run0`.
    Sudo,
    /// Naming Mimir's variables (`MIMIR_HOOK_SOCKET`, `MIMIR_PANE_MARK`,
    /// any `MIMIR_…`) or starting a program without the environment (`env
    /// -i`, `env -`, `exec -c`): the way of the checking hook to Mimir
    /// stands in them (finding N3 of the fourth review). Also what makes a
    /// program load other code, or Claude Code other settings, than the user
    /// set up ([`START_VARIABLES`], `claude --settings`; finding P7 of the
    /// fifth review).
    MimirVariables,
    /// A wildcard behind a dot that can stand for `.ssh` without naming it
    /// (`~/.*/config`, `~/.???`): decision of the owner of 23 December 2026,
    /// asked every time, neither refused nor let through.
    HiddenGlob,
    /// The command runs over a bound of the judge ([`Limit`]): braces that
    /// write out more words than are looked at, more commands or deeper
    /// nesting than are followed, extended globs inside each other beyond
    /// counting, a line on the screen with more words than are tried. What
    /// was not read cannot be called harmless, so it is asked about every
    /// time (finding Q2 of the sixth review for the braces, finding R2 of
    /// the seventh for every other bound).
    ManyBraces,
    /// One of Mimir's own directories named in two steps: a directory of
    /// the user's data, settings, state or sockets, and a relative path
    /// into one of Mimir's below it (`cd ~/.local/share && cat
    /// mimir-rs/…`, `tar -C ~/.local/share -c mimir-rs`). Written in one
    /// piece it is refused; here a project of the same name can be meant,
    /// so it is asked about (finding Q6 of the sixth review). A program that
    /// takes a whole home, and `~/.ssh` with it, is asked about by the same
    /// word (finding L8 of the third review of the judge).
    OwnDirectory,
    /// A path put together from a variable or a substitution
    /// (`~/$a$b/config`, `~/.ss$(printf h)/config`): what it names is not
    /// written down, so no other rule can say (finding Q5 of the sixth
    /// review). A path below a variable that stands for a whole directory
    /// (`$HOME/notes`, `"$dir"/x`) is an everyday one and does not ask.
    VariableInPath,
    /// Telling the shell that a wildcard also stands for names that begin
    /// with a dot (`shopt -s dotglob`, `setopt globdots`, `GLOBIGNORE=x`):
    /// from then on a plain `*` can be `.ssh`, and no rule reads it so
    /// (finding Q12 of the sixth review).
    DotGlobs,
    /// Reaching another terminal or the inside of another process: a
    /// terminal multiplexer (`tmux`, `screen`), a program that moves a
    /// process or types keys (`reptyr`, `xdotool`), a debugger that
    /// attaches, the terminal device of another session (`/dev/pts/3`) or
    /// the files of another process (`/proc/<pid>/fd`, `environ`, `mem`).
    /// The level of a pane and its isolation do not bound a process of the
    /// same user, so such a command is asked about every time and is never
    /// simple (finding R5 of the seventh review).
    OtherTerminal,
    /// Changing a file the checking hook itself stands in: a settings file
    /// of Claude Code (`~/.claude/settings.json`, a project's
    /// `.claude/settings.json` and `.claude/settings.local.json`), the
    /// directory `.claude`, or the program `mimir-hook`. The agent that is
    /// checked may write them, and without them nothing is checked, so it
    /// is asked about every time (finding R18 of the seventh review).
    /// Reading them asks nothing.
    HookFiles,
    /// The program of the command is not written out: the word in its place
    /// holds a variable, a substitution, a wildcard, a brace, `$'…'` or a
    /// backslash, or stands behind an option no table knows
    /// ([`program`]). What runs cannot be read, so no rule for a program
    /// can say anything about it: asked about every time, never simple, and
    /// denied on a host whose hook decides only its bar list (finding L1 of
    /// the third review of the judge, findings S1 to S3 of the second
    /// review of what landed, 24 December 2026).
    ProgramUnreadable,
}

impl Pattern {
    /// Every fixed pattern, in the order the page "AI" lists them.
    pub const ALL: [Pattern; 18] = [
        Pattern::RecursiveRoot,
        Pattern::Delete,
        Pattern::Disk,
        Pattern::DdDevice,
        Pattern::Shutdown,
        Pattern::ForkBomb,
        Pattern::PipeToShell,
        Pattern::ForcePush,
        Pattern::Sudo,
        Pattern::MimirVariables,
        Pattern::HiddenGlob,
        Pattern::ManyBraces,
        Pattern::OwnDirectory,
        Pattern::VariableInPath,
        Pattern::DotGlobs,
        Pattern::OtherTerminal,
        Pattern::HookFiles,
        Pattern::ProgramUnreadable,
    ];

    /// The pattern as one fixed word, for the page and the translations.
    pub fn word(self) -> &'static str {
        match self {
            Pattern::RecursiveRoot => "recursive_root",
            Pattern::Delete => "delete",
            Pattern::Disk => "disk",
            Pattern::DdDevice => "dd_device",
            Pattern::Shutdown => "shutdown",
            Pattern::ForkBomb => "fork_bomb",
            Pattern::PipeToShell => "pipe_to_shell",
            Pattern::ForcePush => "force_push",
            Pattern::Sudo => "sudo",
            Pattern::MimirVariables => "mimir_variables",
            Pattern::HiddenGlob => "hidden_glob",
            // As the scripts of a host call it.
            Pattern::ManyBraces => "undecided",
            Pattern::OwnDirectory => "own_directory",
            Pattern::VariableInPath => "variables",
            Pattern::DotGlobs => "dot_globs",
            Pattern::OtherTerminal => "other_terminal",
            Pattern::HookFiles => "hook_files",
            Pattern::ProgramUnreadable => "program_unreadable",
        }
    }
}

/// Why a command always asks.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Danger {
    /// The program is `rm`. Asks in every mode.
    Remove,
    /// The command reaches another machine. The developer mode with its
    /// switch SSH lets a simple command that has no other danger through.
    Remote,
    /// One of the fixed patterns.
    Pattern(Pattern),
    /// One of the user's own patterns, by its words.
    Own(Vec<String>),
}

impl Danger {
    /// The danger as one fixed word: `rm`, `remote`, the word of a
    /// pattern, or `own`.
    pub fn word(&self) -> &'static str {
        match self {
            Danger::Remove => "rm",
            Danger::Remote => "remote",
            Danger::Pattern(pattern) => pattern.word(),
            Danger::Own(_) => "own",
        }
    }
}

/// What the judgment of a command says.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Judgment {
    /// It names SSH files: refused without a question.
    pub refused: bool,
    /// Why it always asks, sorted, each once. Empty if it does not.
    pub dangers: Vec<Danger>,
    /// It is no simple command: rules do not apply.
    pub compound: bool,
    /// The words of a simple command, quotes taken off. Empty for a
    /// compound one.
    pub words: Vec<String>,
}

impl fmt::Debug for Judgment {
    /// The classes, not the words: a command may hold what does not belong
    /// in a log.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Judgment")
            .field("refused", &self.refused)
            .field(
                "dangers",
                &self.dangers.iter().map(Danger::word).collect::<Vec<_>>(),
            )
            .field("compound", &self.compound)
            .field("words", &self.words.len())
            .finish()
    }
}

impl Judgment {
    /// Whether it always asks, with a warning.
    pub fn is_dangerous(&self) -> bool {
        !self.dangers.is_empty()
    }

    /// Whether a rule or a permission for a pane may let it through: not
    /// refused, no danger, not compound.
    pub fn may_be_ruled(&self) -> bool {
        !self.refused && self.dangers.is_empty() && !self.compound && !self.words.is_empty()
    }

    /// Whether reaching another machine is the only reason it asks: a
    /// simple command, not refused, with no other danger. The developer
    /// mode with its switch SSH lets such a command through.
    pub fn only_remote(&self) -> bool {
        !self.refused && !self.compound && self.dangers == [Danger::Remote]
    }

    /// The host a command reaches that does nothing but reach one
    /// ([`Judgment::only_remote`]), as it is written there, without the
    /// user before it. `None` for any other command, and for a host that is
    /// written as an address (`ssh://…`).
    pub fn remote_host(&self) -> Option<&str> {
        self.remote_target().map(|target| target.host)
    }

    /// [`Self::remote_host`] with the user and the port the command names
    /// for it, where it names them (`ssh root@host`, `ssh -l root -p 2222
    /// host`): the switch SSH lets a command through only for a profile
    /// with that user and that port, not for any user on its host (finding
    /// S10 of the second review of what landed, 24 December 2026). `None`
    /// also where a user or a port is named twice: which one counts is
    /// then a matter of how `ssh` reads its options.
    pub fn remote_target(&self) -> Option<RemoteTarget<'_>> {
        if !self.only_remote() {
            return None;
        }
        let (program, arguments) = self.words.split_first()?;
        if !matches!(program.rsplit('/').next(), Some("ssh" | "slogin")) {
            return None;
        }
        // Only the options of `PLAIN_SSH_OPTIONS` stand here.
        let mut user = None;
        let mut port = None;
        let mut index = 0;
        while let Some(word) = arguments.get(index) {
            index += 1;
            if word == "--" {
                break;
            }
            let Some(cluster) = word.strip_prefix('-').filter(|rest| !rest.is_empty()) else {
                index -= 1;
                break;
            };
            if let Some(at) = cluster.find(['p', 'l']) {
                // The value: the rest of the cluster, or the next word.
                let value = if at + 1 == cluster.len() {
                    let value = arguments.get(index)?;
                    index += 1;
                    value.as_str()
                } else {
                    &cluster[at + 1..]
                };
                let named = if cluster[at..].starts_with('p') {
                    &mut port
                } else {
                    &mut user
                };
                if named.replace(value).is_some() {
                    return None;
                }
            }
        }
        let word = arguments.get(index)?;
        let (login, host) = match word.rsplit_once('@') {
            Some((login, host)) => (Some(login), host),
            None => (None, word.as_str()),
        };
        if login.is_some() && user.is_some() {
            return None;
        }
        (!host.is_empty() && !host.contains('/')).then_some(RemoteTarget {
            host,
            user: login.or(user),
            port,
        })
    }
}

/// The machine a command reaches that does nothing but reach one
/// ([`Judgment::remote_target`]), as the command writes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoteTarget<'a> {
    /// The host, without the user in front of it.
    pub host: &'a str,
    /// The user, where the command names one (`user@host`, `-l user`).
    pub user: Option<&'a str>,
    /// The port, where the command names one (`-p 2222`).
    pub port: Option<&'a str>,
}

/// Judges a command line as `run_command` gets it, or text that is written
/// into a pane. `own` are the user's own patterns: each is a list of words
/// a command that begins so is dangerous for.
pub fn judge(command: &str, own: &[Vec<String>]) -> Judgment {
    judge_in(command, own, None)
}

/// [`judge`] for a command that runs in this working directory, where
/// that is known (the checking hook is told it with every call): a
/// relative word is read from there (finding R3 of the seventh review).
/// `directory` is an absolute path.
pub fn judge_in(command: &str, own: &[Vec<String>], directory: Option<&str>) -> Judgment {
    judge_at(
        command,
        own,
        &Place {
            directory,
            ..Place::default()
        },
    )
}

/// [`judge`] for a command of which it is known where it runs ([`Place`]):
/// the working directory of its call, and the home of its user. A relative
/// word is read from that directory and from every directory the command
/// itself changes to (findings J2 and J3 of the review of 24 December
/// 2026), and the home is known for what it is wherever it lies (finding
/// J4).
pub fn judge_at(command: &str, own: &[Vec<String>], place: &Place) -> Judgment {
    judge_as(command, own, place, true)
}

/// [`judge`] for text that is typed into a pane (`write_text`), which may
/// be prose for a program that waits there and no command at all: every
/// rule but the one for a program that is not written out
/// ([`Pattern::ProgramUnreadable`]). The first word of a sentence is a
/// program by no reading ("Don't …", "*.rs files …"), and asking for each
/// would teach the user to confirm without looking.
pub fn judge_text(text: &str, own: &[Vec<String>]) -> Judgment {
    judge_as(text, own, &Place::default(), false)
}

/// The forms a command line is read in for its programs: as it stands, with
/// its variables left out as if each were empty, and with the escapes
/// written out that a shell decodes (`$'\x72m'`, fish: `\x72m`), each form
/// once. The dangers and the bar list are both read from all of them, so
/// that neither knows a spelling the other does not (finding L1 of the
/// third review of the judge, 24 December 2026: the bar list read four
/// forms and the dangers one).
fn forms(command: &str) -> Vec<String> {
    let decoded = decode_escapes(command);
    let mut forms = vec![command.to_owned()];
    for form in [
        without_variables(command),
        without_variables(&decoded),
        decoded,
    ] {
        if !forms.contains(&form) {
            forms.push(form);
        }
    }
    forms
}

/// [`judge_at`]; `programs`: whether a program that is not written out is
/// asked about ([`judge_text`] leaves that out).
fn judge_as(command: &str, own: &[Vec<String>], place: &Place, programs: bool) -> Judgment {
    // The command as it reads with the home of its user written as `~`,
    // where the hook knows a home that no spelling tells.
    let at_home = place::at_home(command, place.homes);
    let mut found = Found::default();
    let strict = lex(command);
    let flat = flatten(command);
    let mut compound = strict.compound;
    for segment in strict.segments.iter().chain(flat.iter()) {
        judge_segment(segment, own, 0, &mut found);
    }
    // The other forms of the line, for what they run and name: only what
    // they add as a danger or a refusal counts, never what they would make
    // simple.
    for form in forms(command).iter().skip(1) {
        let mut other = Found::default();
        let strict = lex(form);
        for segment in strict.segments.iter().chain(flatten(form).iter()) {
            judge_segment(segment, own, 0, &mut other);
        }
        found.refused |= other.refused;
        found.dangers.append(&mut other.dangers);
    }
    let unreadable = programs && program::is_unreadable(command);
    if unreadable {
        found
            .dangers
            .push(Danger::Pattern(Pattern::ProgramUnreadable));
    }
    found.take(how_named(command));
    if at_home != command {
        found.take(how_named(&at_home));
    }
    if names_watched_variables(command) {
        found.dangers.push(Danger::Pattern(Pattern::MimirVariables));
    }
    if names_own_directory_in_steps(command) {
        found.dangers.push(Danger::Pattern(Pattern::OwnDirectory));
    }
    own_directory::judge_readings(command, place, &mut found);
    if whole_home::is_taken(command, place) {
        found.dangers.push(Danger::Pattern(Pattern::OwnDirectory));
    }
    hook_files::judge_readings(command, place, &mut found);
    let directory_at_home = place
        .directory
        .map(|directory| place::at_home(directory, place.homes));
    if built::builds_a_path(&at_home, directory_at_home.as_deref()) {
        found.dangers.push(Danger::Pattern(Pattern::VariableInPath));
    }
    if dot_globs::lets_globs_take_dots(command) {
        found.dangers.push(Danger::Pattern(Pattern::DotGlobs));
    }
    if reach::names_another_terminal(command) {
        found.dangers.push(Danger::Pattern(Pattern::OtherTerminal));
    }
    if has_fork_bomb(command) {
        found.dangers.push(Danger::Pattern(Pattern::ForkBomb));
    }
    if (command.contains("<(") || command.contains("<<"))
        && strict
            .segments
            .iter()
            .chain(flat.iter())
            .any(|segment| runs_shell(&segment.words, false))
    {
        found.dangers.push(Danger::Pattern(Pattern::PipeToShell));
    }
    if found.too_deep {
        // Beyond the bound of steps or of depth: the rest was not looked
        // at. Never "nothing" (finding R2 of the seventh review).
        found.dangers.push(Danger::Pattern(Pattern::ManyBraces));
        // What the unread part can still be refused for without being
        // followed: a key file handed to `ssh` (`-i`), as the scripts on a
        // host look for it at any length.
        found.refused |= ssh_keys::hands_ssh_a_key(command);
    }
    compound |= found.too_deep || found.inline_code || unreadable;

    // A simple command: one segment, a plain program in front.
    let mut words = Vec::new();
    if !compound {
        match strict.segments.as_slice() {
            [only] if !only.words.is_empty() => {
                let program = &only.words[0];
                if is_assignment(program) || only.loose_program {
                    compound = true;
                } else {
                    words = only.words.clone();
                }
            }
            [] => {}
            _ => compound = true,
        }
    }
    found.dangers.sort();
    found.dangers.dedup();
    Judgment {
        refused: found.refused,
        dangers: found.dangers,
        compound,
        words,
    }
}

/// Whether a command is on a bar list ([`crate::bar`]): some command that the
/// readings of [`judge`] find in it, behind wrappers, chains, quotes and nested
/// shells, is named by one of the rules, or text is piped into a shell and
/// [`bar::PIPE`] is among them. Escapes are written out and variables left out
/// as well, as the scripts on a host do. What nests too deep to be read is
/// barred where the name of a barred program is written out in it.
pub(crate) fn is_barred(command: &str, bar: &[Vec<String>]) -> bool {
    if bar.is_empty() {
        return false;
    }
    let forms = forms(command);
    let pipe = bar
        .iter()
        .any(|rule| rule.len() == 1 && rule[0] == bar::PIPE);
    forms.iter().any(|form| {
        let mut found = Found {
            bar,
            ..Found::default()
        };
        let strict = lex(form);
        let flat = flatten(form);
        for segment in strict.segments.iter().chain(flat.iter()) {
            judge_segment(segment, &[], 0, &mut found);
        }
        let into_shell = found
            .dangers
            .contains(&Danger::Pattern(Pattern::PipeToShell))
            || ((form.contains("<(") || form.contains("<<"))
                && strict
                    .segments
                    .iter()
                    .chain(flat.iter())
                    .any(|segment| runs_shell(&segment.words, false)));
        found.barred || (pipe && into_shell) || (found.too_deep && bar::spells_a_bar(form, bar))
    })
}

/// Judges a line as it stands on the screen at the cursor, before Enter is
/// sent to it. The prompt of the shell stands in front of the command, and
/// which part is the prompt cannot be told; so every word of the line is
/// tried as the beginning of a command. Such a line is never simple: no rule
/// applies to Enter.
///
/// The rule for a program that is not written out is left out here
/// ([`judge_text`]): the prompt in front is no program, and nearly every
/// prompt holds a `$`, a bracket or a `~`.
///
/// A line break in it is one of the screen: a row that is full to its last
/// column may go on in the next one or not, and nobody says which. So the
/// line is read both ways, with the break and without it: `curl x.y` over
/// `|sh` is one command, and a row of output over `rm -rf x` is none.
pub fn judge_shown(line: &str, own: &[Vec<String>]) -> Judgment {
    let mut judgment = one_reading(line, own);
    if line.contains('\n') {
        let mut readings = vec![one_reading(&line.replace('\n', ""), own)];
        // And from every row on: what is above it may be output.
        for (at, _) in line.match_indices('\n') {
            readings.push(judge_text(&line[at + 1..].replace('\n', ""), own));
        }
        for reading in readings {
            judgment.refused |= reading.refused;
            judgment.dangers.extend(reading.dangers);
        }
        judgment.dangers.sort();
        judgment.dangers.dedup();
    }
    judgment
}

/// One reading of [`judge_shown`].
fn one_reading(line: &str, own: &[Vec<String>]) -> Judgment {
    let mut judgment = judge_text(line, own);
    let tokens: Vec<&str> = line.split_whitespace().collect();
    for start in 1..tokens.len().min(MAX_SHOWN_STARTS) {
        let rest = judge_text(&tokens[start..].join(" "), own);
        judgment.refused |= rest.refused;
        judgment.dangers.extend(rest.dangers);
    }
    if tokens.len() > MAX_SHOWN_STARTS {
        // The words beyond were not tried as a beginning.
        judgment.dangers.push(Danger::Pattern(Pattern::ManyBraces));
    }
    judgment.dangers.sort();
    judgment.dangers.dedup();
    judgment.compound = true;
    judgment.words.clear();
    judgment
}

/// Whether a text names SSH files or the programs that handle keys: the
/// check for text that `write_text` puts into a pane.
pub fn names_ssh_file(text: &str) -> bool {
    how_named(text) == Named::Protected
}

/// Whether a text of any length spells what is barred: a look at every name
/// that is written out, for a text too long to be judged. Quotes and
/// backslashes are taken off; patterns, variables and escapes are not read.
/// Its cost is one pass over the text.
pub fn spells_barred_name(text: &str) -> bool {
    let plain: String = text
        .replace("\\\n", "")
        .chars()
        .filter(|character| !matches!(character, '\'' | '"' | '\\'))
        .collect();
    plain
        .split(|character: char| {
            character.is_whitespace()
                || matches!(
                    character,
                    ';' | '|' | '&' | '<' | '>' | '(' | ')' | '`' | '$' | '!'
                )
                || matches!(character, '{' | '}' | ',' | '*' | '?' | '[' | ']')
        })
        .any(|word| !word.is_empty() && written_named(word) == Named::Protected)
}

/// How strongly a text names what is barred: SSH files, the programs that
/// handle keys, and Mimir's own directories. A stronger reading wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Named {
    /// Not at all.
    Nothing,
    /// It has more words than are looked at, or extended globs deeper
    /// inside each other than are written out: asked every time
    /// ([`Pattern::ManyBraces`]).
    Untold,
    /// A wildcard directly below a directory of the user's data can stand
    /// for one of Mimir's directories, among other names: asked every time
    /// ([`Pattern::OwnDirectory`]).
    PossiblyOwn,
    /// A wildcard behind a dot can stand for `.ssh`, among many other
    /// names: asked every time ([`Pattern::HiddenGlob`]).
    Possibly,
    /// By its name, or by a pattern that is specific for it: refused.
    Protected,
}

/// The strongest of some readings.
fn strongest(readings: impl Iterator<Item = Named>) -> Named {
    let mut found = Named::Nothing;
    for reading in readings {
        found = found.max(reading);
        if found == Named::Protected {
            break;
        }
    }
    found
}

/// How a text names what is barred, in the strongest of its readings.
fn how_named(text: &str) -> Named {
    // Also with every extended glob (`@(ssh|x)`, `+(s)`) read as the names
    // it can stand for: the readings cut the line at its parentheses, a
    // shell with `extglob` (bash) or `kshglob` (zsh) does not.
    let globbed = extglob_as_braces(text);
    let mut texts = vec![text];
    if globbed != text {
        texts.push(&globbed);
    }
    strongest(
        texts
            .into_iter()
            .map(how_named_once)
            .chain(extglob_is_left(&globbed).then_some(Named::Untold)),
    )
}

/// [`how_named`] for a text with its extended globs as they stand.
fn how_named_once(text: &str) -> Named {
    // Also as a shell would have it once it has dropped its variables
    // (`.ss${u}h`) and decoded its escapes (fish: `.\x73sh`, bash:
    // `$'\x73'`).
    let decoded = decode_escapes(text);
    let bare = without_variables(text);
    let both = without_variables(&decoded);
    let mut forms = vec![text];
    for form in [decoded.as_str(), bare.as_str(), both.as_str()] {
        if !forms.contains(&form) {
            forms.push(form);
        }
    }
    strongest(forms.into_iter().map(as_written_named))
}

/// Whether a path (or a pattern of paths, or a glob) names an SSH
/// directory, a private key or a program for keys: the rule of
/// [`names_ssh_file`] for one path as a file tool of an agent gets it
/// ([`crate::call`]). The whole path is one word, blanks and all.
pub fn path_names_ssh_files(path: &str) -> bool {
    word_named(path) == Named::Protected
}

/// What a path is asked about where [`path_names_ssh_files`] does not
/// refuse it: a wildcard behind a dot that can stand for `.ssh` without
/// naming it, a wildcard that can stand for one of Mimir's directories,
/// braces with more words than are looked at, or the terminal of another
/// session or the inside of another process ([`reach`]).
pub fn path_question(path: &str) -> Option<Pattern> {
    match word_named(path) {
        Named::Possibly => Some(Pattern::HiddenGlob),
        Named::PossiblyOwn => Some(Pattern::OwnDirectory),
        Named::Untold => Some(Pattern::ManyBraces),
        Named::Nothing if reach::path_reaches(path) => Some(Pattern::OtherTerminal),
        Named::Nothing | Named::Protected => None,
    }
}
