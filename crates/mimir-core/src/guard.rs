//! The checking hook of Claude Code (`docs/SPEC.md`, "Hooks prüfen
//! (PreToolUse)"): what Mimir answers when a hook of `PreToolUse` in a
//! pane asks it about a tool call before it runs.
//!
//! # One rule, in the core
//!
//! The verdict comes from the rules the core has for `run_command`
//! ([`mimir_judge::command`]): a command that names SSH files is **denied**, one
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
//! with only the fields that are judged ([`Call`]). Where the hook knows
//! where the call runs, the line is one of version 2 and says so beside
//! `tool_input`: the directory (`"cwd":"/home/dev/project"`) and the home
//! of the user as the account database of that machine has it
//! (`"home":["/home/dev"]`, two paths where it resolves to another one).
//! A line of a version above 2 is answered with `ask newer`, and a hook
//! that gets `unreadable` or `newer` for a line of version 2 sends the call
//! once more as version 1 (finding J8 of the review of 24 December 2026:
//! a new hook beside an older Mimir asked about every call). It is read
//! strictly
//! ([`read_check_line`]): anything that is not exactly such a line is
//! asked about. The answer is one line of fixed words ([`Verdict`]):
//! `deny <rule>`, `ask <rule>` or `none`.
//!
//! Nothing here keeps the text of a call: it is judged in memory and
//! dropped. The `Debug` of a call shows lengths only.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use mimir_proto::{PaneId, PermissionMode};
use serde_json::{Map, Value};

use crate::access::PatternReading;
use crate::claude_hooks::EditError;
use crate::pane_mark::PaneMark;

mod own_rules;

pub use own_rules::{
    listed as rules_listed, remove_own_deny_rules, Before as RulesBefore, Why as RulesKeptWhy,
    Without as RulesWithout,
};

pub use mimir_judge::call::{
    asked_line, auto_leaves_out, held_denial, held_reason, hook_output, is_call_id, is_directory,
    judged_fields, reason, settled_line, verdict, verdict_only_bar, Call, Decision, Held, Verdict,
    ABOUT_CALL, ASKED, DIRECTORY, HELD_WHYS, HOLD, HOLD_MARGIN_SECONDS, HOLD_PATIENCE_SECONDS,
    HOLD_UNREACHED_SECONDS, HOLD_VALUE, HOLD_VARIABLE, HOME, HOOKS_FOLLOW_AUTO_MODE,
    MAX_CHECK_LINE, MAX_FIELD, MAX_HOMES, MAX_INPUT, MODED_VERSION, NAMED_VERSION, NEWER,
    PERMISSION_MODE, PLACED_VERSION, RULES, SETTLED, TOOLS,
};

mod holding;

pub use holding::{
    hold_check_prefix, hold_check_shell, read_hold_line, HoldLine, HoldRead, HOLD_DEADLINE_SECONDS,
    HOLD_HOOK_TIMEOUT,
};

/// The matcher of the group of the checking hook: letters and `|` only,
/// which Claude Code reads as an exact list of tools.
pub const MATCHER: &str = "Bash|Read|Edit|Write|MultiEdit|NotebookEdit|Glob|Grep";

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
/// which asks.
///
/// Where `/bin/sh` is bash it also takes functions from the environment
/// (`BASH_FUNC_printf%%`), and one of the name of a word used here would
/// be called in its place (finding Q3 of the sixth review). The rule for
/// every word of this shell (finding R19 of the seventh review): a command
/// here is a reserved word (`if`, `then`, `else`, `fi`, `case`, `esac`,
/// `{`, `}`), a special builtin (`set`, `unset`, `exit`, `:`), which a
/// shell called `sh` never looks up among functions, a path that begins
/// with `/`, or `printf`, and `printf` only behind `unset -f printf`, whose
/// name is an identifier for every bash. Nothing else: no `[`, no `test`,
/// no `echo`, no `command`. Whether a file is there is asked by opening it
/// for a group of commands (`{ :; } <file`), which fails without ending
/// the shell. `tests/check_shell.rs` holds every bare word of the text to
/// this list.
///
/// Options of the shell that the environment can switch on in bash
/// (`SHELLOPTS=errexit`, `nounset`, `noglob`) are switched off by the first
/// word: with `errexit` a checker that failed ended the shell before it
/// had asked.
///
/// What the variables do to this shell before its first word it cannot
/// undo: `LD_PRELOAD`, `SHELLOPTS=noexec` with bash, and `BASH_ENV` where
/// `/bin/sh` or the shell Claude Code runs it with reads it. Commands that
/// set them ask ([`crate::command::Pattern::MimirVariables`]).
///
/// One line is a decision, two are none: Claude Code cannot read them as
/// one JSON text and lets the call go on. So output with a line break in it
/// asks, whatever its lines say (finding Q11 of the sixth review).
///
/// No single quote and no exclamation mark: one word in single quotes for
/// any shell.
pub const CHECK_SHELL: &str = r#"set +efu; unset -f printf; T=/usr/bin/timeout; if { :; } 2>/dev/null <"$T"; then :; else T=/bin/timeout; fi; if { :; } 2>/dev/null <"$T"; then set -- "$T" -k 2 5 "$@"; fi; E=/usr/bin/env; if { :; } 2>/dev/null <"$E"; then :; else E=/bin/env; fi; unset LD_PRELOAD LD_LIBRARY_PATH LD_AUDIT; o=$("$E" -i PATH=/usr/bin:/bin ${MIMIR_HOOK_SOCKET+"MIMIR_HOOK_SOCKET=$MIMIR_HOOK_SOCKET"} ${MIMIR_PANE_MARK+"MIMIR_PANE_MARK=$MIMIR_PANE_MARK"} "$@" 2>/dev/null); c=$?; N=$(printf "\nx"); N=${N%x}; case "$c:$o" in *"$N"*) ;; "0:none") exit 0;; "0:{\"hookSpecificOutput\":"*) printf "%s\n" "$o"; exit 0;; esac; printf "%s\n" "{\"hookSpecificOutput\":{\"hookEventName\":\"PreToolUse\",\"permissionDecision\":\"ask\",\"permissionDecisionReason\":\"Mimir asks the user to confirm this call (rule checker_failed).\"}}"; exit 0"#;

/// The shell around the checking hook on 24 December 2026, which asked for
/// its files with `[`: no bash takes a function of that name away by
/// `unset -f` where it holds the name for no identifier (as bash 4 does
/// when it is called `sh`), and then a function `[` from the environment
/// of the agent answered in its place (finding R19 of the seventh review).
/// An entry with it is still Mimir's (a removal takes it, a setup replaces
/// it), never "checking on".
pub const BRACKET_CHECK_SHELL: &str = r#"unset -f printf [ 2>/dev/null; T=/usr/bin/timeout; [ -x "$T" ] || T=/bin/timeout; if [ -x "$T" ]; then set -- "$T" -k 2 5 "$@"; fi; E=/usr/bin/env; [ -x "$E" ] || E=/bin/env; unset LD_PRELOAD LD_LIBRARY_PATH LD_AUDIT; o=$("$E" -i PATH=/usr/bin:/bin ${MIMIR_HOOK_SOCKET+"MIMIR_HOOK_SOCKET=$MIMIR_HOOK_SOCKET"} ${MIMIR_PANE_MARK+"MIMIR_PANE_MARK=$MIMIR_PANE_MARK"} "$@" 2>/dev/null); c=$?; N=$(printf "\nx"); N=${N%x}; case "$c:$o" in *"$N"*) ;; "0:none") exit 0;; "0:{\"hookSpecificOutput\":"*) printf "%s\n" "$o"; exit 0;; esac; printf "%s\n" "{\"hookSpecificOutput\":{\"hookEventName\":\"PreToolUse\",\"permissionDecision\":\"ask\",\"permissionDecisionReason\":\"Mimir asks the user to confirm this call (rule checker_failed).\"}}"; exit 0"#;

/// The shell around the checking hook on 23 December 2026, which took its
/// own words for the shell's: where `/bin/sh` is bash, a function `printf`
/// in the environment of the agent silenced it, a denial too. An entry with
/// it is still Mimir's (a removal takes it, a setup replaces it), never
/// "checking on".
pub const TRUSTING_CHECK_SHELL: &str = r#"T=/usr/bin/timeout; [ -x "$T" ] || T=/bin/timeout; if [ -x "$T" ]; then set -- "$T" -k 2 5 "$@"; fi; E=/usr/bin/env; [ -x "$E" ] || E=/bin/env; unset LD_PRELOAD LD_LIBRARY_PATH LD_AUDIT; o=$("$E" -i PATH=/usr/bin:/bin ${MIMIR_HOOK_SOCKET+"MIMIR_HOOK_SOCKET=$MIMIR_HOOK_SOCKET"} ${MIMIR_PANE_MARK+"MIMIR_PANE_MARK=$MIMIR_PANE_MARK"} "$@" 2>/dev/null); c=$?; case "$c:$o" in "0:none") exit 0;; "0:{\"hookSpecificOutput\":"*) printf "%s\n" "$o"; exit 0;; esac; printf "%s\n" "{\"hookSpecificOutput\":{\"hookEventName\":\"PreToolUse\",\"permissionDecision\":\"ask\",\"permissionDecisionReason\":\"Mimir asks the user to confirm this call (rule checker_failed).\"}}"; exit 0"#;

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
pub fn former_check_prefixes(name: &str) -> [String; 4] {
    [
        format!(
            "/bin/sh -c {} {name} ",
            crate::claude_hooks::shell_word(BRACKET_CHECK_SHELL)
        ),
        format!(
            "/bin/sh -c {} {name} ",
            crate::claude_hooks::shell_word(TRUSTING_CHECK_SHELL)
        ),
        format!(
            "/bin/sh -c {} {name} ",
            crate::claude_hooks::shell_word(INHERITING_CHECK_SHELL)
        ),
        previous_check_prefix(name),
    ]
}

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

/// What a line on the socket of the hooks is, for the checking part.
#[derive(Debug)]
pub enum CheckLine {
    /// No check: a line of an event, or no JSON object with `check`. The
    /// reading of events takes it.
    NotACheck,
    /// A check, read whole. A mark that is no mark makes no pane; the call
    /// is judged all the same.
    /// `mode`: the permission mode the hook says the agent runs in. Data: it
    /// goes to the window and the record, never into a verdict.
    Check {
        mark: Option<PaneMark>,
        call: Call,
        mode: Option<PermissionMode>,
        /// What Claude Code calls the call, in the one form ([`is_call_id`]).
        /// `None` from a hook of before, and from the scripts of a host.
        id: Option<String>,
    },
    /// A check that is not exactly as the hook sends one: the answer.
    Unreadable(Verdict),
}

/// Reads a line (without its line break) as a check. Strict: the version
/// 1, [`PLACED_VERSION`], [`MODED_VERSION`] or [`NAMED_VERSION`], at most a mark
/// besides, the tool one of
/// [`TOOLS`], its input an object of only its judged fields, each a string
/// without a NUL, Bash with its command, and at most where the call runs
/// besides: its working directory (`cwd`, an absolute path; finding R3 of
/// the seventh review) and the homes of its user (`home`, a list of one or
/// two absolute paths; finding J4 of the review of 24 December 2026). A line
/// of [`MODED_VERSION`] names the permission mode of the agent, a word of
/// [`PermissionMode`]; one of [`NAMED_VERSION`] the id of the call, and the
/// mode if there is one; no other line names either.
/// Anything else that names `check` is [`Verdict::ask`] with `unreadable`;
/// a version above the ones read here with [`NEWER`], so that a newer hook
/// can say it again in an older form; a line longer than
/// [`MAX_CHECK_LINE`] with `too_long`.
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
    let version = match fields.remove("v").and_then(|v| v.as_u64()) {
        Some(version @ 1..=NAMED_VERSION) => version,
        Some(version) if version > NAMED_VERSION => {
            return CheckLine::Unreadable(Verdict::ask(NEWER));
        }
        _ => return unreadable,
    };
    let id = match fields.remove(ABOUT_CALL) {
        Some(Value::String(id)) if version == NAMED_VERSION && is_call_id(&id) => Some(id),
        None if version != NAMED_VERSION => None,
        _ => return unreadable,
    };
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
    // The working directory of the call, where the hook knows it: beside
    // the input of the tool, an absolute path or nothing.
    let directory = match check.remove(DIRECTORY) {
        Some(Value::String(directory)) if is_directory(&directory) => Some(directory),
        Some(_) => return unreadable,
        None => None,
    };
    // The homes of the user the call runs as, where the hook knows them.
    let homes: Vec<String> = match check.remove(HOME) {
        Some(Value::Array(homes)) if (1..=MAX_HOMES).contains(&homes.len()) => {
            let mut taken = Vec::new();
            for home in homes {
                match home {
                    Value::String(home) if is_directory(&home) => taken.push(home),
                    _ => return unreadable,
                }
            }
            taken
        }
        Some(_) => return unreadable,
        None => Vec::new(),
    };
    let may_name = version == MODED_VERSION || version == NAMED_VERSION;
    let said = may_name.then(|| check.remove(PERMISSION_MODE)).flatten();
    let mode = match said {
        Some(said) => match said.as_str().and_then(PermissionMode::from_word) {
            Some(mode) => Some(mode),
            None => return unreadable,
        },
        None if version == MODED_VERSION => return unreadable,
        None => None,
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
        }
        .in_directory(directory.as_deref())
        .at_homes(homes.iter().map(String::as_str)),
        mode,
        id,
    }
}

/// The most bytes of a line that says the hook asked ([`read_asked_line`]):
/// a mark, a word of a rule and the few bytes around them.
const MAX_ASKED_LINE: usize = 256;

/// What the checking hook says once its last word on a call is a question
/// ([`asked_line`]): the pane it is about, by its mark, and the rule.
#[derive(Debug)]
pub struct AskedLine {
    /// `None` for a mark that is none: no pane is found for the line.
    pub mark: Option<PaneMark>,
    /// One of [`RULES`].
    pub rule: &'static str,
    /// The id of the call, in the one form ([`is_call_id`]). `None` from a hook
    /// of before, and from one that could not read which call it was.
    pub call: Option<String>,
}

/// Reads a line (without its line break) as the word of the checking hook
/// that it has Claude Code ask its user (`docs/SPEC.md`, "Der Agent fragt
/// gerade selbst etwas"; finding M1 of the review of `d5067bfd..52146341`).
/// Strict: version 1, the member [`ASKED`] with a rule of [`RULES`], at most
/// a mark and the id of the call besides, and nothing else. `None` for every other line; the
/// readers of checks and of events take it then.
///
/// Whoever can write to the socket can send such a line. All it does is have
/// Mimir ask its user once more: it never lets anything through.
pub fn read_asked_line(line: &[u8]) -> Option<AskedLine> {
    if line.len() > MAX_ASKED_LINE {
        return None;
    }
    let Ok(Value::Object(mut fields)) = serde_json::from_slice::<Value>(line) else {
        return None;
    };
    let Some(Value::String(rule)) = fields.remove(ASKED) else {
        return None;
    };
    let rule = RULES.iter().find(|known| **known == rule).copied()?;
    if fields.remove("v").and_then(|v| v.as_u64()) != Some(1) {
        return None;
    }
    let mark = match fields.remove("mark") {
        Some(Value::String(mark)) => PaneMark::parse(&mark),
        Some(_) => return None,
        None => None,
    };
    let call = match fields.remove(ABOUT_CALL) {
        Some(Value::String(call)) if is_call_id(&call) => Some(call),
        Some(_) => return None,
        None => None,
    };
    fields.is_empty().then_some(AskedLine { mark, rule, call })
}

/// What the checking hook of this machine says once its last word on a call
/// is no question ([`settled_line`]).
#[derive(Debug)]
pub struct SettledLine {
    /// `None` for a mark that is none: no pane is found for the line.
    pub mark: Option<PaneMark>,
    /// The id of the call, in the one form ([`is_call_id`]).
    pub call: String,
}

/// Reads a line (without its line break) as the word of the checking hook
/// that it asks nothing about a call (`docs/SPEC.md`, "Der Agent fragt gerade
/// selbst etwas"). As strict as [`read_asked_line`].
///
/// A program that runs in the pane can send one, and has the core take a
/// question of the hook for the agent's own if it knows the id of the call: no
/// more than by ending the hook itself. The mark of the question, which the
/// verdict of the core or the other last word sets, is not touched by it, and a
/// call any hook asked about is not settled by it, before or after
/// (`core::checked_calls`).
pub fn read_settled_line(line: &[u8]) -> Option<SettledLine> {
    if line.len() > MAX_ASKED_LINE {
        return None;
    }
    let Ok(Value::Object(mut fields)) = serde_json::from_slice::<Value>(line) else {
        return None;
    };
    let Some(Value::String(call)) = fields.remove(SETTLED) else {
        return None;
    };
    if !is_call_id(&call) || fields.remove("v").and_then(|v| v.as_u64()) != Some(1) {
        return None;
    }
    let Some(Value::String(mark)) = fields.remove("mark") else {
        return None;
    };
    let mark = PaneMark::parse(&mark);
    fields.is_empty().then_some(SettledLine { mark, call })
}

/// Whether a line too long to be read begins the way a check does.
fn is_check_start(line: &[u8]) -> bool {
    let start = &line[..line.len().min(256)];
    start.windows(8).any(|window| window == b"\"check\":")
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

/// [`verdict_on`] for an agent in a pane the user has in auto mode: where
/// that leaves the question out ([`auto_leaves_out`]), [`Verdict::AUTO`]. Not
/// where it cannot be said which of the user's patterns hold.
pub fn verdict_in_auto(call: &Call, reading: &PatternReading) -> Verdict {
    let verdict = verdict_on(call, reading);
    let patterns = reading.patterns.iter();
    let own: Vec<Vec<String>> = patterns.map(|own| own.words.clone()).collect();
    if !reading.doubtful && auto_leaves_out(call, &own, &verdict) {
        Verdict::AUTO
    } else {
        verdict
    }
}

/// [`verdict_in_auto`] away from the runtime, within `patience`, as
/// [`verdict_within`].
pub async fn auto_verdict_within(
    call: Call,
    reading: PatternReading,
    patience: Duration,
) -> Verdict {
    let work = tokio::task::spawn_blocking(move || verdict_in_auto(&call, &reading));
    match tokio::time::timeout(patience, work).await {
        Ok(Ok(verdict)) => verdict,
        _ => Verdict::ask("late"),
    }
}

/// [`verdict_on`] for a call that is held, with whether its question is
/// kept for the user ([`mimir_judge::call::kept_for_the_user`]): always
/// where it cannot be said which of the user's patterns hold.
pub fn held_on(call: &Call, reading: &PatternReading) -> (Verdict, bool) {
    let verdict = verdict_on(call, reading);
    let patterns = reading.patterns.iter();
    let own: Vec<Vec<String>> = patterns.map(|own| own.words.clone()).collect();
    let kept = reading.doubtful || mimir_judge::call::kept_for_the_user(call, &own, &verdict);
    (verdict, kept)
}

/// [`held_on`] away from the runtime, within `patience`: a verdict that
/// takes longer is "ask" (`late`), and kept for the user.
pub async fn held_within(
    call: Call,
    reading: PatternReading,
    patience: Duration,
) -> (Verdict, bool) {
    let work = tokio::task::spawn_blocking(move || held_on(&call, &reading));
    match tokio::time::timeout(patience, work).await {
        Ok(Ok(held)) => held,
        _ => (Verdict::ask("late"), true),
    }
}

/// [`verdict_only_bar`] away from the runtime, within `patience`, as
/// [`verdict_within`].
pub async fn only_bar_within(
    call: Call,
    bar: Vec<Vec<String>>,
    autonomous: bool,
    patience: Duration,
) -> Verdict {
    let work = tokio::task::spawn_blocking(move || verdict_only_bar(&call, &bar, autonomous));
    match tokio::time::timeout(patience, work).await {
        Ok(Ok(verdict)) => verdict,
        _ => Verdict::ask("late"),
    }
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
    use crate::command;

    #[test]
    fn every_rule_word_of_the_judgment_is_a_rule() {
        for pattern in command::Pattern::ALL {
            assert!(RULES.contains(&pattern.word()), "{}", pattern.word());
        }
        for danger in [command::Danger::Remove, command::Danger::Remote] {
            assert!(RULES.contains(&danger.word()));
        }
        assert!(RULES.contains(&command::Danger::Own(Vec::new()).word()));
        assert_eq!(Verdict::ask("bogus").rule, "unreadable");
    }
}
