//! A tool call of Claude Code as the checking hook sees it, and the verdict
//! on it (`docs/SPEC.md`, "Hooks prüfen (PreToolUse)"). There is no word for
//! "allow".

use std::fmt;

use serde_json::{json, Map, Value};

use crate::bar;
use crate::command::{self, Place, Reached};
use crate::limits::Limit;

mod held;
mod judging;

pub use held::{
    held_allow, held_denial, held_reason, is_field_name, kept_for_the_user, unshown_fields, Held,
    HoldWords, ASKS, FIELDS_OF_NO_EFFECT, HELD_ALLOWED, HELD_WHYS, HOLD, HOLD_MARGIN_SECONDS,
    HOLD_PATIENCE_SECONDS, HOLD_UNREACHED_SECONDS, HOLD_VALUE, HOLD_VARIABLE, KEPT, KEPT_RULES,
    MAX_FIELD_NAME, MAX_MORE, MORE, NOTED, OTHER_FIELDS,
};
pub use judging::{auto_leaves_out, verdict, verdict_only_bar};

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
/// The version of a line that names its call ([`ABOUT_CALL`], beside the mark),
/// so that the core knows of which call it still awaits the last word of a hook
/// (finding L1 of the review of `0f95595d..bd596304`). It may name the
/// permission mode as well. Only the Mimir of the pane gets one; one of before
/// answers `newer`.
pub const NAMED_VERSION: u64 = 4;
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

/// **The owner's switch, off until he says otherwise** (finding M1 of the
/// second review of auto mode, 30 December 2026; `docs/SPEC.md`, "Automodus
/// eines Panes", "Hooks"; the question is in `docs/BLOCKED.md`): whether the
/// checking hooks leave their questions about `rm` and about another machine
/// out for an agent in a pane in auto mode.
///
/// - `false`: every hook asks as it did before there was auto mode. On this
///   machine its own verdict stands whatever the socket says (finding Q1 of
///   the sixth review), and Mimir says the word `auto` to nobody.
/// - `true`: the word counts, bounded by what the gate checks (auto mode, and
///   that neither the shell nor the call has left the directory auto mode
///   began in) and on this machine by what `mimir_hook` checks itself as well
///   (the hard list, and who answers).
///
/// It holds for the hooks on a host too. There the scripts ask about `rm` and
/// other machines only because Mimir says so, but the pane is known by its
/// mark alone, which a program of the same user on the host can read out of
/// another pane; on this machine the line of parents of the caller is held
/// against it.
///
/// Switching it on is this one line. Both ways are tested whatever it says.
pub const HOOKS_FOLLOW_AUTO_MODE: bool = false;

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

    /// No decision, where the rules would ask and the user has the pane of
    /// the agent in auto mode (`docs/SPEC.md`, "Automodus eines Panes",
    /// "Hooks"). Never an "allow": Claude Code's own rules apply.
    pub const AUTO: Verdict = Verdict {
        decision: Decision::None,
        rule: "pane_auto",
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

    /// The line the socket of this machine answers with. A question that is
    /// left out for auto mode has a word of its own, `auto`: the hook here
    /// holds its own question against any `none`
    /// (`mimir_hook::check`), and one of before does not read the word and
    /// asks.
    pub fn answer_line(&self) -> String {
        match self.decision {
            Decision::None if *self == Self::AUTO => "auto\n".to_owned(),
            Decision::None => "none\n".to_owned(),
            decision => format!("{} {}\n", decision.word(), self.rule),
        }
    }

    /// The line the scripts on a host are answered with. They ask about
    /// `rm` and other machines only because Mimir says so, so "no decision"
    /// is enough for them, in whichever version they are.
    pub fn host_answer_line(&self) -> String {
        match self.decision {
            Decision::None => Self::NONE.answer_line(),
            _ => self.answer_line(),
        }
    }

    /// An answer as the hook reads it: exactly `deny <rule>`, `ask <rule>`,
    /// `none` or `auto`, with its line break, the rule one of [`RULES`].
    /// `None` for anything else.
    pub fn parse_answer(told: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(told).ok()?;
        let line = text.strip_suffix('\n')?;
        if line == "none" {
            return Some(Self::NONE);
        }
        if line == "auto" {
            return Some(Self::AUTO);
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
        self.line(mark, true, None, None)
    }

    /// The same for the Mimir of the pane, with the id Claude Code gave the
    /// call and the permission mode, if the event names one: a line of
    /// [`NAMED_VERSION`].
    pub fn named_check_line(
        &self,
        mark: Option<&str>,
        mode: Option<&'static str>,
        id: &str,
    ) -> Vec<u8> {
        self.line(mark, true, mode, Some(id))
    }

    /// The same with the permission mode the agent runs in, a word of
    /// [`permission_mode`]: a line of [`MODED_VERSION`].
    pub fn moded_check_line(&self, mark: Option<&str>, mode: &'static str) -> Vec<u8> {
        self.line(mark, true, Some(mode), None)
    }

    /// The line for a core that reads version 1 only: the tool and its
    /// judged fields, nothing of where the call runs. The hook's own
    /// verdict has used that already.
    pub fn plain_check_line(&self, mark: Option<&str>) -> Vec<u8> {
        self.line(mark, false, None, None)
    }

    fn line(
        &self,
        mark: Option<&str>,
        placed: bool,
        mode: Option<&'static str>,
        id: Option<&str>,
    ) -> Vec<u8> {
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
        let version = match (id, mode) {
            (Some(_), _) => NAMED_VERSION,
            (None, Some(_)) => MODED_VERSION,
            (None, None) if placed => PLACED_VERSION,
            (None, None) => 1,
        };
        let mut line = json!({"v": version, "check": check});
        if let (Some(mark), Some(object)) = (mark, line.as_object_mut()) {
            object.insert("mark".to_owned(), Value::String(mark.to_owned()));
        }
        if let (Some(id), Some(object)) = (id, line.as_object_mut()) {
            object.insert(ABOUT_CALL.to_owned(), Value::String(id.to_owned()));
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

/// The member by which a line says that the checking hook has Claude Code
/// ask its user ([`asked_line`]).
pub const ASKED: &str = "asked";
/// The member of that line with the id of the call, where the hook knows it.
pub const ABOUT_CALL: &str = "call";

/// The line by which the checking hook tells the Mimir of its pane that its
/// last word on a call is a question, by whichever way it came to it
/// (`docs/SPEC.md`, "Der Agent fragt gerade selbst etwas"): the mark of the
/// pane, the word of the rule and the id Claude Code gave the call, with its
/// line break. Nothing else of the call.
///
/// The id makes the question one of that call: what another hook says of it
/// does not take it back (finding M1 of the review of `9d07e04f..0f95595d`). A
/// Mimir of before reads no line with an id, and takes it for a lost one: then
/// every pane there asks its user.
pub fn asked_line(mark: &str, rule: &str, call: Option<&str>) -> Vec<u8> {
    let mut line = json!({"v": 1, "asked": known_rule(rule), "mark": mark});
    if let Some(call) = call {
        line[ABOUT_CALL] = json!(call);
    }
    let mut bytes = serde_json::to_vec(&line).unwrap_or_default();
    bytes.push(b'\n');
    bytes
}

/// The member by which a line says that the checking hook asks nothing about
/// a call ([`settled_line`]), with the id of that call.
pub const SETTLED: &str = "settled";

/// The line by which the checking hook of this machine tells the Mimir of its
/// pane that its last word on a call is no question: whatever Claude Code
/// asks about that call, it asks for itself. The mark of the pane and the id
/// Claude Code gave the call, with its line break.
pub fn settled_line(mark: &str, call: &str) -> Vec<u8> {
    let line = json!({"v": 1, "settled": call, "mark": mark});
    let mut bytes = serde_json::to_vec(&line).unwrap_or_default();
    bytes.push(b'\n');
    bytes
}

/// Whether a text is an id of a call as Claude Code gives them: 1 to 64
/// letters, digits, `_` and `-`.
pub fn is_call_id(text: &str) -> bool {
    (1..=64).contains(&text.len())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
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
