//! A tool call of Claude Code as the checking hook sees it, and the verdict
//! on it (`docs/SPEC.md`, "Hooks prüfen (PreToolUse)"). There is no word for
//! "allow".

use std::fmt;

use serde_json::{json, Map, Value};

use crate::bar;
use crate::command::{self, Reached};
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
/// The name of the working directory of a call among its fields
/// ([`Call::in_directory`]), and of its place in a line
/// ([`Call::check_line`]): `cwd`, as Claude Code calls it in its events.
pub const DIRECTORY: &str = "cwd";
/// The most bytes of a working directory that are taken.
pub const MAX_DIRECTORY: usize = 4096;
/// The most bytes of the input of Claude Code a hook reads; a larger event
/// is asked about.
pub const MAX_INPUT: usize = 8 << 20;
/// Every word a verdict may name as its rule. The first stand for the
/// classes of [`command::judge`]; the others say why a call could not be
/// judged.
pub const RULES: [&str; 32] = [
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
/// them the working directory it runs in, where the event named one
/// ([`Call::in_directory`]). Its [`fmt::Debug`] shows no text.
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

    /// The fields of the tool itself: every field but the working
    /// directory.
    pub fn judged(&self) -> impl Iterator<Item = (&'static str, &str)> + '_ {
        self.fields
            .iter()
            .filter(|(name, _)| *name != DIRECTORY)
            .map(|(name, value)| (*name, value.as_str()))
    }

    /// The line the hook sends for this call, with its line break. The
    /// working directory stands beside the input of the tool, not in it.
    pub fn check_line(&self, mark: Option<&str>) -> Vec<u8> {
        let mut input = Map::new();
        for (name, value) in self.judged() {
            input.insert(name.to_owned(), Value::String(value.to_owned()));
        }
        let mut check = json!({"tool_name": self.tool, "tool_input": input});
        if let (Some(directory), Some(object)) = (self.directory(), check.as_object_mut()) {
            object.insert(DIRECTORY.to_owned(), Value::String(directory.to_owned()));
        }
        let mut line = json!({"v": 1, "check": check});
        if let (Some(mark), Some(object)) = (mark, line.as_object_mut()) {
            object.insert("mark".to_owned(), Value::String(mark.to_owned()));
        }
        let mut bytes = serde_json::to_vec(&line).unwrap_or_default();
        bytes.push(b'\n');
        bytes
    }
}

/// Whether a text can be the working directory of a call: an absolute path
/// of at most [`MAX_DIRECTORY`] bytes without a control character.
pub fn is_directory(directory: &str) -> bool {
    directory.starts_with('/')
        && directory.len() <= MAX_DIRECTORY
        && !directory.chars().any(char::is_control)
}

/// The stricter of two readings of where a tool reaches.
fn stricter(one: Reached, other: Reached) -> Reached {
    match (one, other) {
        (Reached::Refused, _) | (_, Reached::Refused) => Reached::Refused,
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
/// alone).
fn reached_from_directory(call: &Call) -> Reached {
    let directory = call.directory();
    let mut reached = Reached::Nothing;
    if let Some(directory) = directory {
        for (name, value) in call.judged() {
            if matches!(name, "file_path" | "notebook_path" | "path") {
                reached = stricter(reached, command::path_from(directory, value));
            }
        }
    }
    // Where a searching tool looks.
    let root = match (call.field("path"), directory) {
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
    match call.tool {
        "Glob" => {
            if let Some(pattern) = call.field("pattern") {
                reached = stricter(reached, command::path_from(&root, pattern));
            }
        }
        "Grep" => {
            if command::is_user_directory_itself(&root) {
                reached = stricter(reached, Reached::Asks(command::Pattern::OwnDirectory));
            }
            if let Some(glob) = call.field("glob") {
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
    let directory = call.directory();
    // From inside an SSH directory or one of Mimir's every call names what
    // is in it, with a relative word or with none.
    if directory.is_some_and(command::directory_is_protected) {
        return Verdict::deny("ssh_files");
    }
    if call.tool == "Bash" {
        let Some(command) = call.field("command") else {
            return Verdict::ask("unreadable");
        };
        if command.len() > MAX_CHECK_LINE {
            // Not read to its end, but a name written out in it stands:
            // padding never makes a question of a denial.
            return if command::spells_barred_name(command) {
                Verdict::deny("ssh_files")
            } else {
                Verdict::ask("too_long")
            };
        }
        let judgment = command::judge_in(command, own, directory);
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
    let reached = reached_from_directory(call);
    if reached == Reached::Refused
        || call
            .judged()
            .any(|(_, value)| command::path_names_ssh_files(value))
    {
        return Verdict::deny("ssh_files");
    }
    // What can stand for one without naming it is asked about, as in a
    // command.
    if let Some(pattern) = call
        .judged()
        .find_map(|(_, value)| command::path_question(value))
    {
        return Verdict::ask(pattern.word());
    }
    if let Reached::Asks(pattern) = reached {
        return Verdict::ask(pattern.word());
    }
    // A tool that writes, onto a file the hook itself stands in.
    if matches!(call.tool, "Edit" | "Write" | "MultiEdit" | "NotebookEdit")
        && call
            .judged()
            .any(|(_, value)| command::names_hook_file(value))
    {
        return Verdict::ask(command::Pattern::HookFiles.word());
    }
    Verdict::NONE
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
/// - What cannot be read to its end is asked about, and where nobody is there
///   it is no decision: the bar was looked for by the names written out in
///   it.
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
        let barred = if command.len() > MAX_CHECK_LINE {
            bar::spells_a_bar(command, bar)
        } else {
            bar::bars(command, bar)
        };
        if barred {
            return Verdict::deny("bar");
        }
        if command.len() <= MAX_CHECK_LINE {
            let words: Vec<&str> = command::judge_in(command, &[], call.directory())
                .dangers
                .iter()
                .map(command::Danger::word)
                .collect();
            if let Some(rule) = ["hidden_glob", "own_directory", "hook_files"]
                .into_iter()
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
        (Decision::Ask, rule @ ("hidden_glob" | "own_directory" | "hook_files")) => may_reach(rule),
        // Braces beyond counting, in a path.
        (Decision::Ask, "undecided") if autonomous => Verdict::NONE,
        // Every other danger is no decision on such a host, for a path as
        // for a command.
        (Decision::Ask, "other_terminal") => Verdict::NONE,
        // A call that is no call (Bash without its command), one that is too
        // long: a failure, asked about on every host.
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
