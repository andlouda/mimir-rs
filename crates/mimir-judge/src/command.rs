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
mod fallback;
mod hook_files;
mod named;
mod own_directory;
mod place;
mod program;
mod reach;
mod ssh_keys;
mod whole_home;

pub use place::Place;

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
///
/// The whole of it has a bound ([`Limit::Field`], [`Limit::ShownRows`],
/// [`Limit::ShownWork`]). Beyond it the line is asked about, and a barred name
/// that is written out in it stays refused.
pub fn judge_shown(line: &str, own: &[Vec<String>]) -> Judgment {
    let mut work = ShownWork {
        left: Limit::ShownWork.bound(),
        over: line.len() > Limit::Field.bound(),
    };
    let mut judgment = Judgment::default();
    if !work.over {
        judgment = one_reading(line, own, &mut work);
        if line.contains('\n') {
            let mut readings = vec![one_reading(&line.replace('\n', ""), own, &mut work)];
            // And from every row on: what is above it may be output.
            for (row, (at, _)) in line.match_indices('\n').enumerate() {
                // Nor is another reading put together once the work is used up.
                if work.over || row == Limit::ShownRows.bound() {
                    work.over = true;
                    break;
                }
                readings.extend(work.judge(&line[at + 1..].replace('\n', ""), own));
            }
            for reading in readings {
                judgment.refused |= reading.refused;
                judgment.dangers.extend(reading.dangers);
            }
        }
    }
    if work.over {
        judgment.refused |= too_long_names_barred(line);
        judgment.dangers.push(Danger::Pattern(Pattern::ManyBraces));
    }
    judgment.dangers.sort();
    judgment.dangers.dedup();
    judgment.compound = true;
    judgment.words.clear();
    judgment
}

/// What is left of the work for one line on the screen.
struct ShownWork {
    left: usize,
    /// Something was not read.
    over: bool,
}

impl ShownWork {
    /// Judges one more reading, if there is work left for it.
    fn judge(&mut self, text: &str, own: &[Vec<String>]) -> Option<Judgment> {
        match self.left.checked_sub(text.len()) {
            Some(left) if !self.over => {
                self.left = left;
                Some(judge_text(text, own))
            }
            _ => {
                self.over = true;
                None
            }
        }
    }
}

/// One reading of [`judge_shown`].
fn one_reading(line: &str, own: &[Vec<String>], work: &mut ShownWork) -> Judgment {
    let mut judgment = work.judge(line, own).unwrap_or_default();
    let tokens: Vec<&str> = line.split_whitespace().collect();
    for start in 1..tokens.len().min(MAX_SHOWN_STARTS) {
        let Some(rest) = work.judge(&tokens[start..].join(" "), own) else {
            break;
        };
        judgment.refused |= rest.refused;
        judgment.dangers.extend(rest.dangers);
    }
    if tokens.len() > MAX_SHOWN_STARTS {
        // The words beyond were not tried as a beginning.
        judgment.dangers.push(Danger::Pattern(Pattern::ManyBraces));
    }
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
/// A bracket that ends a variable in front of a path stays out of its way
/// (`${XDG_DATA_HOME}/mimir-rs`). Its cost is one pass over the text.
pub fn spells_barred_name(text: &str) -> bool {
    let plain: String = text
        .replace("\\\n", "")
        .chars()
        .filter(|character| !matches!(character, '\'' | '"' | '\\'))
        .collect();
    plain
        .replace("}/", "/")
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

/// All that is looked for in a text beyond the bound of a field
/// ([`Limit::Field`]): a barred name that is written out, and a key file handed
/// to `ssh`. The scripts of the checking hook on a host look for the same in
/// such a text (`lt` and `sb`), so all three deny it or ask about it alike
/// (finding M4.1 of the review of the fixes of 25 December 2026).
pub fn too_long_names_barred(text: &str) -> bool {
    spells_barred_name(text) || ssh_keys::hands_ssh_a_key(text)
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

/// What every variable of Mimir's starts with (`MIMIR_HOOK_SOCKET`,
/// `MIMIR_PANE_MARK`).
const MIMIR_VARIABLES: &str = "MIMIR";

/// Variables that make a program load code, or Claude Code settings, from
/// where they say: with them an agent started by an agent could run without
/// the checking hook, or with a checker that is another program (finding P7
/// of the fifth review). The hook cleans its environment as well
/// (`mimir_core::guard::CHECK_SHELL`).
const START_VARIABLES: [&str; 10] = [
    "PERLLIB",
    "CLAUDE_CONFIG_DIR",
    "CLAUDE_CODE_SIMPLE",
    "LD_PRELOAD",
    "LD_LIBRARY_PATH",
    "LD_AUDIT",
    "BASH_ENV",
    "ENV",
    // With these bash changes how it reads before its first word:
    // `SHELLOPTS=noexec` runs nothing and ends well.
    "SHELLOPTS",
    "BASHOPTS",
];
/// The same by what they begin with (`PERL5LIB`, `PERL5OPT`, `PYTHONPATH`,
/// `PYTHONHOME`).
const START_VARIABLE_FAMILIES: [&str; 2] = ["PERL5", "PYTHON"];

/// What the variables begin with in which bash hands functions to the
/// programs it starts; a shell that is bash takes them for its own.
const FUNCTION_VARIABLES: &str = "BASH_FUNC_";

/// Whether a command puts a function into the environment of what it
/// starts: `export -f`, `declare -fx`, `typeset -xf`, also in several
/// options. A checking hook that runs in bash would call it in the place of
/// a word of its own (finding Q3 of the sixth review).
fn exports_function(words: &[String]) -> bool {
    words.iter().enumerate().any(|(at, word)| {
        let wanted: &[char] = match word.as_str() {
            "export" => &['f'],
            "declare" | "typeset" => &['f', 'x'],
            _ => return false,
        };
        let options: String = words[at + 1..]
            .iter()
            .take_while(|word| is_short_cluster(word))
            .map(|word| &word[1..])
            .collect();
        wanted.iter().all(|option| options.contains(*option))
    })
}

/// Options with which Claude Code takes other settings than those of the
/// user, or none.
const CLAUDE_SETTINGS_OPTIONS: [&str; 3] = ["--settings", "--setting-sources", "--bare"];

/// Whether a name is one of [`START_VARIABLES`] or of their families.
fn is_start_variable(name: &str) -> bool {
    START_VARIABLES.contains(&name)
        || START_VARIABLE_FAMILIES.iter().any(|family| {
            name.strip_prefix(family).is_some_and(|rest| {
                !rest.is_empty()
                    && rest.bytes().all(|byte| {
                        byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_'
                    })
            })
        })
}

/// Whether a word gives such a variable a value (`PERL5LIB=/tmp/x`,
/// `PYTHONPATH+=x`, `--setenv=LD_PRELOAD=x`).
fn sets_start_variable(word: &str) -> bool {
    word.rsplit_once('=').is_some_and(|(names, _)| {
        names
            .split('=')
            .any(|name| is_start_variable(name.trim_end_matches('+')))
    })
}

/// Whether a text names Mimir's variables or sets one of
/// [`START_VARIABLES`] in any reading: as it stands, with escapes decoded,
/// without other variables (`MIM${x}IR_…`), and in every word as the shell
/// splits it, quotes taken off and braces written out (`MIM""IR_…`,
/// `MIMI{R_HOOK_SOCKET,}`). Reading Mimir's counts too: a command that only
/// shows them is asked about with the rest. The others count where they get
/// a value, or stand as a word of their own (`set -x PERL5LIB …` in fish;
/// `ENV` is too common a word for that). Generous by design; what reaches
/// the names without spelling them (`${!M*}`, a list of all variables) is
/// not found, and the checking hook does not rely on it (`remote_hooks`,
/// finding N3 of the fourth review).
///
/// A function in the environment counts as well, by the variable bash keeps
/// it in (`BASH_FUNC_printf%%`) and by the command that puts it there
/// ([`exports_function`]).
fn names_watched_variables(text: &str) -> bool {
    let decoded = decode_escapes(text);
    let bare = without_variables(text);
    let both = without_variables(&decoded);
    for form in [text, decoded.as_str(), bare.as_str(), both.as_str()] {
        if form.contains(MIMIR_VARIABLES) || form.contains(FUNCTION_VARIABLES) {
            return true;
        }
        let words = |segments: &[Segment]| -> Vec<String> {
            segments
                .iter()
                .flat_map(|segment| segment.words.iter().chain(segment.targets.iter()))
                // One with too many words is asked about in any case.
                .flat_map(|word| expand_braces(word).unwrap_or_else(|| vec![word.clone()]))
                .collect()
        };
        let (segments, flattened) = (lex(form).segments, flatten(form));
        if segments
            .iter()
            .chain(&flattened)
            .any(|segment| exports_function(&segment.words))
        {
            return true;
        }
        let strict = words(&segments);
        let flat = words(&flattened);
        if strict
            .iter()
            .any(|word| word != "ENV" && is_start_variable(word))
            || strict.iter().chain(&flat).any(|word| {
                word.contains(MIMIR_VARIABLES)
                    || word.contains(FUNCTION_VARIABLES)
                    || sets_start_variable(word)
            })
        {
            return true;
        }
    }
    false
}

/// Whether these words start Claude Code with other settings than the
/// user's, in which the checking hook stands: `--settings`,
/// `--setting-sources` or `--bare` behind it, or another `HOME` in front.
fn starts_claude_with_other_settings(words: &[String]) -> bool {
    let Some(claude) = words
        .iter()
        .position(|word| base_name(word).starts_with("claude"))
    else {
        return false;
    };
    words[..claude].iter().any(|word| word.starts_with("HOME="))
        || words[claude + 1..].iter().any(|word| {
            CLAUDE_SETTINGS_OPTIONS.iter().any(|option| {
                word.strip_prefix(option)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('='))
            })
        })
}

/// Whether a program with these arguments starts what it runs without the
/// environment it was given: `env -i`, `env -`, `env --ignore-environment`
/// (also in a cluster, after other options and assignments), `exec -c`.
/// The variables that lead the checking hook to Mimir go with it.
fn clears_environment(program: &str, arguments: &[String]) -> bool {
    match program {
        "env" => {
            let mut index = 0;
            while let Some(word) = arguments.get(index) {
                if word == "-" || word == "--ignore-environment" {
                    return true;
                }
                if is_short_cluster(word) {
                    let cluster = &word[1..];
                    for (position, option) in cluster.char_indices() {
                        if option == 'i' {
                            return true;
                        }
                        // `-u`, `-C` and `-S` take a value, in the word or
                        // as the next one.
                        if matches!(option, 'u' | 'C' | 'S') {
                            if cluster[position + option.len_utf8()..].is_empty() {
                                index += 1;
                            }
                            break;
                        }
                    }
                } else if word.starts_with("--") {
                    // Their values as the next word.
                    index += usize::from(matches!(
                        word.as_str(),
                        "--unset" | "--chdir" | "--split-string"
                    ));
                } else if !is_assignment(word) {
                    // The program env runs: no option of env after it.
                    return false;
                }
                index += 1;
            }
            false
        }
        "exec" => arguments
            .iter()
            .take_while(|word| word.starts_with('-'))
            .any(|word| is_short_cluster(word) && word[1..].contains('c')),
        _ => false,
    }
}

/// A text with every `$name`, `${…}`, `$1`, `$@`, `$*` and `$!` taken out, as
/// if each were empty, and the `$` of `$'…'` and `$"…"` dropped, so that
/// what bash decodes inside `$'…'` stands in plain quotes.
fn without_variables(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        if character != '$' {
            out.push(character);
            continue;
        }
        match chars.peek() {
            Some('{') => {
                for inner in chars.by_ref() {
                    if inner == '}' {
                        break;
                    }
                }
            }
            // A positional or special parameter is one character, and
            // empty in a shell that was started for one command (`$@`,
            // `$*`, `$1`; finding L6 of the third review of the judge, 24
            // December 2026: `$1sh` was read as one name, `$@` not at all).
            Some(first) if first.is_ascii_digit() || matches!(first, '@' | '*' | '!') => {
                chars.next();
            }
            Some(first) if first.is_ascii_alphabetic() || *first == '_' => {
                while chars
                    .peek()
                    .is_some_and(|next| next.is_ascii_alphanumeric() || *next == '_')
                {
                    chars.next();
                }
            }
            Some('\'' | '"') => {}
            _ => out.push('$'),
        }
    }
    out
}

/// A text with the escapes decoded that a shell (fish, or bash inside
/// `$'…'`) reads as one character: `\xHH`, `\uHHHH`, `\UHHHHHHHH` and
/// `\NNN` in octal. Anything else stays as it is.
fn decode_escapes(text: &str) -> String {
    let characters: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < characters.len() {
        let character = characters[index];
        if character != '\\' || index + 1 >= characters.len() {
            out.push(character);
            index += 1;
            continue;
        }
        let (radix, most, skip) = match characters[index + 1] {
            'x' | 'X' => (16, 2, 2),
            'u' => (16, 4, 2),
            'U' => (16, 8, 2),
            '0'..='7' => (8, 3, 1),
            _ => {
                out.push(character);
                index += 1;
                continue;
            }
        };
        let digits: String = characters[index + skip..]
            .iter()
            .take(most)
            .take_while(|digit| digit.is_digit(radix))
            .collect();
        match u32::from_str_radix(&digits, radix)
            .ok()
            .and_then(char::from_u32)
        {
            Some(decoded) if !digits.is_empty() => {
                out.push(decoded);
                index += skip + digits.chars().count();
            }
            _ => {
                out.push(character);
                index += 1;
            }
        }
    }
    out
}

/// [`how_named`] for a text as it stands.
fn as_written_named(text: &str) -> Named {
    // A `]` that is quoted or behind a backslash is a member of its class,
    // not its end: `.s[s\]]h` is `.ssh` (finding L4 of the third review of
    // the judge, 24 December 2026).
    let text = &named::closing_brackets_kept(text);
    let strict = lex(text);
    let flat = flatten(text);
    strongest(
        strict
            .segments
            .iter()
            .chain(flat.iter())
            .flat_map(|segment| segment.words.iter().chain(segment.targets.iter()))
            .map(String::as_str)
            .chain(text.split_whitespace())
            .map(word_named),
    )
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

/// How many words of a simple command the question offers for "commands
/// that begin so": the program, and the next word if it is a plain
/// subcommand (`git status`, `cargo test`), not an option or a path.
pub fn suggested_words(words: &[String]) -> usize {
    match words {
        [] => 0,
        [_] => 1,
        [_, second, ..] if is_subcommand(second) => 2,
        _ => 1,
    }
}

/// Whether these words can be a rule: 1 to [`MAX_RULE_WORDS`] plain words
/// that make a simple command with no danger, nothing refused.
pub fn is_rule_words(words: &[String]) -> bool {
    if words.is_empty() || words.len() > MAX_RULE_WORDS {
        return false;
    }
    if !words.iter().all(|word| is_plain_word(word)) {
        return false;
    }
    let judgment = judge(&words.join(" "), &[]);
    judgment.may_be_ruled() && judgment.words == words
}

/// Whether these words can be one of the user's own dangerous patterns: 1
/// to [`MAX_RULE_WORDS`] plain words.
pub fn is_pattern_words(words: &[String]) -> bool {
    (1..=MAX_RULE_WORDS).contains(&words.len()) && words.iter().all(|word| is_plain_word(word))
}

/// Whether a rule (its words) covers the words of a simple command: the
/// same first words, compared as whole words.
pub fn covers(rule: &[String], words: &[String]) -> bool {
    !rule.is_empty() && words.len() >= rule.len() && words[..rule.len()] == *rule
}

/// Takes every private key out of a text a client is to read: a block from
/// a line `-----BEGIN … PRIVATE KEY-----` (or the first line of a PuTTY key
/// file) to its end line becomes [`KEY_HIDDEN`]. A block without its end
/// line is hidden up to the end of the text; an end line without its
/// beginning hides everything before it, up to the last such end line. A
/// key without either is known by how its body begins
/// ([`mark_private_keys`]). Returns the text and whether anything was hidden.
///
/// This sees only the text it is given. A piece of a pane that lies wholly
/// inside a key shows neither beginning nor end, so whoever cuts a piece
/// out of a pane marks the key lines on the whole text first
/// ([`mark_private_keys`]); this is the second layer.
pub fn hide_private_keys(text: &str) -> (String, bool) {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let marks = mark_private_keys(&lines);
    let mut out = String::with_capacity(text.len());
    let mut hidden = false;
    for (line, mark) in lines.iter().zip(marks) {
        match mark {
            KeyMark::Shown => out.push_str(line),
            KeyMark::First => {
                out.push_str(KEY_HIDDEN);
                out.push('\n');
                hidden = true;
            }
            KeyMark::Inside => {}
        }
    }
    if hidden && !text.ends_with('\n') && out.ends_with('\n') {
        out.pop();
    }
    (out, hidden)
}

/// What a line is with regard to private keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyMark {
    /// No part of a key: it may be shown.
    Shown,
    /// The first line of a hidden block: it stands for the block with
    /// [`KEY_HIDDEN`].
    First,
    /// Another line of a hidden block.
    Inside,
}

/// Marks the lines of a text that belong to a private key, by the rules
/// of [`hide_private_keys`]. Lines are given without or with their line
/// break. A text that starts inside a key (an end line without its
/// beginning) has everything up to the last such end line hidden, as one
/// block that starts at the first line.
///
/// A key without its begin line (cut off above, or taken out with `sed` or
/// `tail`) is known by its own beginning: a line with [`OPENSSH_BODY`]
/// hides itself and the lines of Base64 after it, and a line with
/// [`AGE_KEY`] hides itself.
pub fn mark_private_keys<S: AsRef<str>>(lines: &[S]) -> Vec<KeyMark> {
    let mut marks = mark_key_blocks(lines);
    let mut in_body = false;
    for (index, line) in lines.iter().enumerate() {
        let line = line.as_ref();
        let starts = line.contains(OPENSSH_BODY);
        let part = starts || line.contains(AGE_KEY) || (in_body && is_base64(line));
        in_body = starts || (in_body && part);
        if part && marks[index] == KeyMark::Shown {
            // Lines of one body that follow each other are one block.
            let goes_on = !starts && in_body && index > 0 && marks[index - 1] != KeyMark::Shown;
            marks[index] = if goes_on {
                KeyMark::Inside
            } else {
                KeyMark::First
            };
        }
    }
    marks
}

/// How the body of every private key of OpenSSH begins: `openssh-key-v1` in
/// Base64.
const OPENSSH_BODY: &str = "b3BlbnNzaC1rZXktdjE";
/// How every secret key of `age` begins.
const AGE_KEY: &str = "AGE-SECRET-KEY-1";

/// Whether a line is nothing but Base64, as a further line of the body of a
/// key is.
fn is_base64(line: &str) -> bool {
    let line = line.trim();
    !line.is_empty()
        && line
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='))
}

/// The blocks of [`mark_private_keys`] that have a begin or an end line.
fn mark_key_blocks<S: AsRef<str>>(lines: &[S]) -> Vec<KeyMark> {
    let mut marks = vec![KeyMark::Shown; lines.len()];
    // The last end line whose beginning is not in the text.
    let mut orphan = None;
    let mut open = false;
    for (index, line) in lines.iter().enumerate() {
        let line = line.as_ref();
        if begins_key(line) {
            open = true;
        } else if ends_key(line) {
            if !open {
                orphan = Some(index);
            }
            open = false;
        }
    }
    let mut index = 0;
    if let Some(end) = orphan {
        marks[..=end].fill(KeyMark::Inside);
        marks[0] = KeyMark::First;
        index = end + 1;
    }
    let mut inside = false;
    while index < lines.len() {
        let line = lines[index].as_ref();
        if inside {
            marks[index] = KeyMark::Inside;
            if ends_key(line) {
                inside = false;
            }
        } else if begins_key(line) {
            marks[index] = KeyMark::First;
            // Begin and end on one line: the key is that line.
            inside = !ends_key(line);
        }
        index += 1;
    }
    marks
}

fn begins_key(line: &str) -> bool {
    (line.contains("-----BEGIN ") && line.contains("PRIVATE KEY"))
        || line.trim_start().starts_with("PuTTY-User-Key-File-")
}

fn ends_key(line: &str) -> bool {
    (line.contains("-----END ") && line.contains("PRIVATE KEY"))
        || line.trim_start().starts_with("Private-MAC:")
}

/// What one judgment collects on its way.
#[derive(Default)]
struct Found<'a> {
    refused: bool,
    dangers: Vec<Danger>,
    too_deep: bool,
    /// A program is handed code in its arguments, runs another program
    /// for it, or does more than its name says: never simple.
    inline_code: bool,
    /// How many commands were looked at; beyond [`MAX_STEPS`] the rest is
    /// taken for too deep.
    steps: usize,
    /// The bar list the commands are held against ([`is_barred`]); empty for
    /// every other judgment.
    bar: &'a [Vec<String>],
    barred: bool,
    /// The command that is being looked at comes from the reading that
    /// drops every quote ([`flatten`]): its first word may be a word of
    /// prose (finding J17 of the review of 24 December 2026).
    flat: bool,
}

impl Found<'_> {
    /// Takes what a reading of names came to: refused, or a question.
    fn take(&mut self, named: Named) {
        match named {
            Named::Nothing => {}
            Named::Untold => self.dangers.push(Danger::Pattern(Pattern::ManyBraces)),
            Named::PossiblyOwn => self.dangers.push(Danger::Pattern(Pattern::OwnDirectory)),
            Named::Possibly => self.dangers.push(Danger::Pattern(Pattern::HiddenGlob)),
            Named::Protected => self.refused = true,
        }
    }
}

/// A simple command as it was cut out of a line.
#[derive(Debug, Default, Clone)]
struct Segment {
    words: Vec<String>,
    /// What stands after `>` or `<`.
    targets: Vec<String>,
    /// Those of [`Self::targets`] that stand after `>` (also `>>`, `<>`,
    /// `>|`, `>&`): what the command writes. Only [`lex`] fills it.
    outputs: Vec<String>,
    /// The redirection that is being read began with `>`.
    writes_next: bool,
    /// It reads what a pipe hands it.
    piped: bool,
    /// Its program holds a variable or a glob: what runs cannot be told.
    loose_program: bool,
    /// It comes from the second reading ([`flatten`]), which drops every
    /// quote: where a command begins and what it only reads cannot be told
    /// from it.
    flat: bool,
}

/// What the shell-like reading gives.
#[derive(Debug, Default)]
struct Lexed {
    segments: Vec<Segment>,
    compound: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Quote {
    None,
    Single,
    Double,
}

/// Reads a line the way a shell splits it into words and commands. Every
/// operator, substitution, line break and open quote makes it compound.
fn lex(text: &str) -> Lexed {
    let mut lexed = Lexed::default();
    let mut segment = Segment::default();
    let mut word = String::new();
    let mut has_word = false;
    let mut loose = false;
    let mut to_target = false;
    let mut quote = Quote::None;
    let mut chars = text.chars().peekable();

    // Ends the word that is being read.
    let end_word = |segment: &mut Segment,
                    word: &mut String,
                    has_word: &mut bool,
                    loose: &mut bool,
                    to_target: &mut bool| {
        if *has_word {
            if *to_target {
                if segment.writes_next {
                    segment.outputs.push(word.clone());
                }
                segment.targets.push(std::mem::take(word));
                *to_target = false;
            } else {
                if segment.words.is_empty() && *loose {
                    segment.loose_program = true;
                }
                segment.words.push(std::mem::take(word));
            }
        }
        word.clear();
        *has_word = false;
        *loose = false;
    };

    while let Some(character) = chars.next() {
        match quote {
            Quote::Single => {
                if character == '\'' {
                    quote = Quote::None;
                } else {
                    word.push(character);
                }
            }
            Quote::Double => match character {
                '"' => quote = Quote::None,
                '\\' => match chars.peek() {
                    Some(&next @ ('$' | '`' | '"' | '\\')) => {
                        // A shell may read a backslash another way than
                        // this does (fish decodes `\x72`).
                        lexed.compound = true;
                        word.push(next);
                        chars.next();
                    }
                    Some('\n') => {
                        lexed.compound = true;
                        chars.next();
                    }
                    _ => {
                        lexed.compound = true;
                        word.push('\\');
                    }
                },
                '`' => lexed.compound = true,
                '$' => {
                    // What it stands for is not on the line.
                    lexed.compound = true;
                    loose = true;
                    word.push('$');
                }
                other => {
                    if other.is_control() && other != '\t' {
                        lexed.compound = true;
                    }
                    word.push(other);
                }
            },
            Quote::None => match character {
                ' ' | '\t' => {
                    end_word(
                        &mut segment,
                        &mut word,
                        &mut has_word,
                        &mut loose,
                        &mut to_target,
                    );
                }
                '\\' => {
                    // Shells do not agree on what a backslash makes of the
                    // next characters: never simple.
                    lexed.compound = true;
                    match chars.next() {
                        Some('\n') | None => {}
                        Some(next) => {
                            word.push(next);
                            has_word = true;
                        }
                    }
                }
                '\'' => {
                    quote = Quote::Single;
                    has_word = true;
                }
                '"' => {
                    quote = Quote::Double;
                    has_word = true;
                }
                '$' => {
                    // A variable or a substitution: what runs is not on
                    // the line.
                    lexed.compound = true;
                    loose = true;
                    word.push('$');
                    has_word = true;
                }
                '{' | '}' => {
                    // Braces are written out into words of their own.
                    lexed.compound = true;
                    word.push(character);
                    has_word = true;
                }
                '=' if !has_word => {
                    // zsh reads `=name` as the path of the program `name`.
                    lexed.compound = true;
                    word.push(character);
                    has_word = true;
                }
                '*' | '?' | '[' => {
                    loose = true;
                    word.push(character);
                    has_word = true;
                }
                '!' | '`' => {
                    // History expansion and command substitution.
                    lexed.compound = true;
                    word.push(character);
                    has_word = true;
                }
                '^' if segment.words.is_empty() && !has_word => {
                    // Quick substitution of the last command.
                    lexed.compound = true;
                    word.push(character);
                    has_word = true;
                }
                '>' | '<' => {
                    lexed.compound = true;
                    // The number of a descriptor (`2>`), or a name for one
                    // (`{fd}>`), belongs to the redirection: it is no word
                    // of the command, and never its program (finding L1 of
                    // the third review of the judge, 24 December 2026).
                    if has_word && program::is_descriptor(&word) {
                        word.clear();
                        has_word = false;
                        loose = false;
                    }
                    end_word(
                        &mut segment,
                        &mut word,
                        &mut has_word,
                        &mut loose,
                        &mut to_target,
                    );
                    to_target = true;
                    // `<` reads; `>`, and `<>` with it, writes. `>|` and
                    // `>&` are one operator: what follows is still the
                    // target, not the program of a new command (finding K3
                    // of the review of the second pass, 24 December 2026).
                    segment.writes_next = character == '>';
                    // `<&` is one as well (`<&3`).
                    if (character == '>' && matches!(chars.peek(), Some('|' | '&')))
                        || (character == '<' && chars.peek() == Some(&'&'))
                    {
                        chars.next();
                    }
                }
                ';' | '&' | '|' | '(' | ')' | '\n' | '\r' => {
                    lexed.compound = true;
                    end_word(
                        &mut segment,
                        &mut word,
                        &mut has_word,
                        &mut loose,
                        &mut to_target,
                    );
                    to_target = false;
                    let piped = character == '|' && chars.peek() != Some(&'|');
                    if character == '|' && chars.peek() == Some(&'|') {
                        chars.next();
                    }
                    // A pipe into a subshell is a pipe into its first
                    // command (`curl x | (sh)`; finding L10 of the third
                    // review of the judge, 24 December 2026).
                    let into_group = character == '(' && segment.piped;
                    if !segment.words.is_empty() || !segment.targets.is_empty() {
                        lexed.segments.push(std::mem::take(&mut segment));
                        segment.piped = piped;
                    } else {
                        segment.piped = piped || into_group;
                    }
                }
                other => {
                    if other.is_control() {
                        lexed.compound = true;
                    }
                    word.push(other);
                    has_word = true;
                }
            },
        }
    }
    if quote != Quote::None {
        lexed.compound = true;
    }
    end_word(
        &mut segment,
        &mut word,
        &mut has_word,
        &mut loose,
        &mut to_target,
    );
    if !segment.words.is_empty() || !segment.targets.is_empty() {
        lexed.segments.push(segment);
    }
    lexed
}

/// The second reading: every quote and backslash dropped, every operator,
/// `$`, bracket and line break a cut. What stood inside quotes,
/// substitutions and backticks becomes commands of their own.
fn flatten(text: &str) -> Vec<Segment> {
    let mut segments = Vec::new();
    let mut segment = Segment::default();
    let mut word = String::new();
    let mut to_target = false;
    let push_word = |segment: &mut Segment, word: &mut String, to_target: &mut bool| {
        if !word.is_empty() {
            if *to_target {
                segment.targets.push(std::mem::take(word));
                *to_target = false;
            } else {
                segment.words.push(std::mem::take(word));
            }
        }
    };
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '\'' | '"' | '\\' => {}
            '>' | '<' => {
                // As in `lex`: a descriptor in front belongs to the
                // redirection, and `>&`, `>|` and `<&` are one operator.
                if program::is_descriptor(&word) {
                    word.clear();
                }
                push_word(&mut segment, &mut word, &mut to_target);
                to_target = true;
                if (character == '>' && matches!(chars.peek(), Some('|' | '&')))
                    || (character == '<' && chars.peek() == Some(&'&'))
                {
                    chars.next();
                }
            }
            ';' | '&' | '|' | '(' | ')' | '`' | '$' | '{' | '}' | '!' | '\n' | '\r' => {
                push_word(&mut segment, &mut word, &mut to_target);
                to_target = false;
                let piped = character == '|' && chars.peek() != Some(&'|');
                if character == '|' && chars.peek() == Some(&'|') {
                    chars.next();
                }
                // As in `lex`: a pipe into a subshell or a group.
                let into_group = matches!(character, '(' | '{') && segment.piped;
                if !segment.words.is_empty() || !segment.targets.is_empty() {
                    segments.push(std::mem::take(&mut segment));
                    segment.piped = piped;
                } else {
                    segment.piped = piped || into_group;
                }
            }
            other if other.is_whitespace() => {
                push_word(&mut segment, &mut word, &mut to_target);
            }
            other => word.push(other),
        }
    }
    push_word(&mut segment, &mut word, &mut to_target);
    if !segment.words.is_empty() || !segment.targets.is_empty() {
        segments.push(segment);
    }
    for segment in &mut segments {
        segment.flat = true;
    }
    segments
}

/// Words that stand in front of a command without being its program.
const KEYWORDS: [&str; 12] = [
    "{", "}", "!", "if", "then", "else", "elif", "do", "while", "until", "time", "coproc",
];

/// Programs that run the program named in their arguments.
const WRAPPERS: [&str; 52] = [
    "sudo",
    "doas",
    "pkexec",
    "run0",
    "env",
    "nice",
    "ionice",
    "nohup",
    "timeout",
    "command",
    "builtin",
    "exec",
    "time",
    "xargs",
    "watch",
    "stdbuf",
    "setsid",
    "flock",
    "chroot",
    "strace",
    "ltrace",
    "unbuffer",
    "systemd-run",
    "nsenter",
    "unshare",
    "busybox",
    "noglob",
    "nocorrect",
    "chrt",
    "taskset",
    "setpriv",
    "setarch",
    "script",
    "parallel",
    "fakeroot",
    "runuser",
    "dbus-run-session",
    "xvfb-run",
    "sg",
    // Finding L11 of the third review of the judge (24 December 2026).
    "toybox",
    "sshpass",
    "torsocks",
    "proxychains",
    "proxychains4",
    "tsocks",
    "firejail",
    "prlimit",
    "linux32",
    "linux64",
    "chronic",
    "eatmydata",
    "faketime",
];

/// Shells: they run what they are handed as a command.
pub const SHELLS: [&str; 9] = [
    "sh", "bash", "zsh", "dash", "ksh", "mksh", "ash", "fish", "tcsh",
];

/// Programs that run as another user.
const AS_ANOTHER_USER: [&str; 6] = ["sudo", "su", "doas", "pkexec", "run0", "sg"];

/// The names of private keys. A name that begins with one of these and
/// goes on with `.`, `-` or `_` is one too (`id_rsa.pub`, `id_ed25519_sk`).
const KEY_NAMES: [&str; 4] = ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"];

/// The programs that read, make or load SSH keys.
const KEY_PROGRAMS: [&str; 5] = [
    "ssh-keygen",
    "ssh-add",
    "ssh-agent",
    "ssh-keyscan",
    "ssh-copy-id",
];

/// The options of `ssh` that take a value.
const SSH_VALUE_OPTIONS: &str = "BbcDEeFIiJLlmOoPpQRSWw";
/// The options of `scp` and `sftp` that take a value.
const SCP_VALUE_OPTIONS: &str = "BbcDFiJloPRSsX";

/// Looks at one simple command: its program, through wrappers and nested
/// commands, and every word for SSH files.
fn judge_segment(segment: &Segment, own: &[Vec<String>], depth: usize, found: &mut Found) {
    found.take(strongest(
        segment
            .words
            .iter()
            .chain(segment.targets.iter())
            .map(|word| word_named(word)),
    ));
    if starts_claude_with_other_settings(&segment.words) {
        found.dangers.push(Danger::Pattern(Pattern::MimirVariables));
    }
    for target in &segment.targets {
        if is_disk_device(target) {
            found.dangers.push(Danger::Pattern(Pattern::DdDevice));
        }
    }
    if segment.piped && runs_shell(&segment.words, true) {
        found.dangers.push(Danger::Pattern(Pattern::PipeToShell));
    }
    // For this command and what it wraps; a command nested in it says for
    // itself how it was read.
    let around = std::mem::replace(&mut found.flat, segment.flat);
    judge_words(&segment.words, own, depth, found);
    // Braces are written out into words of their own before a shell looks
    // for the program: `{rm,-rf,x}` is `rm -rf x`.
    if segment.words.iter().any(|word| word.contains('{')) {
        let written: Vec<String> = segment
            .words
            .iter()
            .flat_map(|word| expand_braces(word).unwrap_or_else(|| vec![word.clone()]))
            .collect();
        if written != segment.words {
            judge_words(&written, own, depth, found);
        }
    }
    found.flat = around;
}

/// Wrappers whose first plain word is a value of their own, and the
/// program the next one: `timeout 5s cmd`, `flock file cmd`, `chroot dir
/// cmd`, `sg group cmd`, `setarch arch cmd`.
const WRAPPERS_WITH_A_VALUE: [&str; 5] = ["timeout", "flock", "chroot", "sg", "setarch"];

/// Interpreters that read their program from their input where they are
/// handed none ([`runs_shell`]).
const INTERPRETERS: [&str; 8] = [
    "python", "python3", "perl", "ruby", "node", "nodejs", "php", "lua",
];

/// Whether the program of these words (after keywords, assignments and
/// wrappers) is a shell that reads its commands from its input, or
/// `source`. `piped`: the words stand behind a pipe; then an interpreter
/// that is handed no script and no code counts as well (`curl x |
/// python3`; finding L10 of the third review of the judge, 24 December
/// 2026). A here-document into one is its script written out, and does not.
fn runs_shell(words: &[String], piped: bool) -> bool {
    // The answer is worked out once for every place, from the end: one
    // pass, and no bound to run over (tried word by word behind each
    // wrapper, the work grew without end for wrappers in a row).
    let count = words.len();
    // The words from this place on, taken as a command, run a shell.
    let mut runs = vec![false; count + 1];
    // Where the program of the words from this place on stands
    // ([`program_start`]).
    let mut program = vec![count; count + 1];
    // From this place on: a short cluster that ends in `c`, and the first
    // one that holds a `c`. A shell has its option `-c` where the first
    // such cluster has a word behind it, or any cluster ends in `c`.
    let mut ends_in_c = vec![false; count + 1];
    let mut first_c: Vec<Option<usize>> = vec![None; count + 1];
    for at in (0..count).rev() {
        let word = words[at].as_str();
        let cluster = is_short_cluster(word);
        ends_in_c[at] = ends_in_c[at + 1] || (cluster && word.ends_with('c'));
        first_c[at] = if cluster && word[1..].contains('c') {
            Some(at)
        } else {
            first_c[at + 1]
        };
        // `time` takes `-p` and `--` in front of its command.
        let of_time = matches!(word, "-p" | "--") && at > 0 && words[at - 1] == "time";
        program[at] = if KEYWORDS.contains(&word) || is_assignment(word) || of_time {
            program[at + 1]
        } else {
            at
        };
        let start = program[at];
        runs[at] = start < count && {
            let name = base_name(&words[start]);
            if WRAPPERS.contains(&name) {
                wraps_a_shell(words, start, name, &runs)
            } else {
                let has_c = ends_in_c[start + 1]
                    || first_c[start + 1].is_some_and(|place| place + 1 < count);
                let reads_input = piped
                    && INTERPRETERS.contains(&name)
                    && words[start + 1..].iter().all(|argument| {
                        argument == "-"
                            || (argument.len() > 1
                                && argument.starts_with('-')
                                && !argument.contains(['c', 'e', 'E', 'm', 'n', 'p', 'r']))
                    });
                (SHELLS.contains(&name) && !has_c) || name == "source" || name == "." || reads_input
            }
        };
    }
    runs[0]
}

/// Whether the program a wrapper at this place runs is one that runs a
/// shell (`runs`: the answer for every place behind it). The program is
/// the first word behind the wrapper that is no option and no value: a
/// word right behind an option may be that option's value (`sudo -u root
/// bash`), and so may a number (`timeout 5 bash`, `nice 10 bash`) and the
/// first plain word of [`WRAPPERS_WITH_A_VALUE`]; each of those is tried
/// and passed over. Behind the program its own arguments begin, and a
/// word among them that is the name of a shell is an argument: `git
/// ls-files | xargs grep -l bash` and `… | sudo tee sh` pipe nothing into
/// a shell (finding J18 of the review of 24 December 2026: any later word
/// was tried).
fn wraps_a_shell(words: &[String], wrapper: usize, name: &str, runs: &[bool]) -> bool {
    let mut values = usize::from(WRAPPERS_WITH_A_VALUE.contains(&name));
    let mut behind_option = false;
    for (place, word) in words.iter().enumerate().skip(wrapper + 1) {
        if word.starts_with('-') {
            behind_option = true;
            continue;
        }
        // Assignments in front of a program are read with it.
        if runs[place] {
            return true;
        }
        if is_assignment(word) {
            return false;
        }
        let may_be_a_value = std::mem::take(&mut behind_option)
            || word.starts_with(|first: char| first.is_ascii_digit());
        if may_be_a_value {
            continue;
        }
        if values > 0 {
            values -= 1;
            continue;
        }
        // The program, and it runs no shell.
        return false;
    }
    false
}

/// Where the program of a command stands: after keywords and assignments.
fn program_start(words: &[String]) -> Option<usize> {
    words
        .iter()
        .position(|word| !KEYWORDS.contains(&word.as_str()) && !is_assignment(word))
}

/// Looks at the words of one command for dangers: at each program it
/// runs, found by the one routine that says what a command runs
/// ([`program::walk`]: behind assignments, keywords and wrappers with
/// their options), and at each command line it hands on (`sh -c`, `eval`,
/// `env -S`). Before, the program was the first word that is no keyword
/// and no assignment, and `time -p rm x` ran `-p` (findings L1 and S1 of
/// the reviews of 24 December 2026).
fn judge_words(words: &[String], own: &[Vec<String>], depth: usize, found: &mut Found) {
    found.steps += 1;
    if depth > MAX_DEPTH || found.steps > MAX_STEPS {
        found.too_deep = true;
        return;
    }
    let mut read = program::Walk::default();
    program::walk(words, 0, &mut read);
    if read.over {
        // More wrappers in a row than are followed.
        found.too_deep = true;
    }
    // A command with anything in front of its program is never simple: a
    // rule for `time` or `!` would cover any program.
    if !found.flat && read.programs.first() != Some(&0) {
        found.inline_code = true;
    }
    for line in &read.lines {
        judge_nested(line, own, depth, found);
    }
    for start in read.programs {
        judge_program(&words[start..], own, depth, found);
    }
}

/// Looks at one program of a command and its arguments for dangers.
/// `words` begin with the program.
fn judge_program(words: &[String], own: &[Vec<String>], depth: usize, found: &mut Found) {
    let Some((first, arguments)) = words.split_first() else {
        return;
    };
    let program = base_name(first);

    // The bar list of a host.
    found.barred |= found
        .bar
        .iter()
        .any(|rule| bar::names(rule, program, arguments));
    // The user's own patterns: a command that begins with their words,
    // the program compared by its name.
    for pattern in own {
        if !pattern.is_empty()
            && words.len() >= pattern.len()
            && base_name(&words[0]) == base_name(&pattern[0])
            && words[1..pattern.len()] == pattern[1..]
        {
            found.dangers.push(Danger::Own(pattern.clone()));
        }
    }
    if arguments.iter().any(|word| word == "--no-preserve-root") {
        found.dangers.push(Danger::Pattern(Pattern::RecursiveRoot));
    }
    if AS_ANOTHER_USER.contains(&program) {
        found.dangers.push(Danger::Pattern(Pattern::Sudo));
    }
    if reach::drives_a_terminal(program, arguments, found.flat) {
        // Behind its name anything can follow, and what it does happens in
        // another terminal: never simple.
        found.dangers.push(Danger::Pattern(Pattern::OtherTerminal));
        found.inline_code = true;
    }
    if clears_environment(program, arguments) {
        found.dangers.push(Danger::Pattern(Pattern::MimirVariables));
    }
    if WRAPPERS.contains(&program) {
        // A wrapper runs another program: a rule for its name would cover
        // any. What it runs is looked at by `judge_words`, which follows
        // it there.
        found.inline_code = true;
    }
    if takes_code(program, arguments) {
        found.inline_code = true;
    }
    match program {
        "rm" => found.dangers.push(Danger::Remove),
        "shred" | "unlink" => found.dangers.push(Danger::Pattern(Pattern::Delete)),
        "find" => {
            // What stands behind `-exec` is looked at by `judge_words`.
            if arguments.iter().any(|word| word == "-delete") {
                found.dangers.push(Danger::Pattern(Pattern::Delete));
            }
        }
        "chmod" | "chown" | "chgrp" => {
            let recursive = arguments.iter().any(|word| {
                word == "--recursive"
                    || (word.starts_with('-') && !word.starts_with("--") && word.contains('R'))
            });
            if recursive && arguments.iter().any(|word| is_root_or_home(word)) {
                found.dangers.push(Danger::Pattern(Pattern::RecursiveRoot));
            }
        }
        "wipefs" | "fdisk" | "sfdisk" | "parted" | "mkswap" | "cfdisk" | "sgdisk" => {
            found.dangers.push(Danger::Pattern(Pattern::Disk));
        }
        name if name.starts_with("mkfs") => found.dangers.push(Danger::Pattern(Pattern::Disk)),
        "dd" => {
            if arguments
                .iter()
                .any(|word| word.strip_prefix("of=").is_some_and(is_disk_device))
            {
                found.dangers.push(Danger::Pattern(Pattern::DdDevice));
            }
        }
        "shutdown" | "reboot" | "poweroff" | "halt" => {
            found.dangers.push(Danger::Pattern(Pattern::Shutdown));
        }
        "init" | "telinit" => {
            if arguments.iter().any(|word| word == "0" || word == "6") {
                found.dangers.push(Danger::Pattern(Pattern::Shutdown));
            }
        }
        "systemctl" | "loginctl" => {
            if arguments.iter().any(|word| {
                matches!(
                    word.as_str(),
                    "poweroff" | "reboot" | "halt" | "kexec" | "soft-reboot"
                )
            }) {
                found.dangers.push(Danger::Pattern(Pattern::Shutdown));
            }
        }
        "git" => {
            if let Some(push) = arguments.iter().position(|word| word == "push") {
                let after = &arguments[push + 1..];
                if after.iter().any(|word| {
                    matches!(
                        word.as_str(),
                        "--force" | "-f" | "--force-with-lease" | "--mirror" | "--delete" | "-d"
                    ) || word.starts_with("--force-with-lease=")
                        || word.starts_with("--force-if-includes")
                        || word.starts_with('+')
                        || (word.starts_with('-')
                            && !word.starts_with("--")
                            && (word.contains('f') || word.contains('d')))
                }) {
                    found.dangers.push(Danger::Pattern(Pattern::ForcePush));
                }
            }
            // Every spelling the bar list knows: a long option by any
            // beginning (`--forc`, `--del`, `--m`), and a refspec that
            // deletes (`:branch`). One notion for the question and for
            // the bar (finding L7 of the third review of the judge, 24
            // December 2026).
            if bar::forces_or_deletes(arguments) {
                found.dangers.push(Danger::Pattern(Pattern::ForcePush));
            }
        }
        "ssh" | "slogin" | "autossh" => {
            found.dangers.push(Danger::Remote);
            // Lending the agent, forwarding a port, a tunnel, any `-o`:
            // more than reaching a machine.
            if program == "autossh" || !is_plain_ssh(arguments) {
                found.inline_code = true;
            }
            let rest = ssh_options(arguments, SSH_VALUE_OPTIONS, found);
            // What `ssh` runs on the host is a command line too: the words
            // after the host, and after the options `ssh` reads there as
            // well.
            if let Some((_, after)) = rest.split_first() {
                let remote = ssh_options(after, SSH_VALUE_OPTIONS, found);
                if !remote.is_empty() {
                    judge_nested(&remote.join(" "), own, depth, found);
                }
            }
        }
        "scp" | "sftp" => {
            // Files of this machine may go with it: never "only reaches".
            found.dangers.push(Danger::Remote);
            found.inline_code = true;
            ssh_options(arguments, SCP_VALUE_OPTIONS, found);
        }
        "sshfs" => {
            found.dangers.push(Danger::Remote);
            found.inline_code = true;
            ssh_options(arguments, "op", found);
        }
        "mosh" => {
            found.dangers.push(Danger::Remote);
            found.inline_code = true;
            for word in arguments {
                if let Some(ssh) = word.strip_prefix("--ssh=") {
                    judge_nested(ssh, own, depth, found);
                }
            }
        }
        "rsync" => {
            let mut remote = false;
            let mut index = 0;
            while index < arguments.len() {
                let word = &arguments[index];
                let shell = if word == "-e" || word == "--rsh" {
                    index += 1;
                    arguments.get(index).map(String::as_str)
                } else {
                    word.strip_prefix("--rsh=")
                        .or_else(|| word.strip_prefix("-e").filter(|rest| !rest.is_empty()))
                };
                if let Some(shell) = shell {
                    remote = true;
                    judge_nested(shell, own, depth, found);
                } else if !word.starts_with('-') && (word.contains(':') || word.contains("://")) {
                    remote = true;
                }
                index += 1;
            }
            if remote {
                found.dangers.push(Danger::Remote);
                found.inline_code = true;
            }
        }
        _ => {}
    }
}

/// Whether a program is handed code in its arguments: an interpreter with
/// its option for a script in a word (`python -c`, `perl -e`, `node -e`),
/// `awk` and `sed`, whose first argument is their program, an editor with a
/// command (`vim -c`, `vim +…`), and `git -c`, which can name programs to
/// run. Behind the name of such a program anything can follow, so a command
/// with it is never simple: no rule and no switch of a pane covers it.
fn takes_code(program: &str, arguments: &[String]) -> bool {
    let option = |short: &[char], long: &[&str]| {
        arguments.iter().any(|word| {
            long.contains(&word.as_str())
                || long.iter().any(|name| {
                    word.strip_prefix(name)
                        .is_some_and(|rest| rest.starts_with('='))
                })
                || (is_short_cluster(word) && word[1..].contains(short))
        })
    };
    let numbered = |name: &str| {
        program
            .strip_prefix(name)
            .is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit() || c == '.'))
    };
    if numbered("python") || numbered("pypy") {
        return option(&['c'], &[]);
    }
    if numbered("perl") {
        return option(&['e', 'E'], &[]);
    }
    if numbered("ruby") || numbered("lua") || numbered("luajit") {
        return option(&['e'], &[]);
    }
    if numbered("php") {
        return option(&['r'], &[]);
    }
    match program {
        "node" | "nodejs" | "deno" | "bun" => option(&['e', 'p'], &["--eval", "--print"]),
        "awk" | "gawk" | "mawk" | "nawk" | "sed" | "gsed" => true,
        "vim" | "vi" | "nvim" | "view" | "ex" | "gvim" => {
            option(&['c', 'S', 's'], &["--cmd"])
                || arguments.iter().any(|word| word.starts_with('+'))
        }
        "emacs" | "emacsclient" => option(&['e', 'l', 'f'], &["--eval", "--load", "--funcall"]),
        "git" => arguments
            .iter()
            .take_while(|word| word.starts_with('-'))
            .any(|word| word == "-c" || word.starts_with("--exec-path") || word == "--config-env"),
        _ => false,
    }
}

/// Judges a command line that stands inside another one.
fn judge_nested(script: &str, own: &[Vec<String>], depth: usize, found: &mut Found) {
    if depth + 1 > MAX_DEPTH {
        found.too_deep = true;
        return;
    }
    let strict = lex(script);
    for segment in strict.segments.iter().chain(flatten(script).iter()) {
        judge_segment(segment, own, depth + 1, found);
    }
    if has_fork_bomb(script) {
        found.dangers.push(Danger::Pattern(Pattern::ForkBomb));
    }
}

/// The options of `ssh` that only say how to reach the host: the port and
/// the user (with a value), a terminal or none, quiet, verbose, the
/// address family, compression.
const PLAIN_SSH_OPTIONS: &str = "pltTqv46C";

/// Whether the options of an `ssh` are all of [`PLAIN_SSH_OPTIONS`], up to
/// the command for the host: `ssh` takes options behind the name of the
/// host as well (`ssh host -A`), until a word that is none.
fn is_plain_ssh(arguments: &[String]) -> bool {
    let mut index = 0;
    let mut host = false;
    while index < arguments.len() {
        let word = &arguments[index];
        let Some(cluster) = word.strip_prefix('-').filter(|rest| !rest.is_empty()) else {
            if host {
                return true;
            }
            host = true;
            index += 1;
            continue;
        };
        if word == "--" {
            return true;
        }
        for (position, option) in cluster.char_indices() {
            if !PLAIN_SSH_OPTIONS.contains(option) {
                return false;
            }
            if option == 'p' || option == 'l' {
                if cluster[position + 1..].is_empty() {
                    index += 1;
                }
                break;
            }
        }
        index += 1;
    }
    true
}

/// Reads the options of `ssh` and its kin. A key file (`-i`, or `-o` with
/// `IdentityFile` or `CertificateFile`) is refused. Returns the words after
/// the options: the host first.
fn ssh_options<'a>(arguments: &'a [String], with_value: &str, found: &mut Found) -> &'a [String] {
    let mut index = 0;
    while index < arguments.len() {
        let word = &arguments[index];
        if word == "--" {
            return &arguments[index + 1..];
        }
        let Some(cluster) = word.strip_prefix('-').filter(|rest| !rest.is_empty()) else {
            return &arguments[index..];
        };
        for (position, option) in cluster.char_indices() {
            if option == 'i' {
                found.refused = true;
            }
            if with_value.contains(option) {
                let inline = &cluster[position + option.len_utf8()..];
                let value = if inline.is_empty() {
                    index += 1;
                    arguments.get(index).map(String::as_str).unwrap_or("")
                } else {
                    inline
                };
                if option == 'o' && names_key_option(value) {
                    found.refused = true;
                }
                // An option that has a program run on this machine, or a
                // file of options that may: the command does more than
                // reach another machine, so it is never simple.
                if runs_program_here(option, value) {
                    found.inline_code = true;
                }
                break;
            }
        }
        index += 1;
    }
    &[]
}

/// Whether an option of `ssh`, `scp` or `sftp` with this value has a
/// program run on this machine: `-o` with `ProxyCommand`, `LocalCommand`
/// (and the switch that permits it), `KnownHostsCommand` or anything of
/// `Match`; `-F` and `-o Include`, a file of options that can hold any of
/// them; `-S`, the program `scp` and `sftp` use in place of `ssh`. (`ssh`
/// takes `-S` for a socket; a command with it is asked about all the
/// same.)
fn runs_program_here(option: char, value: &str) -> bool {
    match option {
        'F' | 'S' => true,
        'o' => {
            let name: String = value
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_alphabetic())
                .collect::<String>()
                .to_ascii_lowercase();
            matches!(
                name.as_str(),
                "proxycommand"
                    | "localcommand"
                    | "permitlocalcommand"
                    | "knownhostscommand"
                    | "match"
                    | "include"
                    | "pkcs11provider"
                    | "securitykeyprovider"
                    | "xauthlocation"
            )
        }
        _ => false,
    }
}

/// Whether an option for `ssh -o` names a key file.
fn names_key_option(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.contains("identityfile") || lower.contains("certificatefile")
}

/// How a word names an SSH directory, a private key or a key program,
/// written out or by a pattern the shell would write out: braces are
/// expanded first (`~/.{ssh,aws}`), and a glob in the place of a name
/// counts as the name it can stand for (`~/.s*h`, `id_*`, `*.p?m`). An
/// extended glob counts as the names it can stand for (`.@(ssh|x)`,
/// `.+(s)h`), and a brace range (`{s..s}`, `{1..9}`) as `*`: it stands for
/// any run of characters it can be written out to.
fn word_named(word: &str) -> Named {
    let globbed = extglob_as_braces(word);
    // Extended globs deeper inside each other than are written out: what
    // the rest stands for is not known.
    let unread = extglob_is_left(&globbed).then_some(Named::Untold);
    let word = ranges_as_wildcards(&globbed);
    match expand_braces(&word) {
        Some(written) => strongest(
            written
                .iter()
                .map(|written| written_named(written))
                .chain(unread),
        ),
        // Too many to write out: every piece between the braces and their
        // commas is looked at, which finds a name that stands there whole,
        // and what they make together is asked about.
        None => strongest(
            word.split(['{', '}', ','])
                .map(written_named)
                .chain([Named::Untold]),
        ),
    }
}

/// A text with each brace range of a shell (`{a..z}`, `{1..20}`,
/// `{1..20..2}`: braces with `..` and no comma or brace inside) replaced
/// by `*`. Read generously: braces with `..` that a shell would leave as
/// they are become `*` too, which can only make the judgment stricter.
fn ranges_as_wildcards(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        match after.find(['{', '}', ',']) {
            Some(end) if after[end..].starts_with('}') && after[..end].contains("..") => {
                out.push_str(&rest[..open]);
                out.push('*');
                rest = &after[end + 1..];
            }
            _ => {
                out.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// How often extended globs inside each other are written out. Where more
/// are left ([`extglob_is_left`]), the word is asked about.
const MAX_EXTGLOB_DEPTH: usize = Limit::ExtglobDepth.bound();

/// Whether a text that [`extglob_as_braces`] gave still holds an extended
/// glob it would write out: it stopped at its bound.
fn extglob_is_left(written: &str) -> bool {
    extglob_once(written) != written
}

/// A text with each extended glob of bash (`extglob`) and zsh (`kshglob`)
/// written as what it can stand for, innermost first: `@(a|b)` as `{a,b}`
/// (one choice as itself), `?(a|b)` as `{,a,b}`, and `*(…)`, `+(…)` and
/// `!(…)`, which stand for runs of any length or for anything but their
/// choices, as `*`.
fn extglob_as_braces(text: &str) -> String {
    let mut current = text.to_owned();
    for _ in 0..MAX_EXTGLOB_DEPTH {
        let next = extglob_once(&current);
        if next == current {
            break;
        }
        current = next;
    }
    current
}

/// One pass of [`extglob_as_braces`]: each extended glob whose choices
/// hold no parenthesis, from the left.
fn extglob_once(text: &str) -> String {
    let characters: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < characters.len() {
        let kind = characters[index];
        // zsh groups without a character in front, glued to a word:
        // `.s(s)h`, `.(s|t)sh` (finding L5 of the third review of the
        // judge, 24 December 2026). Read as `@(…)`.
        let glued = kind == '('
            && index > 0
            && (characters[index - 1].is_ascii_alphanumeric()
                || matches!(characters[index - 1], '_' | '.' | '/' | '~' | '-'));
        if glued {
            let inside = &characters[index + 1..];
            let closing = inside
                .iter()
                .position(|c| matches!(c, '(' | ')'))
                .filter(|&close| inside[close] == ')');
            if let Some(close) = closing {
                let choices: String = inside[..close].iter().collect();
                out.push_str(&extglob_choices('@', &choices));
                index += 2 + close;
                continue;
            }
        }
        if matches!(kind, '?' | '*' | '+' | '@' | '!') && characters.get(index + 1) == Some(&'(') {
            let inside = &characters[index + 2..];
            let closing = inside
                .iter()
                .position(|c| matches!(c, '(' | ')'))
                .filter(|&close| inside[close] == ')');
            if let Some(close) = closing {
                let choices: String = inside[..close].iter().collect();
                out.push_str(&extglob_choices(kind, &choices));
                index += 3 + close;
                continue;
            }
        }
        out.push(kind);
        index += 1;
    }
    out
}

/// What one extended glob of this kind with these choices (`a|b`) is
/// written as ([`extglob_as_braces`]).
fn extglob_choices(kind: char, choices: &str) -> String {
    let each: Vec<&str> = choices.split('|').collect();
    match kind {
        '@' if each.len() < 2 => choices.to_owned(),
        '@' => format!("{{{}}}", each.join(",")),
        '?' => format!("{{,{}}}", each.join(",")),
        _ => "*".to_owned(),
    }
}

/// [`word_named`] for one word without braces.
fn written_named(word: &str) -> Named {
    let components: Vec<&str> = word.split('/').collect();
    // Also as the path reads once `..` has taken away the part before it
    // (`~/.local/share/x/../mimir-rs`).
    let plain = reach::plain_components(word);
    if names_key_option(word)
        || names_etc_ssh(&components)
        || names_own_directory(&components)
        || names_etc_ssh(&plain)
        || names_own_directory(&plain)
        || components
            .iter()
            .flat_map(|one| names_in(one))
            .any(names_key)
    {
        return Named::Protected;
    }
    let possible = strongest(
        components
            .iter()
            .flat_map(|one| names_in(one))
            .map(ssh_directory),
    );
    if own_directory::wildcard_can_be_own(&components) || own_directory::wildcard_can_be_own(&plain)
    {
        possible.max(Named::PossiblyOwn)
    } else {
        possible
    }
}

/// Whether a path names a file the checking hook itself stands in
/// ([`Pattern::HookFiles`]): a file tool that writes there is asked about.
pub fn names_hook_file(path: &str) -> bool {
    hook_files::names_hook_file(path, None)
}

/// [`names_hook_file`] where it is known which path the program of the
/// hook runs from: that very file is one too, wherever it lies.
pub fn names_hook_file_of(path: &str, hook: Option<&str>) -> bool {
    hook_files::names_hook_file(path, hook)
}

/// A path, a command or a working directory with each of these homes
/// written as `~` ([`Place::homes`]): the form every rule knows a home by.
pub fn at_home(text: &str, homes: &[&str]) -> String {
    place::at_home(text, homes)
}

/// Whether a working directory lies in an SSH directory or in one of
/// Mimir's (in a home, or below a directory of the user's data): a call
/// from there is refused whatever it says, because every relative word of
/// it, and none at all, names what is in it.
pub fn directory_is_protected(directory: &str) -> bool {
    own_directory::directory_is_protected(directory)
}

/// What a file tool is asked about for where it reaches from a directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reached {
    /// Nothing.
    Nothing,
    /// Asked about, for this pattern.
    Asks(Pattern),
    /// It names an SSH directory or one of Mimir's: refused.
    Refused,
}

/// A path, or a pattern of paths, as it reads from the directory it is
/// relative to (the working directory of a call, or the directory a tool
/// is told to look in). A path that is not relative is read as it stands.
pub fn path_from(directory: &str, path: &str) -> Reached {
    if path.is_empty() || path.starts_with(['/', '~']) {
        return Reached::Nothing;
    }
    // Braces and extended globs written out, as for a path by itself; more
    // words than are looked at are asked about as that.
    let Some(written) = own_directory::written_out(path) else {
        return Reached::Nothing;
    };
    let mut reached = Reached::Nothing;
    for path in &written {
        match own_directory::below(directory, path) {
            own_directory::Below::Refused => return Reached::Refused,
            own_directory::Below::Asks(pattern) => reached = Reached::Asks(pattern),
            own_directory::Below::Nothing => {}
        }
    }
    reached
}

/// Whether a path is a directory of the user's data, settings, state, cache
/// or sockets itself (or `.local` in a home), a home itself, or a directory
/// above one (`/`, `/home`, those above `homes`): a tool that searches a
/// whole tree from there reads Mimir's directories, or the SSH keys, with
/// the rest.
pub fn holds_protected_files(path: &str, homes: &[&str]) -> bool {
    own_directory::is_user_directory_itself(path) || own_directory::holds_a_home(path, homes)
}

/// What cuts one part of a path into the names it holds: `--file=.ssh`,
/// `host:.ssh`, `~/.ssh:/keys` (a mount of docker), `a,b`, `user@host`. The
/// scripts of the checking hook on a host cut at the same.
const NAME_CUTS: [char; 5] = ['=', ':', ',', '~', '@'];

/// The names one part of a path holds: the part as it stands (a class of a
/// glob may hold a cut, `[[:alpha:]]`), and what stands between its cuts.
fn names_in(component: &str) -> impl Iterator<Item = &str> {
    std::iter::once(component).chain(component.split(NAME_CUTS))
}

/// Whether the parts of a path name `/etc/ssh`, by name or by a glob.
fn names_etc_ssh(components: &[&str]) -> bool {
    components.windows(2).any(|pair| {
        (pair[0].ends_with("etc")
            || Glob::of(pair[0]).is_some_and(|glob| glob.names_of("etc").is_some()))
            && first_names(pair[1]).into_iter().any(|name| {
                name == "ssh"
                    || Glob::of(name)
                        .and_then(|glob| glob.names_of("ssh"))
                        .is_some_and(|named| named >= PLAIN_OF_SSH)
            })
    })
}

/// A part of a path behind another one: as it stands, and up to its first
/// cut (`/etc/ssh:/keys`).
fn first_names(component: &str) -> [&str; 2] {
    let first = component.split(NAME_CUTS).next().unwrap_or(component);
    [component, first]
}

/// The directories that hold a user's data, settings, state and cache, by
/// their last name, and the variables that name them.
const USER_DIRECTORIES: [&str; 10] = [
    "share",
    "state",
    "config",
    ".config",
    "cache",
    ".cache",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "XDG_CONFIG_HOME",
    "XDG_RUNTIME_DIR",
];

/// Whether one part of a path is one of [`USER_DIRECTORIES`], also with
/// what a shell writes around a variable: `$XDG_DATA_HOME`,
/// `${XDG_DATA_HOME}`, and the end of its default in
/// `${XDG_DATA_HOME:-$HOME/.local/share}`.
///
/// A glob in the place of such a name counts as the name where it names at
/// least [`PLAIN_OF_PARENT`] of its characters (`shar?`, `.confi[g]`,
/// `.c*g`; finding J1 of the review of 24 December 2026: only the letters
/// were compared, so `~/.local/shar?/mimir-rs` named nothing). A bare `*`
/// names none: `ls */mimir-rs` in a directory of projects is not meant.
fn is_user_directory(component: &str) -> bool {
    let name = component.trim_matches(['$', '{', '}']);
    USER_DIRECTORIES.contains(&name)
        || USER_DIRECTORIES.iter().any(|known| {
            name != *known
                && named::named_of(name, known).is_some_and(|named| named >= PLAIN_OF_PARENT)
        })
}

/// How many characters of the name a glob must name itself
/// ([`Glob::names_of`]) before it is taken for one of Mimir's directories,
/// for an SSH directory, and for a key.
const PLAIN_OF_OWN: usize = 4;
/// How many characters of the name of a directory of the user's data a glob
/// must name itself to be taken for it where nothing else says what it is
/// ([`is_user_directory`]).
const PLAIN_OF_PARENT: usize = 2;
const PLAIN_OF_SSH: usize = 2;
const PLAIN_OF_KEY: usize = 3;

/// Whether the parts of a path name a directory of Mimir's, of whichever
/// instance (`mimir_core::instance`: the user's own Mimir and one under
/// development guard each other's files as their own): its data (rules, the
/// developer mode, profiles, the audit log), its vault, its record, its
/// runtime directory with the sockets, or its directory on a host. Those
/// decide what a client may do and hold what it must not read, so a command
/// that names them is refused like one that names SSH files. A directory of
/// that name anywhere else (a project) is not meant. The runtime directory of
/// a login without one lies elsewhere and has a rule of its own ([`fallback`]).
fn names_own_directory(components: &[&str]) -> bool {
    if fallback::names_fallback(components) {
        return true;
    }
    if components
        .iter()
        .flat_map(|component| names_in(component))
        .any(|name| is_host_directory(name) || names::is_a_record(name))
    {
        return true;
    }
    (0..components.len().saturating_sub(1)).any(|at| {
        let above = components[at];
        let below_user_directory = is_user_directory(above)
            // `/run/user/<uid>`.
            || (!above.is_empty() && above.bytes().all(|byte| byte.is_ascii_digit()))
            // Known for what it is by the parts above it, however little
            // of its name a glob spells (`~/.c*/mimir-rs`,
            // `~/.local/*/mimir-rs`, `/run/user/*/mimir-rs`).
            || own_directory::is_user_directory_at(components, at);
        below_user_directory
            && first_names(components[at + 1])
                .into_iter()
                .any(|name| names::is_a_directory(name) || is_glob_of_own(name, names::DIRECTORY))
    })
}

/// Whether a command names a directory of Mimir's in two steps
/// ([`Pattern::OwnDirectory`]), in any of its readings. The scripts of the
/// checking hook on a host look the same way.
fn names_own_directory_in_steps(command: &str) -> bool {
    let decoded = decode_escapes(command);
    let mut found = [false; 2];
    for form in [command, decoded.as_str()] {
        let segments = lex(form).segments;
        let flat = flatten(form);
        for segment in segments.iter().chain(&flat) {
            let mut before = "";
            for word in segment.words.iter().chain(&segment.targets) {
                found[0] |= leads_to_user_directory(word, before);
                found[1] |= begins_in_own_directory(word);
                before = word;
            }
        }
    }
    found == [true, true]
}

/// Whether a word is the path of one of [`USER_DIRECTORIES`] (or of
/// `/run/user/<uid>`): with a part before it or a variable, so that the
/// word `config` alone is none, or behind `cd`.
fn leads_to_user_directory(word: &str, before: &str) -> bool {
    let components: Vec<&str> = word.trim_end_matches('/').split('/').collect();
    let Some((last, above)) = components.split_last() else {
        return false;
    };
    if above.last() == Some(&"user") && last.bytes().all(|byte| byte.is_ascii_digit()) {
        return !last.is_empty();
    }
    is_user_directory(last)
        && (!above.is_empty() || word.contains('$') || matches!(before, "cd" | "pushd" | "chdir"))
}

/// Whether a relative path begins in a directory of Mimir's.
fn begins_in_own_directory(word: &str) -> bool {
    let mut path = word;
    while let Some(rest) = path.strip_prefix("./") {
        path = rest;
    }
    names::is_a_directory(path.split('/').next().unwrap_or_default())
        || is_glob_of_own(path.split('/').next().unwrap_or_default(), names::DIRECTORY)
}

/// Whether a name is that of the directory of an instance on a host, or a
/// glob for it. A shell takes a hidden name only for a glob that begins
/// with the dot itself.
fn is_host_directory(name: &str) -> bool {
    names::is_a_host_directory(name)
        || (name.starts_with('.') && is_glob_of_own(name, &format!(".{}", names::DIRECTORY)))
}

/// Whether a name is a glob that names enough of the directory of
/// production (`start`), or of the beginning of that of an instance with a
/// name (`start-…`): four characters, or three of that beginning where it
/// has four plain ones in all (`*rs-dev`; not `*-dev`, which says nothing
/// of Mimir).
fn is_glob_of_own(name: &str, start: &str) -> bool {
    let Some(glob) = Glob::of(name) else {
        return false;
    };
    glob.names_of(start)
        .is_some_and(|named| named >= PLAIN_OF_OWN)
        || glob
            .names_of_start(&format!("{start}-"))
            .is_some_and(|named| {
                named >= PLAIN_OF_OWN || (named + 1 >= PLAIN_OF_OWN && glob.plain() >= PLAIN_OF_OWN)
            })
}

/// Whether a name is `.ssh`, or a glob that can stand for it. One that
/// names at least two of its characters (`.s*`, `.??h`, `.ssh*`,
/// `.[s][s][h]`) is taken for the name; one that begins with the dot and
/// says no more (`.*`, `.???`, `.[!.]*`) can stand for every hidden name,
/// `.ssh` among them. A shell takes a hidden name only for a glob that
/// begins with the dot itself, so `*` is neither.
fn ssh_directory(name: &str) -> Named {
    if name == ".ssh" {
        return Named::Protected;
    }
    match Glob::of(name).and_then(|glob| glob.names_of(".ssh")) {
        Some(named) if named >= PLAIN_OF_SSH => Named::Protected,
        Some(_) if name.starts_with('.') => Named::Possibly,
        _ => Named::Nothing,
    }
}

/// Whether a name is that of a private key or of a program for keys, or a
/// glob that can stand for one and names at least three characters.
fn names_key(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".pem") || lower.ends_with(".ppk") {
        return true;
    }
    if KEY_PROGRAMS.contains(&name) {
        return true;
    }
    if name.starts_with("ssh_host_") && (name.ends_with("_key") || name.contains("_key.")) {
        return true;
    }
    if KEY_NAMES.iter().any(|key| {
        name.strip_prefix(key)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '-', '_']))
    }) {
        return true;
    }
    let Some(glob) = Glob::of(&lower) else {
        return false;
    };
    let plain = glob.plain();
    let enough = |named: Option<usize>| named.is_some_and(|named| named.max(plain) >= PLAIN_OF_KEY);
    enough(glob.ends_like(".pem"))
        || enough(glob.ends_like(".ppk"))
        || enough(glob.begins_like("ssh_host_"))
        || KEY_NAMES.iter().any(|key| {
            enough(glob.names_of(key))
                || ['.', '-', '_']
                    .iter()
                    .any(|next| enough(glob.begins_like(&format!("{key}{next}"))))
        })
}

/// The most words the braces of one word are written out to. One with more
/// is looked at in its pieces and asked about ([`word_named`]).
const MAX_BRACE_WORDS: usize = Limit::BraceWords.bound();

/// A word as a shell writes out its braces with commas (`a{b,c}d` gives
/// `abd` and `acd`), nested ones too. A word without such braces comes back
/// alone; `None` for one that would give more than [`MAX_BRACE_WORDS`].
fn expand_braces(word: &str) -> Option<Vec<String>> {
    let mut done = Vec::new();
    let mut open = vec![word.to_owned()];
    while let Some(next) = open.pop() {
        match first_braces(&next) {
            Some((before, choices, after)) => {
                // The last first, so that they come off in their order.
                for choice in choices.into_iter().rev() {
                    open.push(format!("{before}{choice}{after}"));
                }
            }
            None => done.push(next),
        }
        if open.len() + done.len() > MAX_BRACE_WORDS {
            return None;
        }
    }
    Some(done)
}

/// The first braces of a word that hold a comma at their own depth: what
/// stands before them, their choices, and what stands after. One pass, so
/// that a long run of `{` costs no more than its length.
fn first_braces(word: &str) -> Option<(&str, Vec<&str>, &str)> {
    // The braces that are open, each with its commas, and the closed ones
    // with a comma that begin first.
    let mut opened: Vec<(usize, Vec<usize>)> = Vec::new();
    let mut first: Option<(usize, Vec<usize>, usize)> = None;
    for (at, byte) in word.bytes().enumerate() {
        match byte {
            b'{' => opened.push((at, Vec::new())),
            b',' => {
                if let Some((_, cuts)) = opened.last_mut() {
                    cuts.push(at);
                }
            }
            b'}' => {
                if let Some((open, cuts)) = opened.pop() {
                    if !cuts.is_empty() && first.as_ref().is_none_or(|(known, _, _)| open < *known)
                    {
                        first = Some((open, cuts, at));
                    }
                }
            }
            _ => {}
        }
        if opened.is_empty() && first.is_some() {
            break;
        }
    }
    let (open, cuts, close) = first?;
    let mut choices = Vec::with_capacity(cuts.len() + 1);
    let mut begin = open + 1;
    for cut in cuts {
        choices.push(&word[begin..cut]);
        begin = cut + 1;
    }
    choices.push(&word[begin..close]);
    Some((&word[..open], choices, &word[close + 1..]))
}

/// One piece of a glob.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Piece {
    /// This character.
    Plain(char),
    /// Any one character: `?`.
    One,
    /// A class `[…]`, with the characters it lists, one bit for each of
    /// ASCII; none for an inverted one (`[!x]`). It is read generously: it
    /// can stand for any character, but it names only those it lists.
    Class(u128),
    /// Any run of characters: `*`.
    Many,
}

impl Piece {
    /// Whether this piece names the wanted character: itself, or in a class
    /// that lists it. `None` if it cannot stand for that one character.
    fn names(self, wanted: char) -> Option<bool> {
        match self {
            Piece::Plain(own) => (own == wanted).then_some(true),
            Piece::One => Some(false),
            Piece::Class(listed) => Some(listed & bit(wanted) != 0),
            Piece::Many => None,
        }
    }
}

/// The bit of a character in [`Piece::Class`]; none beyond ASCII.
fn bit(character: char) -> u128 {
    if character.is_ascii() {
        1 << u32::from(character)
    } else {
        0
    }
}

/// A name with `*`, `?` or `[…]` in it, as a shell matches it against the
/// names of files. Every reading of it takes one pass over its pieces, so
/// that no pattern costs more than its length. The scripts of the checking
/// hook on a host read globs the same way (`remote_hooks`, `gp`, `nm`,
/// `bg`).
struct Glob(Vec<Piece>);

impl Glob {
    /// The glob of a name, if the name holds one of `*`, `?` and `[`.
    fn of(name: &str) -> Option<Self> {
        if !name.contains(['*', '?', '[']) {
            return None;
        }
        let characters: Vec<char> = name.chars().collect();
        let closes = next_closing(&characters);
        let mut pieces = Vec::new();
        let mut wild = false;
        // Once a `[` has no end, no later one has, but for one that begins a
        // symbol (`[:a:]`, a class by itself): the end was looked for in all
        // that follows.
        let mut endless = false;
        let mut at = 0;
        while let Some(&character) = characters.get(at) {
            if character == '[' && (!endless || symbol(&characters, &closes, at).is_some()) {
                if let Some((listed, next)) = class(&characters, &closes, at + 1) {
                    wild = true;
                    pieces.push(Piece::Class(listed));
                    at = next;
                    continue;
                }
                endless = true;
            }
            at += 1;
            match character {
                '*' => {
                    wild = true;
                    if pieces.last() != Some(&Piece::Many) {
                        pieces.push(Piece::Many);
                    }
                }
                '?' => {
                    wild = true;
                    pieces.push(Piece::One);
                }
                other => pieces.push(Piece::Plain(other)),
            }
        }
        wild.then_some(Self(pieces))
    }

    /// How many plain characters it has.
    fn plain(&self) -> usize {
        self.0
            .iter()
            .filter(|piece| matches!(piece, Piece::Plain(_)))
            .count()
    }

    /// How many characters of this name it names itself ([`Piece::names`]),
    /// at most, where it can stand for exactly this name: `.??h` names two
    /// of `.ssh`, `.[s][s][h]` all four, `.*` and `.???` only the dot.
    /// `None` if it cannot stand for it.
    fn names_of(&self, name: &str) -> Option<usize> {
        self.fit(name).0
    }

    /// The same for a name that begins so, wherever its `*` stand
    /// (`*rs-dev` names three of `mimir-rs-`).
    fn names_of_start(&self, start: &str) -> Option<usize> {
        self.fit(start).1
    }

    /// [`Self::names_of`] and [`Self::names_of_start`].
    fn fit(&self, name: &str) -> (Option<usize>, Option<usize>) {
        let name: Vec<char> = name.chars().collect();
        // For each place in the name where the pieces so far can end: how
        // many characters they name at most.
        let mut reached: Vec<Option<usize>> = vec![None; name.len() + 1];
        reached[0] = Some(0);
        let mut start = None;
        for piece in &self.0 {
            if *piece == Piece::Many {
                for at in 1..reached.len() {
                    reached[at] = reached[at].max(reached[at - 1]);
                }
            } else {
                for at in (1..reached.len()).rev() {
                    reached[at] = reached[at - 1].and_then(|before| {
                        piece
                            .names(name[at - 1])
                            .map(|named| before + usize::from(named))
                    });
                }
                reached[0] = None;
            }
            start = start.max(reached[name.len()]);
        }
        (reached[name.len()], start)
    }

    /// How many characters it names of the beginning of a name that begins
    /// so ([`begins`]).
    fn begins_like(&self, start: &str) -> Option<usize> {
        begins(self.0.iter().copied(), start.chars())
    }

    /// The same for the end of a name that ends so.
    fn ends_like(&self, end: &str) -> Option<usize> {
        begins(self.0.iter().rev().copied(), end.chars().rev())
    }
}

/// For each place in these characters, where the next `]` stands, there or
/// later.
fn next_closing(characters: &[char]) -> Vec<Option<usize>> {
    let mut closes = vec![None; characters.len()];
    let mut next = None;
    for (at, character) in characters.iter().enumerate().rev() {
        if *character == ']' {
            next = Some(at);
        }
        closes[at] = next;
    }
    closes
}

/// Reads the class whose members begin at `from`, behind its `[`, as a
/// shell does: after an optional `!` or `^`, a `]` is a member, not the end
/// (`[]s]`, `[!]x]`), and a symbol inside ([`symbol`]) is one member.
/// Returns what it lists ([`Piece::Class`]) and where what follows its `]`
/// begins; `None` without an end (the `[` is a plain one then).
fn class(characters: &[char], closes: &[Option<usize>], from: usize) -> Option<(u128, usize)> {
    let inverted = matches!(characters.get(from), Some('!' | '^'));
    let first = from + usize::from(inverted);
    let mut at = first;
    let mut listed = 0;
    loop {
        if *characters.get(at)? == ']' && at > first {
            return Some((if inverted { 0 } else { listed }, at + 1));
        }
        let (own, low, next) = member(characters, closes, at);
        listed |= own;
        at = next;
        // A range `a-z`; a `-` in front of the end is a member.
        let is_range = characters.get(at) == Some(&'-')
            && characters.get(at + 1).is_some_and(|after| *after != ']');
        if let (Some(low), true) = (low, is_range) {
            if let (_, Some(high), next) = member(characters, closes, at + 1) {
                listed |= (0..128_u8)
                    .map(char::from)
                    .filter(|one| (low..=high).contains(one))
                    .fold(0, |bits, one| bits | bit(one));
                at = next;
            }
        }
    }
}

/// One member of a class at this place: what it lists, the one character it
/// is (which can begin or end a range), and where the next member begins.
fn member(characters: &[char], closes: &[Option<usize>], at: usize) -> (u128, Option<char>, usize) {
    match symbol(characters, closes, at) {
        Some((':', kind, next)) => (kind_of_characters(kind), None, next),
        Some((_, [only], next)) => (bit(*only), Some(*only), next),
        Some((_, _, next)) => (0, None, next),
        None => (bit(characters[at]), Some(characters[at]), at + 1),
    }
}

/// A character class `[:alpha:]`, an equivalence class `[=a=]` or a
/// collating symbol `[.a.]` that begins at this place: its kind, what
/// stands inside, and where what follows it begins. It ends at its own
/// `:]`, `=]` or `.]` before any other `]`.
fn symbol<'a>(
    characters: &'a [char],
    closes: &[Option<usize>],
    at: usize,
) -> Option<(char, &'a [char], usize)> {
    if characters.get(at) != Some(&'[') {
        return None;
    }
    let kind = *characters.get(at + 1)?;
    if !matches!(kind, ':' | '=' | '.') {
        return None;
    }
    let close = (*closes.get(at + 2)?)?;
    (close > at + 2 && characters[close - 1] == kind)
        .then(|| (kind, &characters[at + 2..close - 1], close + 1))
}

/// The characters of ASCII a character class (`alpha` of `[:alpha:]`)
/// lists; none for one no shell knows.
fn kind_of_characters(kind: &[char]) -> u128 {
    let kind: String = kind.iter().collect();
    let is_in = |byte: u8| match kind.as_str() {
        "alpha" => byte.is_ascii_alphabetic(),
        "lower" => byte.is_ascii_lowercase(),
        "upper" => byte.is_ascii_uppercase(),
        "digit" => byte.is_ascii_digit(),
        "xdigit" => byte.is_ascii_hexdigit(),
        "alnum" => byte.is_ascii_alphanumeric(),
        "word" => byte.is_ascii_alphanumeric() || byte == b'_',
        "punct" => byte.is_ascii_punctuation(),
        "graph" | "print" | "ascii" => byte.is_ascii_graphic(),
        _ => false,
    };
    (0..128_u8)
        .filter(|byte| is_in(*byte))
        .fold(0, |bits, byte| bits | bit(char::from(byte)))
}

/// How many characters pieces, read from one end, name of a name that has
/// these characters at that end; `None` if they cannot stand for one. A `*`
/// stands for the rest of them only after [`PLAIN_OF_KEY`] have been named:
/// `id_*` begins like `id_rsa`, `*.rs` does not begin like anything in
/// particular.
fn begins(
    pieces: impl Iterator<Item = Piece>,
    mut start: impl Iterator<Item = char>,
) -> Option<usize> {
    let mut named = 0;
    for piece in pieces {
        let Some(wanted) = start.next() else {
            return Some(named);
        };
        if piece == Piece::Many {
            return (named >= PLAIN_OF_KEY).then_some(named);
        }
        named += usize::from(piece.names(wanted)?);
    }
    start.next().is_none().then_some(named)
}

/// Whether a word is `/`, `~` or the home, in one of their forms.
fn is_root_or_home(word: &str) -> bool {
    matches!(
        word,
        "/" | "/*" | "/." | "//" | "~" | "~/" | "~/*" | "~/." | "$HOME" | "$HOME/" | "$HOME/*"
    ) || word == "${HOME}"
        || word == "${HOME}/"
}

/// Whether a path is a disk device (not `/dev/null` and its like).
fn is_disk_device(path: &str) -> bool {
    let Some(name) = path.strip_prefix("/dev/") else {
        return false;
    };
    [
        "sd", "hd", "vd", "xvd", "nvme", "mmcblk", "md", "dm-", "loop", "disk/", "mapper/",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

/// Whether a function calls itself twice, once in the background: the
/// fork bomb in its usual forms (`:(){ :|:& };:`).
fn has_fork_bomb(text: &str) -> bool {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let mut rest = compact.as_str();
    while let Some(at) = rest.find("(){") {
        let name: String = rest[..at]
            .chars()
            .rev()
            .take_while(|c| !matches!(c, ';' | '&' | '|' | '(' | ')' | '{' | '}'))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let body = &rest[at + 3..];
        let body = body.split('}').next().unwrap_or("");
        if !name.is_empty() && body.contains(&format!("{name}|{name}")) && body.contains('&') {
            return true;
        }
        rest = &rest[at + 3..];
    }
    false
}

/// Whether a word gives a variable its value (`NAME=value`, `NAME+=value`,
/// `name[0]=value`).
fn is_assignment(word: &str) -> bool {
    program::is_assignment(word)
}

/// The name of a program without its directory.
fn base_name(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

fn is_short_cluster(word: &str) -> bool {
    word.len() > 1 && word.starts_with('-') && !word.starts_with("--")
}

/// Whether a word looks like a subcommand: lower-case letters, digits and
/// `-`, `_`, beginning with a letter.
fn is_subcommand(word: &str) -> bool {
    word.chars()
        .next()
        .is_some_and(|first| first.is_ascii_lowercase())
        && word
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// Whether a word can stand in a rule as it is: printable ASCII without a
/// blank and without anything a shell gives a meaning to.
fn is_plain_word(word: &str) -> bool {
    (1..=MAX_RULE_WORD).contains(&word.len())
        && word.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '-' | '_' | '.' | '/' | ':' | '@' | '%' | '+' | ',' | '=')
        })
}
