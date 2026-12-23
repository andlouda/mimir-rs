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

use crate::instance;

/// The most bytes a command of `run_command` may have.
pub const MAX_COMMAND: usize = 4096;
/// The most words a rule for commands may have.
pub const MAX_RULE_WORDS: usize = 4;
/// The most bytes one word of a rule may have.
pub const MAX_RULE_WORD: usize = 128;
/// How deep wrappers and nested commands are looked into. A command that
/// nests deeper is taken for compound.
const MAX_DEPTH: usize = 6;
/// How many words of a line on the screen are tried as the beginning of a
/// command. A line is as wide as the pane; this is more than any has.
const MAX_SHOWN_STARTS: usize = 256;
/// How many words after a wrapper are tried as the program it runs.
const WRAPPED_TRIES: usize = 3;
/// How many commands one judgment looks at, wrappers and nested ones
/// counted. A line that needs more is taken for compound.
const MAX_STEPS: usize = 4096;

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
    /// stands in them (finding N3 of the fourth review).
    MimirVariables,
}

impl Pattern {
    /// Every fixed pattern, in the order the page "AI" lists them.
    pub const ALL: [Pattern; 10] = [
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
}

/// Judges a command line as `run_command` gets it, or text that is written
/// into a pane. `own` are the user's own patterns: each is a list of words
/// a command that begins so is dangerous for.
pub fn judge(command: &str, own: &[Vec<String>]) -> Judgment {
    let mut found = Found::default();
    let strict = lex(command);
    let flat = flatten(command);
    let mut compound = strict.compound;
    for segment in strict.segments.iter().chain(flat.iter()) {
        judge_segment(segment, own, 0, &mut found);
    }
    found.refused |= names_ssh_file(command);
    if names_mimir_variables(command) {
        found.dangers.push(Danger::Pattern(Pattern::MimirVariables));
    }
    if has_fork_bomb(command) {
        found.dangers.push(Danger::Pattern(Pattern::ForkBomb));
    }
    if (command.contains("<(") || command.contains("<<"))
        && strict
            .segments
            .iter()
            .chain(flat.iter())
            .any(|segment| runs_shell(&segment.words))
    {
        found.dangers.push(Danger::Pattern(Pattern::PipeToShell));
    }
    compound |= found.too_deep || found.inline_code;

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

/// Judges a line as it stands on the screen at the cursor, before Enter is
/// sent to it. The prompt of the shell stands in front of the command, and
/// which part is the prompt cannot be told; so every word of the line is
/// tried as the beginning of a command. Such a line is never simple: no rule
/// applies to Enter.
pub fn judge_shown(line: &str, own: &[Vec<String>]) -> Judgment {
    let mut judgment = judge(line, own);
    let tokens: Vec<&str> = line.split_whitespace().collect();
    for start in 1..tokens.len().min(MAX_SHOWN_STARTS) {
        let rest = judge(&tokens[start..].join(" "), own);
        judgment.refused |= rest.refused;
        judgment.dangers.extend(rest.dangers);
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
    // Also with every extended glob (`@(ssh|x)`, `+(s)`) read as the names
    // it can stand for: the readings cut the line at its parentheses, a
    // shell with `extglob` (bash) or `kshglob` (zsh) does not.
    let globbed = extglob_as_braces(text);
    names_ssh_file_once(text) || (globbed != text && names_ssh_file_once(&globbed))
}

/// [`names_ssh_file`] for a text with its extended globs as they stand.
fn names_ssh_file_once(text: &str) -> bool {
    // Also as a shell would have it once it has dropped its variables
    // (`.ss${u}h`) and decoded its escapes (fish: `.\x73sh`, bash:
    // `$'\x73'`).
    let decoded = decode_escapes(text);
    let bare = without_variables(text);
    let both = without_variables(&decoded);
    as_written_names_ssh_file(text)
        || (decoded != text && as_written_names_ssh_file(&decoded))
        || (bare != text && as_written_names_ssh_file(&bare))
        || (both != decoded && both != bare && as_written_names_ssh_file(&both))
}

/// What every variable of Mimir's starts with (`MIMIR_HOOK_SOCKET`,
/// `MIMIR_PANE_MARK`).
const MIMIR_VARIABLES: &str = "MIMIR";

/// Whether a text names Mimir's variables in any reading: as it stands,
/// with escapes decoded, without other variables (`MIM${x}IR_…`), and in
/// every word as the shell splits it, quotes taken off and braces written
/// out (`MIM""IR_…`, `MIMI{R_HOOK_SOCKET,}`). Reading them counts too: a
/// command that only shows them is asked about with the rest. Generous by
/// design; what reaches the names without spelling them (`${!M*}`, a list
/// of all variables) is not found, and the checking hook does not rely on
/// it (`remote_hooks`, finding N3 of the fourth review).
fn names_mimir_variables(text: &str) -> bool {
    let decoded = decode_escapes(text);
    let bare = without_variables(text);
    let both = without_variables(&decoded);
    for form in [text, decoded.as_str(), bare.as_str(), both.as_str()] {
        if form.contains(MIMIR_VARIABLES) {
            return true;
        }
        let strict = lex(form);
        let flat = flatten(form);
        let named = strict
            .segments
            .iter()
            .chain(flat.iter())
            .flat_map(|segment| segment.words.iter().chain(segment.targets.iter()))
            .flat_map(|word| expand_braces(word))
            .any(|word| word.contains(MIMIR_VARIABLES));
        if named {
            return true;
        }
    }
    false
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

/// A text with every `$name`, `${…}` and `$(…)`-less variable taken out, as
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
            Some(first) if first.is_ascii_alphanumeric() || *first == '_' => {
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

/// [`names_ssh_file`] for a text as it stands.
fn as_written_names_ssh_file(text: &str) -> bool {
    let strict = lex(text);
    let flat = flatten(text);
    strict
        .segments
        .iter()
        .chain(flat.iter())
        .flat_map(|segment| segment.words.iter().chain(segment.targets.iter()))
        .any(|word| word_names_ssh_file(word))
        || text.split_whitespace().any(word_names_ssh_file)
}

/// Whether a path (or a pattern of paths, or a glob) names an SSH
/// directory, a private key or a program for keys: the rule of
/// [`names_ssh_file`] for one path as a file tool of an agent gets it
/// (`crate::guard`). The whole path is one word, blanks and all.
pub fn path_names_ssh_files(path: &str) -> bool {
    word_names_ssh_file(path)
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
struct Found {
    refused: bool,
    dangers: Vec<Danger>,
    too_deep: bool,
    /// A program is handed code in its arguments, runs another program
    /// for it, or does more than its name says: never simple.
    inline_code: bool,
    /// How many commands were looked at; beyond [`MAX_STEPS`] the rest is
    /// taken for too deep.
    steps: usize,
}

/// A simple command as it was cut out of a line.
#[derive(Debug, Default, Clone)]
struct Segment {
    words: Vec<String>,
    /// What stands after `>` or `<`.
    targets: Vec<String>,
    /// It reads what a pipe hands it.
    piped: bool,
    /// Its program holds a variable or a glob: what runs cannot be told.
    loose_program: bool,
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
                    end_word(
                        &mut segment,
                        &mut word,
                        &mut has_word,
                        &mut loose,
                        &mut to_target,
                    );
                    to_target = true;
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
                    if !segment.words.is_empty() || !segment.targets.is_empty() {
                        lexed.segments.push(std::mem::take(&mut segment));
                    }
                    segment.piped = piped;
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
                push_word(&mut segment, &mut word, &mut to_target);
                to_target = true;
            }
            ';' | '&' | '|' | '(' | ')' | '`' | '$' | '{' | '}' | '!' | '\n' | '\r' => {
                push_word(&mut segment, &mut word, &mut to_target);
                to_target = false;
                let piped = character == '|' && chars.peek() != Some(&'|');
                if character == '|' && chars.peek() == Some(&'|') {
                    chars.next();
                }
                if !segment.words.is_empty() || !segment.targets.is_empty() {
                    segments.push(std::mem::take(&mut segment));
                }
                segment.piped = piped;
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
    segments
}

/// Words that stand in front of a command without being its program.
const KEYWORDS: [&str; 12] = [
    "{", "}", "!", "if", "then", "else", "elif", "do", "while", "until", "time", "coproc",
];

/// Programs that run the program named in their arguments.
const WRAPPERS: [&str; 39] = [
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
];

/// Shells: they run what they are handed as a command.
pub(crate) const SHELLS: [&str; 9] = [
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
    if segment
        .words
        .iter()
        .chain(segment.targets.iter())
        .any(|word| word_names_ssh_file(word))
    {
        found.refused = true;
    }
    for target in &segment.targets {
        if is_disk_device(target) {
            found.dangers.push(Danger::Pattern(Pattern::DdDevice));
        }
    }
    if segment.piped && runs_shell(&segment.words) {
        found.dangers.push(Danger::Pattern(Pattern::PipeToShell));
    }
    judge_words(&segment.words, own, depth, found);
    // Braces are written out into words of their own before a shell looks
    // for the program: `{rm,-rf,x}` is `rm -rf x`.
    if segment.words.iter().any(|word| word.contains('{')) {
        let written: Vec<String> = segment
            .words
            .iter()
            .flat_map(|word| expand_braces(word))
            .collect();
        if written != segment.words {
            judge_words(&written, own, depth, found);
        }
    }
}

/// Whether the program of these words (after keywords, assignments and
/// wrappers) is a shell that reads its commands from its input, or
/// `source`.
fn runs_shell(words: &[String]) -> bool {
    let Some(start) = program_start(words) else {
        return false;
    };
    let program = base_name(&words[start]);
    if WRAPPERS.contains(&program) {
        return words[start + 1..]
            .iter()
            .enumerate()
            .filter(|(_, word)| !word.starts_with('-'))
            .take(WRAPPED_TRIES)
            .any(|(offset, _)| runs_shell(&words[start + 1 + offset..]));
    }
    (SHELLS.contains(&program) && !has_short_option(&words[start + 1..], 'c'))
        || program == "source"
        || program == "."
}

/// Where the program of a command stands: after keywords and assignments.
fn program_start(words: &[String]) -> Option<usize> {
    words
        .iter()
        .position(|word| !KEYWORDS.contains(&word.as_str()) && !is_assignment(word))
}

/// Looks at the words of one command for dangers.
fn judge_words(words: &[String], own: &[Vec<String>], depth: usize, found: &mut Found) {
    found.steps += 1;
    if depth > MAX_DEPTH || found.steps > MAX_STEPS {
        found.too_deep = true;
        return;
    }
    let Some(start) = program_start(words) else {
        return;
    };
    let words = &words[start..];
    let program = base_name(&words[0]);
    let arguments = &words[1..];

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
    if clears_environment(program, arguments) {
        found.dangers.push(Danger::Pattern(Pattern::MimirVariables));
    }
    if program == "su" || SHELLS.contains(&program) {
        // `bash -c '…'`, `su -c '…'`: the script is a command line of its
        // own.
        if let Some(script) = value_of_short_option(arguments, 'c') {
            judge_nested(script, own, depth, found);
        }
    }
    if WRAPPERS.contains(&program) {
        // A wrapper runs another program: a rule for its name would cover
        // any. The program is one of the next words that is no option;
        // values of options (`-u root`, `timeout 5`) may stand in front of
        // it, any number of them, so each such word is tried.
        found.inline_code = true;
        for (offset, _) in arguments
            .iter()
            .enumerate()
            .filter(|(_, word)| !word.starts_with('-'))
        {
            judge_words(&arguments[offset..], own, depth + 1, found);
        }
    }
    if takes_code(program, arguments) {
        found.inline_code = true;
    }
    match program {
        "rm" => found.dangers.push(Danger::Remove),
        "eval" => judge_nested(&arguments.join(" "), own, depth, found),
        "shred" | "unlink" => found.dangers.push(Danger::Pattern(Pattern::Delete)),
        "find" => {
            if arguments.iter().any(|word| word == "-delete") {
                found.dangers.push(Danger::Pattern(Pattern::Delete));
            }
            for (index, word) in arguments.iter().enumerate() {
                if matches!(word.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir") {
                    judge_words(&arguments[index + 1..], own, depth + 1, found);
                }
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
            // after the host.
            if let Some((_, remote)) = rest.split_first() {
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
/// the host.
fn is_plain_ssh(arguments: &[String]) -> bool {
    let mut index = 0;
    while index < arguments.len() {
        let word = &arguments[index];
        let Some(cluster) = word.strip_prefix('-').filter(|rest| !rest.is_empty()) else {
            return true;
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

/// Whether a word names an SSH directory, a private key or a key program,
/// written out or by a pattern the shell would write out: braces are
/// expanded first (`~/.{ssh,aws}`), and a glob in the place of a name
/// counts as the name it can stand for (`~/.s*h`, `id_*`, `*.p?m`). An
/// extended glob counts as the names it can stand for (`.@(ssh|x)`,
/// `.+(s)h`), and a brace range (`{s..s}`, `{1..9}`) as `*`: it stands for
/// any run of characters it can be written out to.
fn word_names_ssh_file(word: &str) -> bool {
    expand_braces(&ranges_as_wildcards(&extglob_as_braces(word)))
        .iter()
        .any(|written| written_names_ssh_file(written))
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

/// How often extended globs inside each other are written out.
const MAX_EXTGLOB_DEPTH: usize = 8;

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

/// [`word_names_ssh_file`] for one word without braces.
fn written_names_ssh_file(word: &str) -> bool {
    let components: Vec<&str> = word.split('/').collect();
    if components.iter().any(|component| {
        component
            .rsplit(['=', ':', ',', '~'])
            .next()
            .is_some_and(is_ssh_directory)
            || is_ssh_directory(component)
    }) {
        return true;
    }
    if components.windows(2).any(|pair| {
        (pair[0].ends_with("etc") || Glob::of(pair[0]).is_some_and(|glob| glob.is("etc")))
            && (pair[1] == "ssh"
                || Glob::of(pair[1]).is_some_and(|glob| glob.plain() >= 2 && glob.is("ssh")))
    }) {
        return true;
    }
    if names_key_option(word) {
        return true;
    }
    if names_own_directory(&components) {
        return true;
    }
    components
        .iter()
        .flat_map(|component| component.split(['=', ':', ',', '@']))
        .any(names_key)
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
    "$XDG_DATA_HOME",
    "$XDG_STATE_HOME",
    "$XDG_CONFIG_HOME",
    "$XDG_RUNTIME_DIR",
];

/// How many plain characters a glob needs before it is taken for one of
/// Mimir's directories.
const PLAIN_OF_OWN: usize = 4;

/// Whether the parts of a path name a directory of Mimir's, of whichever
/// instance ([`crate::instance`]: the user's own Mimir and one under
/// development guard each other's files as their own): its data (rules, the
/// developer mode, profiles, the audit log), its vault, its record, its
/// runtime directory with the sockets, or its directory on a host. Those
/// decide what a client may do and hold what it must not read, so a command
/// that names them is refused like one that names SSH files. A directory of
/// that name anywhere else (a project) is not meant.
fn names_own_directory(components: &[&str]) -> bool {
    if components
        .iter()
        .any(|name| is_host_directory(name) || instance::is_a_record(name))
    {
        return true;
    }
    components.windows(2).any(|pair| {
        let parent = pair[0].trim_start_matches("${").trim_end_matches('}');
        let below_user_directory = USER_DIRECTORIES.contains(&pair[0])
            || USER_DIRECTORIES.iter().any(|known| known[1..] == *parent)
            // `/run/user/<uid>`.
            || (!pair[0].is_empty() && pair[0].bytes().all(|byte| byte.is_ascii_digit()));
        below_user_directory
            && (instance::is_a_directory(pair[1])
                || is_glob_of_own(pair[1], instance::directory_start()))
    })
}

/// Whether a name is that of the directory of an instance on a host, or a
/// glob for it. A shell takes a hidden name only for a glob that begins
/// with the dot itself.
fn is_host_directory(name: &str) -> bool {
    instance::is_a_host_directory(name)
        || (name.starts_with('.')
            && is_glob_of_own(name, &format!(".{}", instance::directory_start())))
}

/// Whether a name is a glob with enough plain characters that can stand for
/// the directory of production (`start`) or of an instance with a name
/// (`start-…`).
fn is_glob_of_own(name: &str, start: &str) -> bool {
    Glob::of(name).is_some_and(|glob| {
        glob.plain() >= PLAIN_OF_OWN
            && (glob.is(start) || glob.can_stand_for_start(&format!("{start}-")))
    })
}

/// Whether a name is `.ssh`, or a glob with at least two plain characters
/// that can stand for it (`.s*`, `.??h`, `.ssh*`; not `.*`, which a shell
/// takes for every hidden name).
fn is_ssh_directory(name: &str) -> bool {
    name == ".ssh" || Glob::of(name).is_some_and(|glob| glob.plain() >= 2 && glob.is(".ssh"))
}

/// Whether a name is that of a private key or of a program for keys, or a
/// glob with at least three plain characters that can stand for one.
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
    if glob.plain() < 3 {
        return false;
    }
    glob.can_end_with(".pem")
        || glob.can_end_with(".ppk")
        || glob.can_begin_with("ssh_host_")
        || KEY_NAMES.iter().any(|key| {
            glob.is(key)
                || ['.', '-', '_']
                    .iter()
                    .any(|next| glob.can_begin_with(&format!("{key}{next}")))
        })
}

/// The most words the braces of one word are written out to. A word with
/// more is looked at as it stands.
const MAX_BRACE_WORDS: usize = 64;

/// A word as a shell writes out its braces with commas (`a{b,c}d` gives
/// `abd` and `acd`), nested ones too. A word without such braces, or one
/// that would give more than [`MAX_BRACE_WORDS`], comes back alone.
fn expand_braces(word: &str) -> Vec<String> {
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
            return vec![word.to_owned()];
        }
    }
    done
}

/// The first braces of a word that hold a comma at their own depth: what
/// stands before them, their choices, and what stands after.
fn first_braces(word: &str) -> Option<(&str, Vec<&str>, &str)> {
    let bytes = word.as_bytes();
    let mut from = 0;
    while let Some(open) = word[from..].find('{').map(|at| at + from) {
        let mut depth = 0_usize;
        let mut cuts = Vec::new();
        let mut close = None;
        for (at, byte) in bytes.iter().enumerate().skip(open) {
            match byte {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(at);
                        break;
                    }
                }
                b',' if depth == 1 => cuts.push(at),
                _ => {}
            }
        }
        if let (Some(close), false) = (close, cuts.is_empty()) {
            let mut choices = Vec::with_capacity(cuts.len() + 1);
            let mut begin = open + 1;
            for cut in cuts {
                choices.push(&word[begin..cut]);
                begin = cut + 1;
            }
            choices.push(&word[begin..close]);
            return Some((&word[..open], choices, &word[close + 1..]));
        }
        from = open + 1;
    }
    None
}

/// One piece of a glob.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Piece {
    /// This character.
    Plain(char),
    /// Any one character: `?` or a class `[…]`.
    One,
    /// Any run of characters: `*`.
    Many,
}

/// A name with `*`, `?` or `[…]` in it, as a shell matches it against the
/// names of files. Read generously: a class stands for any character.
struct Glob(Vec<Piece>);

impl Glob {
    /// The glob of a name, if the name holds one of `*`, `?` and `[`.
    fn of(name: &str) -> Option<Self> {
        let mut pieces = Vec::new();
        let mut wild = false;
        let mut chars = name.chars().peekable();
        while let Some(character) = chars.next() {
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
                '[' => {
                    // A class up to its `]` ([`class_end`]). Without an end
                    // it is a plain `[`.
                    let rest: Vec<char> = chars.clone().collect();
                    match class_end(&rest) {
                        Some(end) => {
                            wild = true;
                            pieces.push(Piece::One);
                            for _ in 0..=end {
                                chars.next();
                            }
                        }
                        None => pieces.push(Piece::Plain('[')),
                    }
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

    /// Whether it can stand for exactly this name.
    fn is(&self, name: &str) -> bool {
        let name: Vec<char> = name.chars().collect();
        fits(&self.0, &name)
    }

    /// Whether it can stand for a name that begins so, with at least three
    /// plain characters of its own in that beginning, wherever its `*`
    /// stand (`*rs-dev` for `mimir-rs-`; not `*-dev`, which says nothing of
    /// Mimir). The scripts of the checking hook on a host do the same
    /// (`remote_hooks`, `BS`).
    fn can_stand_for_start(&self, start: &str) -> bool {
        let start: Vec<char> = start.chars().collect();
        let end = (start.len(), 3);
        // Where in `start` the pieces so far can end, and with how many
        // plain characters (three count as many).
        let mut reached = std::collections::HashSet::from([(0, 0)]);
        for piece in &self.0 {
            reached = reached
                .iter()
                .flat_map(|&(at, plain)| match piece {
                    Piece::Many => (at..=start.len()).map(|next| (next, plain)).collect(),
                    Piece::One if at < start.len() => vec![(at + 1, plain)],
                    Piece::Plain(own) if start.get(at) == Some(own) => {
                        vec![(at + 1, (plain + 1).min(3))]
                    }
                    _ => Vec::new(),
                })
                .collect();
            if reached.contains(&end) {
                return true;
            }
        }
        false
    }

    /// Whether it can stand for a name that begins so.
    fn can_begin_with(&self, start: &str) -> bool {
        begins(self.0.iter().copied(), start.chars())
    }

    /// Whether it can stand for a name that ends so.
    fn can_end_with(&self, end: &str) -> bool {
        begins(self.0.iter().rev().copied(), end.chars().rev())
    }
}

/// Where the `]` that ends a class stands in what follows its `[`, as a
/// shell reads it: after an optional `!` or `^`, a `]` is a member, not
/// the end (`[]s]`, `[!]x]`); a character class `[:alpha:]`, an
/// equivalence class `[=a=]` and a collating symbol `[.a.]` inside are
/// members as a whole, up to their own `:]`, `=]` or `.]` before any other
/// `]` (`[[:alpha:]]`). `None` without an end. The scripts of the checking
/// hook on a host read a class the same way (`remote_hooks`, `gp`).
fn class_end(rest: &[char]) -> Option<usize> {
    let mut at = usize::from(matches!(rest.first(), Some('!' | '^')));
    if rest.get(at) == Some(&']') {
        at += 1;
    }
    while let Some(&member) = rest.get(at) {
        match member {
            ']' => return Some(at),
            '[' if matches!(rest.get(at + 1), Some(':' | '=' | '.')) => {
                let kind = rest[at + 1];
                let mut close = None;
                let mut inner = at + 2;
                while let Some(&character) = rest.get(inner) {
                    if character == ']' {
                        break;
                    }
                    if character == kind && rest.get(inner + 1) == Some(&']') {
                        close = Some(inner + 1);
                        break;
                    }
                    inner += 1;
                }
                at = close.map_or(at + 1, |close| close + 1);
            }
            _ => at += 1,
        }
    }
    None
}

/// Whether the pieces can stand for exactly these characters.
fn fits(pieces: &[Piece], name: &[char]) -> bool {
    match pieces.split_first() {
        None => name.is_empty(),
        Some((Piece::Many, rest)) => (0..=name.len()).any(|taken| fits(rest, &name[taken..])),
        Some((Piece::One, rest)) => !name.is_empty() && fits(rest, &name[1..]),
        Some((Piece::Plain(plain), rest)) => name.first() == Some(plain) && fits(rest, &name[1..]),
    }
}

/// Whether pieces, read from one end, can stand for a name that has these
/// characters at that end. A `*` stands for the rest of them only after
/// three plain characters have fit: `id_*` begins like `id_rsa`, `*.rs`
/// does not begin like anything in particular.
fn begins(pieces: impl Iterator<Item = Piece>, mut start: impl Iterator<Item = char>) -> bool {
    let mut plain_fit = 0;
    for piece in pieces {
        let Some(wanted) = start.next() else {
            return true;
        };
        match piece {
            Piece::Many => return plain_fit >= 3,
            Piece::One => {}
            Piece::Plain(plain) if plain == wanted => plain_fit += 1,
            Piece::Plain(_) => return false,
        }
    }
    start.next().is_none()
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

/// Whether a word gives a variable its value (`NAME=value`).
fn is_assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    !name.is_empty()
        && name
            .chars()
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
}

/// The name of a program without its directory.
fn base_name(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

/// Whether a short option (alone or in a cluster like `-lc`) is among the
/// words.
fn has_short_option(words: &[String], option: char) -> bool {
    value_of_short_option(words, option).is_some()
        || words
            .iter()
            .any(|word| is_short_cluster(word) && word.ends_with(option))
}

/// The word after a short option, alone or at the end of a cluster.
fn value_of_short_option(words: &[String], option: char) -> Option<&str> {
    let at = words
        .iter()
        .position(|word| is_short_cluster(word) && word[1..].contains(option))?;
    words.get(at + 1).map(String::as_str)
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
