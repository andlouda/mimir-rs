//! The checking hook of Claude Code (`docs/SPEC.md`, "Hooks prüfen
//! (PreToolUse)"): what Mimir answers when a hook of `PreToolUse` in a
//! pane asks it about a tool call before it runs.
//!
//! # One rule, in the core
//!
//! The verdict comes from the rules the core has for `run_command`
//! ([`crate::command`]): a command that names SSH files is **denied**, one
//! with a danger (`rm`, another machine, the fixed patterns, the user's
//! own) is **asked** about, and everything else gets **no decision**, so
//! that Claude Code's own rules apply. The file tools are denied on a path
//! that names SSH files. There is no word for "allow": the hook only ever
//! makes Claude Code stricter.
//!
//! # The line and the answer
//!
//! The hook (the script Mimir writes on a host, or `mimir-hook check` here)
//! sends one line to the socket of the hooks:
//!
//! ```text
//! {"v":1,"mark":"<mark of the pane>","check":{"tool_name":"Bash","tool_input":{"command":"…"}}}
//! ```
//!
//! with only the fields that are judged ([`Call`]). It is read strictly
//! ([`read_check_line`]): anything that is not exactly such a line is
//! asked about. The answer is one line of fixed words ([`Verdict`]):
//! `deny <rule>`, `ask <rule>` or `none`.
//!
//! Nothing here keeps the text of a call: it is judged in memory and
//! dropped. The [`fmt::Debug`] of a call shows lengths only.

use std::collections::HashMap;
use std::fmt;
use std::time::{Duration, Instant};

use mimir_proto::PaneId;
use serde_json::{json, Map, Value};

use crate::access::PatternReading;
use crate::claude_hooks::EditError;
use crate::command;
use crate::pane_mark::PaneMark;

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

/// The matcher of the group of the checking hook: letters and `|` only,
/// which Claude Code reads as an exact list of tools.
pub const MATCHER: &str = "Bash|Read|Edit|Write|MultiEdit|NotebookEdit|Glob|Grep";

/// The most bytes of one line of a check, without its line break.
pub const MAX_CHECK_LINE: usize = 64 * 1024;
/// The most bytes of the input of Claude Code a hook reads; a larger event
/// is asked about.
pub const MAX_INPUT: usize = 8 << 20;
/// How many checks one pane gets in a second; beyond them "ask".
pub const MAX_CHECKS_PER_SECOND: u32 = 20;
/// How long the core takes for a verdict at most; beyond it "ask".
pub const JUDGE_PATIENCE: Duration = Duration::from_secs(1);
/// The timeout of the checking entry in the settings, in seconds. Claude
/// Code kills a hook at its timeout and lets the call go on, so it lies
/// well above the latest end of the checker under [`CHECK_SHELL`]
/// ([`CHECK_DEADLINE_SECONDS`] and [`CHECK_KILL_AFTER_SECONDS`]): the shell
/// always answers first.
pub const HOOK_TIMEOUT: u64 = 15;
/// How long the hook waits for the answer of Mimir, in milliseconds.
pub const ANSWER_PATIENCE_MS: u64 = 2500;
/// How long the checker runs at most, in seconds: its own `alarm`, armed as
/// the very first statement of the script (before any module is loaded;
/// `mimir-hook check` counts from the start of its `main`).
pub const HOOK_PATIENCE_SECONDS: u64 = 3;
/// After how many seconds the shell around the checker ([`CHECK_SHELL`])
/// has `timeout` end a checker that has not ended (`TERM`): the bound that
/// also holds while an interpreter is still starting on a loaded host,
/// before its own `alarm` is armed. It stands in the shell as the duration
/// of `timeout`.
pub const CHECK_DEADLINE_SECONDS: u64 = 5;
/// How long after its `TERM` `timeout` sends `KILL` to a checker that is
/// still there (`timeout -k`).
pub const CHECK_KILL_AFTER_SECONDS: u64 = 2;

// The checker bounds itself before `timeout` ends it, and `timeout` has
// ended it, `KILL` included, with room to spare before Claude Code kills
// the hook (and lets the call go on).
const _: () = assert!(HOOK_PATIENCE_SECONDS < CHECK_DEADLINE_SECONDS);
const _: () = assert!(CHECK_DEADLINE_SECONDS + CHECK_KILL_AFTER_SECONDS + 5 <= HOOK_TIMEOUT);

/// The shell around every checking hook, on a host and on this machine
/// (`docs/SPEC.md`, "Hooks prüfen (PreToolUse)", "Wenn der Prüfer
/// scheitert"): `/bin/sh -c` runs it with a name for `$0` and the checker
/// with its words after it.
///
/// Claude Code lets a call go on when its hook ends with a code other than
/// 0 or 2 (a missing interpreter is 127, a killed one 128 and more), when
/// it prints nothing, and when it runs past the timeout of its entry; 2
/// blocks with the error output as reason. So the checker itself never ends
/// the run: it prints exactly one line, `none` for no decision or the JSON
/// of a decision, and the shell hands Claude Code that JSON, nothing for
/// `none`, and for every other ending (a code other than 0, no output, any
/// other output) the fixed "ask" with the rule `checker_failed`. The shell
/// always ends with 0.
///
/// The deadline: where the host has `timeout` at `/usr/bin/timeout` or
/// `/bin/timeout` (coreutils or busybox; never looked up on `PATH`, which an
/// agent can change), the checker runs under it: `TERM` after
/// [`CHECK_DEADLINE_SECONDS`], `KILL` after [`CHECK_KILL_AFTER_SECONDS`]
/// more (coreutils sends both to a process group of its own that holds the
/// checker and whatever it started). A checker ended so ends with a code
/// other than 0 (124 or 128 and more) and so as "ask". The shell starts
/// nothing in the background and waits for nothing but the checker: no
/// process of the shell outlives the hook, and a checker that ends at once
/// is not held up. Without `timeout` the checker's own `alarm` is the only
/// bound (`docs/SPEC.md`, "Wenn der Prüfer hängt").
///
/// The environment: an agent can start another one with variables that
/// make the interpreter of the checker load the agent's code (`PERL5LIB`,
/// `PERL5OPT`, `LD_PRELOAD`; finding P7 of the fifth review). So `env -i`
/// starts the checker (and `timeout`) with nothing but a fixed `PATH` and
/// Mimir's two variables, each only if it is set, and the three variables
/// of the dynamic linker are gone before `env` itself starts. `env` is
/// taken from its two fixed places; without it the checker does not run,
/// which asks. What the variables do to this shell before its first word
/// (`LD_PRELOAD`, and `BASH_ENV` where `/bin/sh` or the shell Claude Code
/// runs it with reads it) it cannot undo: commands that set them ask
/// ([`crate::command::Pattern::MimirVariables`]).
///
/// No single quote and no exclamation mark: one word in single quotes for
/// any shell.
pub const CHECK_SHELL: &str = r#"T=/usr/bin/timeout; [ -x "$T" ] || T=/bin/timeout; if [ -x "$T" ]; then set -- "$T" -k 2 5 "$@"; fi; E=/usr/bin/env; [ -x "$E" ] || E=/bin/env; unset LD_PRELOAD LD_LIBRARY_PATH LD_AUDIT; o=$("$E" -i PATH=/usr/bin:/bin ${MIMIR_HOOK_SOCKET+"MIMIR_HOOK_SOCKET=$MIMIR_HOOK_SOCKET"} ${MIMIR_PANE_MARK+"MIMIR_PANE_MARK=$MIMIR_PANE_MARK"} "$@" 2>/dev/null); c=$?; case "$c:$o" in "0:none") exit 0;; "0:{\"hookSpecificOutput\":"*) printf "%s\n" "$o"; exit 0;; esac; printf "%s\n" "{\"hookSpecificOutput\":{\"hookEventName\":\"PreToolUse\",\"permissionDecision\":\"ask\",\"permissionDecisionReason\":\"Mimir asks the user to confirm this call (rule checker_failed).\"}}"; exit 0"#;

/// The shell around the checking hook until 23 December 2026, which handed
/// the checker the environment of the agent. An entry with it is still
/// Mimir's (a removal takes it, a setup replaces it), never "checking on".
pub const INHERITING_CHECK_SHELL: &str = r#"T=/usr/bin/timeout; [ -x "$T" ] || T=/bin/timeout; if [ -x "$T" ]; then o=$("$T" -k 2 5 "$@" 2>/dev/null); else o=$("$@" 2>/dev/null); fi; c=$?; case "$c:$o" in "0:none") exit 0;; "0:{\"hookSpecificOutput\":"*) printf "%s\n" "$o"; exit 0;; esac; printf "%s\n" "{\"hookSpecificOutput\":{\"hookEventName\":\"PreToolUse\",\"permissionDecision\":\"ask\",\"permissionDecisionReason\":\"Mimir asks the user to confirm this call (rule checker_failed).\"}}"; exit 0"#;

/// The shell around the checking hook from the morning of 22 December 2026
/// until the deadline came: without it, a checker that hung (an interpreter
/// still starting on a loaded host, before its own `alarm`) ran into the
/// timeout of Claude Code, which then let the call go on. An entry with it
/// is still Mimir's (a removal takes it, a setup replaces it), never
/// "checking on".
pub const PREVIOUS_CHECK_SHELL: &str = r#"o=$("$@" 2>/dev/null); c=$?; case "$c:$o" in "0:none") exit 0;; "0:{\"hookSpecificOutput\":"*) printf "%s\n" "$o"; exit 0;; esac; printf "%s\n" "{\"hookSpecificOutput\":{\"hookEventName\":\"PreToolUse\",\"permissionDecision\":\"ask\",\"permissionDecisionReason\":\"Mimir asks the user to confirm this call (rule checker_failed).\"}}"; exit 0"#;

/// What every checking hook starts with: the shell of [`CHECK_SHELL`] and
/// the name it gets as `$0` (`mimir-check` on a host, `mimir-hook-check`
/// on this machine). The checker and its words follow.
pub fn check_prefix(name: &str) -> String {
    format!(
        "/bin/sh -c {} {name} ",
        crate::claude_hooks::shell_word(CHECK_SHELL)
    )
}

/// What a checking hook started with behind [`PREVIOUS_CHECK_SHELL`].
pub fn previous_check_prefix(name: &str) -> String {
    format!(
        "/bin/sh -c {} {name} ",
        crate::claude_hooks::shell_word(PREVIOUS_CHECK_SHELL)
    )
}

/// What a checking hook started with behind each shell of before, the
/// newest first: such an entry is Mimir's (a removal takes it, a setup
/// replaces it), and never counts as checking.
pub fn former_check_prefixes(name: &str) -> [String; 2] {
    [
        format!(
            "/bin/sh -c {} {name} ",
            crate::claude_hooks::shell_word(INHERITING_CHECK_SHELL)
        ),
        previous_check_prefix(name),
    ]
}

/// Every word a verdict may name as its rule. The first stand for the
/// classes of [`command::judge`]; the others say why a call could not be
/// judged.
pub const RULES: [&str; 26] = [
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
    // The tiny rule of the scripts on a host cannot decide a call (a
    // variable, a substitution, too long), and whoever listens at the
    // socket said "none": that does not lift the question.
    "undecided",
    "check_failed",
    // The checker of the hook could not run or end as it must (missing,
    // killed, ended with a code other than 0, said nothing or something
    // else): the shell around it asks ([`CHECK_SHELL`]).
    "checker_failed",
];

/// The rules for `permissions.deny` that come with the setup of checking:
/// reading and changing SSH directories and key files, for Claude Code's
/// own tools (`Edit` covers Write, MultiEdit and NotebookEdit).
pub const DENY_RULES: [&str; 16] = [
    "Read(~/.ssh/**)",
    "Edit(~/.ssh/**)",
    "Read(//etc/ssh/**)",
    "Edit(//etc/ssh/**)",
    "Read(**/id_rsa*)",
    "Edit(**/id_rsa*)",
    "Read(**/id_dsa*)",
    "Edit(**/id_dsa*)",
    "Read(**/id_ecdsa*)",
    "Edit(**/id_ecdsa*)",
    "Read(**/id_ed25519*)",
    "Edit(**/id_ed25519*)",
    "Read(**/*.pem)",
    "Edit(**/*.pem)",
    "Read(**/*.ppk)",
    "Edit(**/*.ppk)",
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

impl Verdict {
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

/// A tool call as it is judged: the tool and its judged fields. Its
/// [`fmt::Debug`] shows no text.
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

    /// The line the hook sends for this call, with its line break.
    pub fn check_line(&self, mark: Option<&str>) -> Vec<u8> {
        let mut input = Map::new();
        for (name, value) in &self.fields {
            input.insert((*name).to_owned(), Value::String(value.clone()));
        }
        let mut line = json!({
            "v": 1,
            "check": {"tool_name": self.tool, "tool_input": input},
        });
        if let (Some(mark), Some(object)) = (mark, line.as_object_mut()) {
            object.insert("mark".to_owned(), Value::String(mark.to_owned()));
        }
        let mut bytes = serde_json::to_vec(&line).unwrap_or_default();
        bytes.push(b'\n');
        bytes
    }
}

/// What a line on the socket of the hooks is, for the checking part.
#[derive(Debug)]
pub enum CheckLine {
    /// No check: a line of an event, or no JSON object with `check`. The
    /// reading of events takes it.
    NotACheck,
    /// A check, read whole. A mark that is no mark makes no pane; the call
    /// is judged all the same.
    Check { mark: Option<PaneMark>, call: Call },
    /// A check that is not exactly as the hook sends one: the answer.
    Unreadable(Verdict),
}

/// Reads a line (without its line break) as a check. Strict: the version
/// 1, at most a mark besides, the tool one of [`TOOLS`], its input an
/// object of only its judged fields, each a string without a NUL, Bash with
/// its command. Anything else that names `check` is [`Verdict::ask`] with
/// `unreadable`; a line longer than [`MAX_CHECK_LINE`] with `too_long`.
pub fn read_check_line(line: &[u8]) -> CheckLine {
    let unreadable = CheckLine::Unreadable(Verdict::ask("unreadable"));
    let Ok(Value::Object(mut fields)) = serde_json::from_slice::<Value>(line) else {
        // Too long to be read as a check is still a check if it says so.
        if line.len() > MAX_CHECK_LINE && is_check_start(line) {
            return CheckLine::Unreadable(Verdict::ask("too_long"));
        }
        return CheckLine::NotACheck;
    };
    let Some(check) = fields.remove("check") else {
        return CheckLine::NotACheck;
    };
    if line.len() > MAX_CHECK_LINE {
        return CheckLine::Unreadable(Verdict::ask("too_long"));
    }
    if fields.remove("v").and_then(|v| v.as_u64()) != Some(1) {
        return unreadable;
    }
    let mark = match fields.remove("mark") {
        Some(Value::String(mark)) => PaneMark::parse(&mark),
        Some(_) => return unreadable,
        None => None,
    };
    if !fields.is_empty() {
        return unreadable;
    }
    let Value::Object(mut check) = check else {
        return unreadable;
    };
    let tool = match check.remove("tool_name") {
        Some(Value::String(tool)) => tool,
        _ => return unreadable,
    };
    let Some(tool) = TOOLS.iter().find(|known| **known == tool).copied() else {
        return unreadable;
    };
    let Some(Value::Object(input)) = check.remove("tool_input") else {
        return unreadable;
    };
    if !check.is_empty() {
        return unreadable;
    }
    let names = judged_fields(tool).unwrap_or(&[]);
    let mut taken = Vec::new();
    for (name, value) in input {
        let Some(name) = names.iter().find(|known| **known == name).copied() else {
            return unreadable;
        };
        let Value::String(value) = value else {
            return unreadable;
        };
        if value.contains('\0') {
            return unreadable;
        }
        taken.push((name, value));
    }
    // In the order of the judged fields, as the hook builds the call.
    taken.sort_by_key(|(name, _)| names.iter().position(|known| known == name));
    if tool == "Bash" && !taken.iter().any(|(name, _)| *name == "command") {
        return unreadable;
    }
    CheckLine::Check {
        mark,
        call: Call {
            tool,
            fields: taken,
        },
    }
}

/// Whether a line too long to be read begins the way a check does.
fn is_check_start(line: &[u8]) -> bool {
    let start = &line[..line.len().min(256)];
    start.windows(8).any(|window| window == b"\"check\":")
}

/// The verdict on a call, by the rules of the core. `own` are the user's
/// own dangerous patterns.
pub fn verdict(call: &Call, own: &[Vec<String>]) -> Verdict {
    if call.tool == "Bash" {
        let Some(command) = call.field("command") else {
            return Verdict::ask("unreadable");
        };
        if command.len() > MAX_CHECK_LINE {
            return Verdict::ask("too_long");
        }
        let judgment = command::judge(command, own);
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
    if call
        .fields
        .iter()
        .any(|(_, value)| command::path_names_ssh_files(value))
    {
        return Verdict::deny("ssh_files");
    }
    // A wildcard behind a dot that can stand for `.ssh` without naming it:
    // asked about, as in a command.
    if call
        .fields
        .iter()
        .any(|(_, value)| command::path_has_hidden_glob(value))
    {
        return Verdict::ask(command::Pattern::HiddenGlob.word());
    }
    Verdict::NONE
}

/// The verdict on a call by the user's own patterns as they were read
/// ([`crate::access::read_patterns`]). Where it cannot be said which
/// patterns hold ([`PatternReading::doubtful`]), a command any pattern
/// might have named is asked about (`patterns_unknown`) instead of getting
/// no decision: the same as the gate does for `run_command` (third review,
/// finding M4). A denial or a question for a danger stays as it is; the
/// file tools are not judged by patterns.
pub fn verdict_on(call: &Call, reading: &PatternReading) -> Verdict {
    let own: Vec<Vec<String>> = reading
        .patterns
        .iter()
        .map(|own| own.words.clone())
        .collect();
    let judged = verdict(call, &own);
    if reading.doubtful && call.tool == "Bash" && judged.decision == Decision::None {
        return Verdict::ask("patterns_unknown");
    }
    judged
}

/// [`verdict_on`] away from the runtime, within `patience`: a verdict that
/// takes longer is "ask" (`late`). The call is dropped with the work. It
/// takes the whole reading of the patterns, so that whether it can be said
/// which hold cannot be left behind on the way.
pub async fn verdict_within(call: Call, reading: PatternReading, patience: Duration) -> Verdict {
    let work = tokio::task::spawn_blocking(move || verdict_on(&call, &reading));
    match tokio::time::timeout(patience, work).await {
        Ok(Ok(verdict)) => verdict,
        _ => Verdict::ask("late"),
    }
}

/// The reason Claude is given, in fixed words with the rule.
pub fn reason(verdict: &Verdict) -> String {
    match verdict.decision {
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

/// Counts the checks of each pane in a second. Lines that name no pane
/// share one count.
#[derive(Debug, Default)]
pub struct CheckRate {
    counts: HashMap<Option<PaneId>, (Instant, u32)>,
}

impl CheckRate {
    /// Whether one more check of this pane may be judged now.
    pub fn take(&mut self, pane: Option<PaneId>, now: Instant) -> bool {
        // Old seconds go, so that the map stays as small as the panes.
        if self.counts.len() > 256 {
            self.counts.retain(|_, (since, _)| {
                now.checked_duration_since(*since)
                    .is_none_or(|age| age < Duration::from_secs(1))
            });
        }
        let (since, taken) = self.counts.entry(pane).or_insert((now, 0));
        if now
            .checked_duration_since(*since)
            .is_some_and(|age| age >= Duration::from_secs(1))
        {
            *since = now;
            *taken = 0;
        }
        if *taken >= MAX_CHECKS_PER_SECOND {
            return false;
        }
        *taken += 1;
        true
    }
}

/// Whether `permissions` has every one of [`DENY_RULES`] in its `deny`.
pub fn has_deny_rules(permissions: &Value) -> bool {
    let Some(deny) = permissions.get("deny").and_then(Value::as_array) else {
        return false;
    };
    DENY_RULES
        .iter()
        .all(|rule| deny.iter().any(|one| one.as_str() == Some(rule)))
}

/// `permissions` with each of [`DENY_RULES`] that is missing added at the
/// end of `deny`; nothing else changes. `Null` (no member) becomes an
/// object with only them. Permissions of another shape are not touched.
pub fn add_deny_rules(permissions: &Value) -> Result<Value, EditError> {
    let mut new = if permissions.is_null() {
        Value::Object(Map::new())
    } else {
        permissions.clone()
    };
    let object = new.as_object_mut().ok_or(EditError::NotEditable)?;
    let deny = object
        .entry("deny".to_owned())
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or(EditError::NotEditable)?;
    for rule in DENY_RULES {
        if !deny.iter().any(|one| one.as_str() == Some(rule)) {
            deny.push(Value::from(rule));
        }
    }
    Ok(new)
}

/// `permissions` without [`DENY_RULES`]: a `deny` left empty goes, and so
/// does an object left empty (`Null`). Permissions of another shape stay
/// as they are.
pub fn remove_deny_rules(permissions: &Value) -> Value {
    let mut new = permissions.clone();
    let Some(object) = new.as_object_mut() else {
        return new;
    };
    let emptied = match object.get_mut("deny").and_then(Value::as_array_mut) {
        Some(deny) => {
            let before = deny.len();
            deny.retain(|one| !one.as_str().is_some_and(|rule| DENY_RULES.contains(&rule)));
            deny.len() != before && deny.is_empty()
        }
        None => false,
    };
    if emptied {
        object.remove("deny");
    }
    if object.is_empty() {
        return Value::Null;
    }
    new
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_rule_word_of_the_judgment_is_a_rule() {
        for pattern in command::Pattern::ALL {
            assert!(RULES.contains(&pattern.word()), "{}", pattern.word());
        }
        for danger in [command::Danger::Remove, command::Danger::Remote] {
            assert!(RULES.contains(&danger.word()));
        }
        assert!(RULES.contains(&command::Danger::Own(Vec::new()).word()));
        assert_eq!(known_rule("bogus"), "unreadable");
    }
}
