//! A tool call of Claude Code as the checking hook sees it, and the verdict
//! on it (`docs/SPEC.md`, "Hooks prüfen (PreToolUse)"). There is no word for
//! "allow".

use std::fmt;

use serde_json::{json, Map, Value};

use crate::bar;
use crate::command::{self, Place, Reached};
use crate::limits::Limit;

/// The tools the hook checks, as Claude Code names them, in the order of
/// the matcher.
pub const TOOLS: [&str; 8] = [
    "Bash",
    "Read",
    "Edit",
    "Write",
    "MultiEdit",
    "NotebookEdit",
    "Glob",
    "Grep",
];

/// The most bytes of one line of a check, without its line break
/// ([`Limit::Length`]).
pub const MAX_CHECK_LINE: usize = Limit::Length.bound();
/// The most bytes of one judged field of a call that are read to their end
/// ([`Limit::Field`]), in the judge and in both scripts of a host.
pub const MAX_FIELD: usize = Limit::Field.bound();
/// The name of the working directory of a call among its fields
/// ([`Call::in_directory`]), and of its place in a line
/// ([`Call::check_line`]): `cwd`, as Claude Code calls it in its events.
pub const DIRECTORY: &str = "cwd";
/// The most bytes of a working directory that are taken.
pub const MAX_DIRECTORY: usize = 4096;
/// The name of the home of the user a call runs as among its fields
/// ([`Call::at_homes`]), and of its place in a line: a list of at most
/// [`MAX_HOMES`] absolute paths (finding J4 of the review of 24 December
/// 2026).
pub const HOME: &str = "home";
/// The most homes a call names: the one the account database has, and
/// what it resolves to where that is another path.
pub const MAX_HOMES: usize = 2;
/// The name, among the fields of a call, of the path the program of the
/// checking hook runs from ([`Call::judged_by`]). It never leaves the
/// hook: the line to Mimir does not carry it.
pub const HOOK_PROGRAM: &str = "hook_program";
/// The version of a line that may carry where the call runs ([`DIRECTORY`],
/// [`HOME`]). A core that reads only version 1 answers `unreadable` to it,
/// and the hook then sends the call once more as version 1, without
/// ([`Call::plain_check_line`]; finding J8).
pub const PLACED_VERSION: u64 = 2;
/// The name, in a line, of the permission mode the agent runs in: one of
/// [`PERMISSION_MODES`]. It is no field of a [`Call`]: no rule sees it, for
/// an agent could say anything there.
pub const PERMISSION_MODE: &str = "permission_mode";
/// The words a line may name as the permission mode: those of Claude Code
/// (`code.claude.com/docs/en/permissions`), and `other` for one that is none
/// of them.
pub const PERMISSION_MODES: [&str; 7] = [
    "default",
    "plan",
    "acceptEdits",
    "auto",
    "dontAsk",
    "bypassPermissions",
    "other",
];
/// The version of a line that names the permission mode. A core that reads
/// less answers `newer` or `unreadable`, and the hook says the call again in
/// the next older form.
pub const MODED_VERSION: u64 = 3;
/// The rule a core answers with to a line of a version above the ones it
/// reads: the hook sends the call again in an older form.
pub const NEWER: &str = "newer";
/// The most bytes of the input of Claude Code a hook reads; a larger event
/// is asked about.
pub const MAX_INPUT: usize = 8 << 20;
/// Every word a verdict may name as its rule. The first stand for the
/// classes of [`command::judge`]; the others say why a call could not be
/// judged.
pub const RULES: [&str; 34] = [
    // Refused: SSH files.
    "ssh_files",
    // The dangers.
    "rm",
    "remote",
    "recursive_root",
    "delete",
    "disk",
    "dd_device",
    "shutdown",
    "fork_bomb",
    "pipe_to_shell",
    "force_push",
    "sudo",
    "mimir_variables",
    // A wildcard behind a dot that can stand for `.ssh`: also by the tiny
    // rule of the scripts on a host, whether Mimir answers or not.
    "hidden_glob",
    // One of Mimir's directories, named in two steps.
    "own_directory",
    // A path put together from a variable.
    "variables",
    // A wildcard is made to stand for dotted names too.
    "dot_globs",
    // Another terminal, or the inside of another process.
    "other_terminal",
    // A file the checking hook itself stands in.
    "hook_files",
    "own",
    // Why a call was not judged, in the core and in the hook.
    "unreadable",
    // A line of a version the core does not read yet ([`NEWER`]).
    "newer",
    "too_long",
    "rate",
    "late",
    // It cannot be said which of the user's own patterns hold
    // ([`crate::access::PatternReading::doubtful`]): any command may be
    // one of them.
    "patterns_unknown",
    "mimir_unreachable",
    "mimir_late",
    "mimir_unreadable",
    // Braces with more words than are looked at, in the core as in the
    // scripts on a host ([`command::Pattern::ManyBraces`]). And: the tiny
    // rule of the scripts cannot decide a call (a variable, a
    // substitution, too long), and whoever listens at the
    // socket said "none": that does not lift the question.
    "undecided",
    "check_failed",
    // The checker of the hook could not run or end as it must (missing,
    // killed, ended with a code other than 0, said nothing or something
    // else): the shell around it asks ([`CHECK_SHELL`]).
    "checker_failed",
    // On the bar list of the host ([`verdict_only_bar`]).
    "bar",
    // The program of the command is not written out
    // ([`command::Pattern::ProgramUnreadable`]).
    "program_unreadable",
];

/// What the hook tells Claude Code. There is no "allow".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Decision {
    /// The call does not run; Claude is told why.
    Deny,
    /// Claude Code asks its user.
    Ask,
    /// No decision: Claude Code's own rules apply.
    None,
}

impl Decision {
    pub fn word(self) -> &'static str {
        match self {
            Decision::Deny => "deny",
            Decision::Ask => "ask",
            Decision::None => "none",
        }
    }

    pub fn from_word(word: &str) -> Option<Self> {
        match word {
            "deny" => Some(Decision::Deny),
            "ask" => Some(Decision::Ask),
            "none" => Some(Decision::None),
            _ => None,
        }
    }
}

/// What Mimir answers to a check: the decision and the rule that made it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Verdict {
    pub decision: Decision,
    /// One of [`RULES`], or `none` for no decision.
    pub rule: &'static str,
}

impl Decision {
    /// How strict it is: a denial above a question above no decision.
    fn strictness(self) -> u8 {
        match self {
            Decision::Deny => 2,
            Decision::Ask => 1,
            Decision::None => 0,
        }
    }
}

impl Verdict {
    /// The stricter of two verdicts on one call; this one where both are
    /// as strict.
    pub fn or_stricter(self, other: Verdict) -> Verdict {
        if other.decision.strictness() > self.decision.strictness() {
            other
        } else {
            self
        }
    }

    /// No decision.
    pub const NONE: Verdict = Verdict {
        decision: Decision::None,
        rule: "none",
    };

    pub fn deny(rule: &str) -> Self {
        Self {
            decision: Decision::Deny,
            rule: known_rule(rule),
        }
    }

    pub fn ask(rule: &str) -> Self {
        Self {
            decision: Decision::Ask,
            rule: known_rule(rule),
        }
    }

    /// The line the socket answers with.
    pub fn answer_line(&self) -> String {
        match self.decision {
            Decision::None => "none\n".to_owned(),
            decision => format!("{} {}\n", decision.word(), self.rule),
        }
    }

    /// An answer as the hook reads it: exactly `deny <rule>`, `ask <rule>`
    /// or `none`, with its line break, the rule one of [`RULES`]. `None`
    /// for anything else.
    pub fn parse_answer(told: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(told).ok()?;
        let line = text.strip_suffix('\n')?;
        if line == "none" {
            return Some(Self::NONE);
        }
        let (word, rule) = line.split_once(' ')?;
        let rule = RULES.iter().find(|known| **known == rule)?;
        match Decision::from_word(word)? {
            Decision::Deny => Some(Self::deny(rule)),
            Decision::Ask => Some(Self::ask(rule)),
            Decision::None => None,
        }
    }
}

/// The rule as one of [`RULES`]; an unknown word is read as `unreadable`.
fn known_rule(rule: &str) -> &'static str {
    RULES
        .iter()
        .find(|known| **known == rule)
        .copied()
        .unwrap_or("unreadable")
}

/// The fields of each tool that are judged, and the only ones that leave
/// the hook.
pub fn judged_fields(tool: &str) -> Option<&'static [&'static str]> {
    Some(match tool {
        "Bash" => &["command"],
        "Read" | "Edit" | "Write" | "MultiEdit" => &["file_path"],
        "NotebookEdit" => &["notebook_path"],
        "Glob" => &["pattern", "path"],
        "Grep" => &["path", "glob"],
        _ => return None,
    })
}

/// A tool call as it is judged: the tool and its judged fields, and behind
/// them where it runs, as far as the hook knows: the working directory the
/// event named ([`Call::in_directory`]) and the home of its user
/// ([`Call::at_homes`]). Its [`fmt::Debug`] shows no text.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Call {
    /// One of [`TOOLS`].
    pub tool: &'static str,
    /// The judged fields that were there, in the order of
    /// [`judged_fields`].
    pub fields: Vec<(&'static str, String)>,
}

impl fmt::Debug for Call {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lengths: Vec<(&str, usize)> = self
            .fields
            .iter()
            .map(|(name, value)| (*name, value.len()))
            .collect();
        formatter
            .debug_struct("Call")
            .field("tool", &self.tool)
            .field("lengths", &lengths)
            .finish()
    }
}

impl Call {
    /// The call as the hook takes it from the input of Claude Code: the
    /// judged fields that are strings, nothing else. `None` for a tool the
    /// hook does not check.
    pub fn from_tool_input(tool: &str, input: &Value) -> Option<Self> {
        let tool = TOOLS.iter().find(|known| **known == tool).copied()?;
        let names = judged_fields(tool)?;
        let fields = names
            .iter()
            .filter_map(|name| {
                let value = input.get(*name)?.as_str()?;
                Some((*name, value.to_owned()))
            })
            .collect();
        Some(Self { tool, fields })
    }

    /// The value of a judged field, if the call has it.
    pub fn field(&self, name: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(field, _)| *field == name)
            .map(|(_, value)| value.as_str())
    }

    /// The call as it runs in this working directory (`cwd` of the event
    /// of Claude Code): relative paths in it are read from there (finding
    /// R3 of the seventh review: `cd ~/.local/share` in one call, and
    /// `cat mimir-rs/…` in the next). Anything that is no absolute path of
    /// plain characters is left out, and the call is judged without it.
    pub fn in_directory(mut self, directory: Option<&str>) -> Self {
        self.fields.retain(|(name, _)| *name != DIRECTORY);
        if let Some(directory) = directory.filter(|directory| is_directory(directory)) {
            self.fields.push((DIRECTORY, directory.to_owned()));
        }
        self
    }

    /// The working directory the call runs in, if it is known.
    pub fn directory(&self) -> Option<&str> {
        self.field(DIRECTORY)
    }

    /// The call as one of the user with these homes: the directory the
    /// account database names, and what it resolves to. The hook knows
    /// them as a fact; a home is not known by how its path is spelled
    /// (finding J4 of the review of 24 December 2026: `/var/home/dev`,
    /// `/srv/agent`). What is no absolute path of plain characters is left
    /// out, and so is all beyond [`MAX_HOMES`].
    pub fn at_homes<'a>(mut self, homes: impl IntoIterator<Item = &'a str>) -> Self {
        self.fields.retain(|(name, _)| *name != HOME);
        let mut taken: Vec<&str> = Vec::new();
        for home in homes {
            if taken.len() < MAX_HOMES && is_directory(home) && !taken.contains(&home) {
                taken.push(home);
            }
        }
        self.fields
            .extend(taken.into_iter().map(|home| (HOME, home.to_owned())));
        self
    }

    /// The homes of the user the call runs as, as far as they are known.
    pub fn homes(&self) -> Vec<&str> {
        self.fields
            .iter()
            .filter(|(name, _)| *name == HOME)
            .map(|(_, home)| home.as_str())
            .collect()
    }

    /// The call as the hook judges it whose program runs from this path:
    /// a call that can change that very file is asked about, wherever it
    /// lies (finding J5 of the review of 24 December 2026). An absolute
    /// path, or nothing.
    pub fn judged_by(mut self, program: Option<&str>) -> Self {
        self.fields.retain(|(name, _)| *name != HOOK_PROGRAM);
        if let Some(program) = program.filter(|program| is_directory(program)) {
            self.fields.push((HOOK_PROGRAM, program.to_owned()));
        }
        self
    }

    /// The path the program of the hook that judges runs from, if it said.
    pub fn hook_program(&self) -> Option<&str> {
        self.field(HOOK_PROGRAM)
    }

    /// The fields of the tool itself: every field but where the call runs
    /// and who judges it.
    pub fn judged(&self) -> impl Iterator<Item = (&'static str, &str)> + '_ {
        self.fields
            .iter()
            .filter(|(name, _)| ![DIRECTORY, HOME, HOOK_PROGRAM].contains(name))
            .map(|(name, value)| (*name, value.as_str()))
    }

    /// Whether the call says where it runs: its line is then one of
    /// [`PLACED_VERSION`].
    pub fn is_placed(&self) -> bool {
        self.fields
            .iter()
            .any(|(name, _)| *name == DIRECTORY || *name == HOME)
    }

    /// The line the hook sends for this call, with its line break. Where
    /// the call runs stands beside the input of the tool, not in it, and
    /// makes the line one of [`PLACED_VERSION`].
    pub fn check_line(&self, mark: Option<&str>) -> Vec<u8> {
        self.line(mark, true, None)
    }

    /// The same with the permission mode the agent runs in, a word of
    /// [`permission_mode`]: a line of [`MODED_VERSION`].
    pub fn moded_check_line(&self, mark: Option<&str>, mode: &'static str) -> Vec<u8> {
        self.line(mark, true, Some(mode))
    }

    /// The line for a core that reads version 1 only: the tool and its
    /// judged fields, nothing of where the call runs. The hook's own
    /// verdict has used that already.
    pub fn plain_check_line(&self, mark: Option<&str>) -> Vec<u8> {
        self.line(mark, false, None)
    }

    fn line(&self, mark: Option<&str>, placed: bool, mode: Option<&'static str>) -> Vec<u8> {
        let mut input = Map::new();
        for (name, value) in self.judged() {
            input.insert(name.to_owned(), Value::String(value.to_owned()));
        }
        let mut check = json!({"tool_name": self.tool, "tool_input": input});
        let placed = placed && self.is_placed();
        if let (true, Some(object)) = (placed, check.as_object_mut()) {
            if let Some(directory) = self.directory() {
                object.insert(DIRECTORY.to_owned(), Value::String(directory.to_owned()));
            }
            let homes = self.homes();
            if !homes.is_empty() {
                object.insert(HOME.to_owned(), json!(homes));
            }
        }
        if let (Some(mode), Some(object)) = (mode, check.as_object_mut()) {
            object.insert(PERMISSION_MODE.to_owned(), Value::from(mode));
        }
        let version = match mode {
            Some(_) => MODED_VERSION,
            None if placed => PLACED_VERSION,
            None => 1,
        };
        let mut line = json!({"v": version, "check": check});
        if let (Some(mark), Some(object)) = (mark, line.as_object_mut()) {
            object.insert("mark".to_owned(), Value::String(mark.to_owned()));
        }
        let mut bytes = serde_json::to_vec(&line).unwrap_or_default();
        bytes.push(b'\n');
        bytes
    }
}

/// The word a line names for what an event of Claude Code says of its
/// permission mode: that word if it is one of [`PERMISSION_MODES`], `other`
/// for another word, `None` where the event says none.
pub fn permission_mode(said: Option<&Value>) -> Option<&'static str> {
    let said = said?.as_str()?;
    if !said.starts_with(|first: char| first.is_ascii_alphabetic()) {
        return None;
    }
    let known = PERMISSION_MODES.into_iter().find(|mode| *mode == said);
    Some(known.unwrap_or("other"))
}

/// Whether a text can be the working directory of a call: an absolute path
/// of at most [`MAX_DIRECTORY`] bytes without a control character.
pub fn is_directory(directory: &str) -> bool {
    directory.starts_with('/')
        && directory.len() <= MAX_DIRECTORY
        && !directory.chars().any(char::is_control)
}

/// The questions that are a denial where nobody is there to answer
/// ([`verdict_only_bar`]), the strongest first. The scripts of the checking
/// hook on a host return what they found in this order as well (`RK`).
const REACHES: [command::Pattern; 4] = [
    command::Pattern::HiddenGlob,
    command::Pattern::OwnDirectory,
    command::Pattern::HookFiles,
    // From then on a plain `*` can be `.ssh` (finding L3 of the third
    // review of the judge, 24 December 2026).
    command::Pattern::DotGlobs,
];

/// The question a call is asked, of all that were found for it: one of
/// [`REACHES`] before any other, whichever field or reading it came from.
/// Otherwise "not read to its end" in one field stood in front of "can
/// reach SSH files" in another, and on a host that decides only its bar
/// list and has nobody to answer the first is no decision (finding K4 of
/// the review of the second pass, 24 December 2026).
fn foremost(asked: &[command::Pattern]) -> Option<command::Pattern> {
    REACHES
        .into_iter()
        .find(|pattern| asked.contains(pattern))
        .or_else(|| asked.first().copied())
}

/// The stricter of two readings of where a tool reaches.
fn stricter(one: Reached, other: Reached) -> Reached {
    match (one, other) {
        (Reached::Refused, _) | (_, Reached::Refused) => Reached::Refused,
        (Reached::Asks(first), Reached::Asks(second)) => {
            Reached::Asks(foremost(&[first, second]).unwrap_or(first))
        }
        (Reached::Asks(pattern), _) | (_, Reached::Asks(pattern)) => Reached::Asks(pattern),
        _ => Reached::Nothing,
    }
}

/// Where a file tool reaches beyond what each of its fields says by
/// itself: a relative path is read from the working directory of the call,
/// the pattern of Glob and the glob of Grep from the directory the tool is
/// told to look in (its `path`, else the working directory), and Grep,
/// which searches a whole tree, is asked about where that directory is one
/// of the user's data itself (finding R3 of the seventh review: `path` and
/// `pattern` named Mimir's directory in two fields, and each was read
/// alone). `fields` are the judged fields and `directory` the working
/// directory, each with the home of the user written as `~`; `homes` is
/// that home as the account database has it.
fn reached_from_directory(
    tool: &str,
    fields: &[(&str, String)],
    directory: Option<&str>,
    homes: &[&str],
) -> Reached {
    let field = |wanted: &str| {
        fields
            .iter()
            .find(|(name, _)| *name == wanted)
            .map(|(_, value)| value.as_str())
    };
    let mut reached = Reached::Nothing;
    if let Some(directory) = directory {
        for (name, value) in fields {
            if matches!(*name, "file_path" | "notebook_path" | "path") {
                reached = stricter(reached, command::path_from(directory, value));
            }
        }
    }
    // Where a searching tool looks.
    let root = match (field("path"), directory) {
        (Some(path), Some(directory)) if !path.starts_with(['/', '~']) => {
            Some(format!("{directory}/{path}"))
        }
        (Some(path), _) => Some(path.to_owned()),
        (None, Some(directory)) => Some(directory.to_owned()),
        (None, None) => None,
    };
    let Some(root) = root else {
        return reached;
    };
    match tool {
        "Glob" => {
            if let Some(pattern) = field("pattern") {
                reached = stricter(reached, command::path_from(&root, pattern));
            }
        }
        "Grep" => {
            if command::holds_protected_files(&root, homes) {
                reached = stricter(reached, Reached::Asks(command::Pattern::OwnDirectory));
            }
            if let Some(glob) = field("glob") {
                reached = stricter(reached, command::path_from(&root, glob));
            }
        }
        _ => {}
    }
    reached
}

/// The verdict on a call, by the rules of the core. `own` are the user's
/// own dangerous patterns.
pub fn verdict(call: &Call, own: &[Vec<String>]) -> Verdict {
    let homes = call.homes();
    let hook = call
        .hook_program()
        .map(|program| command::at_home(program, &homes));
    let place = Place {
        directory: call.directory(),
        homes: &homes,
        hook: call.hook_program(),
    };
    // The home is known for what it is wherever it lies: written as `~`,
    // every rule reads it (finding J4 of the review of 24 December 2026).
    let at_home = call
        .directory()
        .map(|directory| command::at_home(directory, &homes));
    let directory = at_home.as_deref();
    // From inside an SSH directory or one of Mimir's every call names what
    // is in it, with a relative word or with none.
    if directory.is_some_and(command::directory_is_protected) {
        return Verdict::deny("ssh_files");
    }
    if call.tool == "Bash" && call.field("command").is_none() {
        return Verdict::ask("unreadable");
    }
    // One bound for every judged field, the same in both scripts of a host
    // ([`Limit::Field`]). Not read to its end, but a name written out in it
    // stands: padding never makes a question of a denial.
    if call.judged().any(|(_, value)| value.len() > MAX_FIELD) {
        return if call
            .judged()
            .any(|(_, value)| command::too_long_names_barred(value))
        {
            Verdict::deny("ssh_files")
        } else {
            Verdict::ask("too_long")
        };
    }
    if call.tool == "Bash" {
        let Some(command) = call.field("command") else {
            return Verdict::ask("unreadable");
        };
        let judgment = command::judge_at(command, own, &place);
        if judgment.refused {
            return Verdict::deny("ssh_files");
        }
        return match judgment.dangers.first() {
            Some(danger) => Verdict::ask(danger.word()),
            None => Verdict::NONE,
        };
    }
    // The file tools: a path, a pattern of paths or a glob that names SSH
    // files is denied; what the tool would read or write is not looked at.
    // Each field as it stands, and with the home written as `~`.
    let written: Vec<(&str, String)> = call
        .judged()
        .map(|(name, value)| (name, command::at_home(value, &homes)))
        .collect();
    let values = || {
        call.judged()
            .map(|(_, value)| value)
            .chain(written.iter().map(|(_, value)| value.as_str()))
    };
    let reached = reached_from_directory(call.tool, &written, directory, &homes);
    if reached == Reached::Refused || values().any(command::path_names_ssh_files) {
        return Verdict::deny("ssh_files");
    }
    // What can stand for one without naming it is asked about, as in a
    // command.
    let mut asked: Vec<command::Pattern> = values().filter_map(command::path_question).collect();
    if let Reached::Asks(pattern) = reached {
        asked.push(pattern);
    }
    // A tool that writes, onto a file the hook itself stands in.
    if matches!(call.tool, "Edit" | "Write" | "MultiEdit" | "NotebookEdit")
        && values().any(|value| command::names_hook_file_of(value, hook.as_deref()))
    {
        asked.push(command::Pattern::HookFiles);
    }
    match foremost(&asked) {
        Some(pattern) => Verdict::ask(pattern.word()),
        None => Verdict::NONE,
    }
}

/// The verdict on a call on a host whose hook decides nothing but its bar
/// list (`docs/SPEC.md`, "Was der prüfende Hook auf einem Host tut").
///
/// - What names SSH files or Mimir's directories is denied, as in [`verdict`].
/// - A command on the bar list is denied.
/// - What can stand for such files without naming them (a wildcard behind a
///   dot, Mimir's directory in two steps), and what can change a file the
///   hook itself stands in (without which the bar list holds nothing), is
///   asked about; where nobody is there to answer (`autonomous`) it is
///   denied: this protection does not depend on the mode.
/// - A command whose program is not written out
///   ([`command::Pattern::ProgramUnreadable`]) is denied: the bar list
///   compares names, and there is none to compare.
/// - A field that is too long to be read ([`MAX_FIELD`]) is denied where no
///   barred name is written out in it: never "no decision".
/// - Braces beyond counting are asked about, and where nobody is there
///   they are no decision: the bar was looked for by the names written out.
/// - Everything else is no decision, every other danger too.
pub fn verdict_only_bar(call: &Call, bar: &[Vec<String>], autonomous: bool) -> Verdict {
    let may_reach = |rule: &str| {
        if autonomous {
            Verdict::deny(rule)
        } else {
            Verdict::ask(rule)
        }
    };
    let usual = verdict(call, &[]);
    if usual.decision == Decision::Deny {
        return usual;
    }
    if let Some(command) = call.field("command") {
        let barred = if command.len() > MAX_FIELD {
            bar::spells_a_bar(command, bar)
        } else {
            bar::bars(command, bar)
        };
        if barred {
            return Verdict::deny("bar");
        }
        if command.len() <= MAX_FIELD {
            let homes = call.homes();
            let place = Place {
                directory: call.directory(),
                homes: &homes,
                hook: call.hook_program(),
            };
            let words: Vec<&str> = command::judge_at(command, &[], &place)
                .dangers
                .iter()
                .map(command::Danger::word)
                .collect();
            if words.contains(&"program_unreadable") {
                return Verdict::deny("program_unreadable");
            }
            if let Some(rule) = REACHES
                .into_iter()
                .map(command::Pattern::word)
                .find(|rule| words.contains(rule))
            {
                return may_reach(rule);
            }
            if words.contains(&"undecided") {
                return if autonomous {
                    Verdict::NONE
                } else {
                    Verdict::ask("undecided")
                };
            }
            return Verdict::NONE;
        }
    }
    match (usual.decision, usual.rule) {
        (Decision::Ask, rule @ ("hidden_glob" | "own_directory" | "hook_files" | "dot_globs")) => {
            may_reach(rule)
        }
        // Too long to be read, and no barred name written out in it.
        (Decision::Ask, "too_long") => Verdict::deny("too_long"),
        // Braces beyond counting, in a path.
        (Decision::Ask, "undecided") if autonomous => Verdict::NONE,
        // Every other danger is no decision on such a host, for a path as
        // for a command.
        (Decision::Ask, "other_terminal") => Verdict::NONE,
        // A call that is no call (Bash without its command): a failure,
        // asked about on every host.
        _ => usual,
    }
}

/// The reason Claude is given, in fixed words with the rule.
pub fn reason(verdict: &Verdict) -> String {
    match verdict.decision {
        Decision::Deny if verdict.rule == "bar" => format!(
            "Mimir blocks this call: the user bars this kind of command on this host (rule {}). Do not look for another way to do it; tell the user.",
            verdict.rule
        ),
        Decision::Deny if verdict.rule == "hook_files" => format!(
            "Mimir blocks this call: it can change the settings or the program of the checking hook (rule {}). Do not look for another way to do it; tell the user.",
            verdict.rule
        ),
        Decision::Deny if verdict.rule == "program_unreadable" => format!(
            "Mimir blocks this call: it cannot tell which program this command runs (rule {}). Write the name of the program out plainly: no variable, wildcard, brace, backslash or substitution in it.",
            verdict.rule
        ),
        Decision::Deny if verdict.rule == "too_long" => format!(
            "Mimir blocks this call: it is too long to be read (rule {}). Split it into shorter commands, or tell the user.",
            verdict.rule
        ),
        Decision::Deny if verdict.rule != "ssh_files" => format!(
            "Mimir blocks this call: it can reach SSH files or directories of Mimir (rule {}). Write the path out, or tell the user.",
            verdict.rule
        ),
        Decision::Deny => format!(
            "Mimir blocks this call: it names SSH keys or SSH directories (rule {}). Do not look for another way to reach them; tell the user.",
            verdict.rule
        ),
        Decision::Ask => format!(
            "Mimir asks the user to confirm this call (rule {}).",
            verdict.rule
        ),
        Decision::None => String::new(),
    }
}

/// What the hook prints for Claude Code: the JSON of a decision, or
/// nothing for no decision.
pub fn hook_output(verdict: &Verdict) -> Option<String> {
    if verdict.decision == Decision::None {
        return None;
    }
    let output = json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": verdict.decision.word(),
            "permissionDecisionReason": reason(verdict),
        }
    });
    serde_json::to_string(&output).ok()
}
