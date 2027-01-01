//! A call that is held instead of asked about in the terminal
//! (`docs/SPEC.md`, "Mimir fragt im eigenen Fenster: halten statt fragen").
//!
//! In a pane of Mimir the checking hook puts its question to the Mimir of the
//! pane and waits: the line it sends ([`Call::hold_line`]), the one line it
//! is answered with ([`Held`]), and what it tells Claude Code where the answer
//! is not a yes ([`held_denial`]) and where it is ([`held_allow`]): the one
//! "allow" there is, for exactly the call that was held and answered.

use serde_json::{json, Map, Value};

use super::{is_call_id, known_rule, Call, Decision, Verdict, MAX_CHECK_LINE};
use crate::command::{self, Ground, HardLimit, Place};

/// The member by which a line of a check says that its call is held: the
/// rule of the question and, where Claude Code gave one, the id of the call.
pub const HOLD: &str = "hold";

/// The variable by which the shell around a checking hook says that this
/// entry holds ([`HOLD_VALUE`]). The shell starts the checker with an empty
/// environment and sets it itself: nothing an agent exports reaches it.
pub const HOLD_VARIABLE: &str = "MIMIR_HOLD";
/// What [`HOLD_VARIABLE`] says in an entry that holds.
pub const HOLD_VALUE: &str = "1";

/// How long the user has to answer a held call, in seconds, from the moment
/// the core has the question.
pub const HOLD_PATIENCE_SECONDS: u64 = 300;
/// For how long the hook tries again while nobody takes its connection at the
/// socket of the pane, or a connection ended without an answer, in seconds: a
/// Mimir that starts anew has an agent wait and not fail.
pub const HOLD_UNREACHED_SECONDS: u64 = 20;
/// How much longer than [`HOLD_PATIENCE_SECONDS`] the hook waits for the
/// answer, in seconds: the core says "time" first.
pub const HOLD_MARGIN_SECONDS: u64 = 4;

// The hook outlasts the core, and trying again never takes longer than
// answering.
const _: () = assert!(HOLD_MARGIN_SECONDS > 0);
const _: () = assert!(HOLD_UNREACHED_SECONDS < HOLD_PATIENCE_SECONDS);

/// Why a held call does not run, as the core and the hook say it: the words
/// of [`Held::No`].
pub const HELD_WHYS: [&str; 14] = [
    // Somebody who may answer said no.
    "refused",
    // Nobody answered in time.
    "time",
    // The rules of the core deny the call.
    "denied",
    // There is a vault and it is not open.
    "vault_locked",
    // The pane is isolated, closed, or not proven.
    "no_pane",
    // More calls are held than may be.
    "busy",
    // The question could not be written into the log.
    "not_logged",
    // The core ended, or let go of the question.
    "gone",
    // The rest is said by the hook alone.
    "mimir_unreachable",
    "mimir_unreadable",
    // Whoever answered cannot be the Mimir of the pane.
    "unproven",
    "too_long",
    "check_failed",
    // The shell around the checker: it did not run or end as it must.
    "checker_failed",
];

/// The answer to a held call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Held {
    /// Somebody who may answer said yes: this call is allowed.
    Yes,
    /// Everything else, with one of [`HELD_WHYS`].
    No(&'static str),
}

impl Held {
    /// A no with this word; a word that is none of [`HELD_WHYS`] is
    /// `check_failed`.
    pub fn no(why: &str) -> Self {
        Held::No(
            HELD_WHYS
                .iter()
                .find(|known| **known == why)
                .copied()
                .unwrap_or("check_failed"),
        )
    }

    /// The one line the socket answers a held call with.
    pub fn answer_line(&self) -> String {
        match self {
            Held::Yes => "yes\n".to_owned(),
            Held::No(why) => format!("no {why}\n"),
        }
    }

    /// An answer as the hook reads it: exactly `yes` or `no <why>` with its
    /// line break, the word one of [`HELD_WHYS`]. `None` for anything else,
    /// also for the answer to a check (`ask unreadable` of a core that does
    /// not hold yet).
    pub fn parse_answer(told: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(told).ok()?;
        let line = text.strip_suffix('\n')?;
        if line == "yes" {
            return Some(Held::Yes);
        }
        let why = line.strip_prefix("no ")?;
        let why = HELD_WHYS.iter().find(|known| **known == why)?;
        Some(Held::No(why))
    }
}

/// What the hook prints for Claude Code where a held call does not run: a
/// denial with a fixed reason that names `why`. Never the text of the call.
pub fn held_denial(why: &str) -> String {
    let Held::No(why) = Held::no(why) else {
        return String::new();
    };
    let output = json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": held_reason(why),
        }
    });
    serde_json::to_string(&output).unwrap_or_default()
}

/// What the hook prints for Claude Code where a held call was answered with
/// a yes: the one "allow" there is, for exactly the call of this run. Nothing
/// is remembered of it, and no later call gets it: each call is a run of the
/// hook of its own.
///
/// It skips Claude Code's own question about this call, in whichever mode
/// the agent runs. A rule of `permissions.deny` still blocks after it, by
/// what the documentation of Claude Code says.
pub fn held_allow() -> String {
    let output = json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "allow",
            "permissionDecisionReason": HELD_ALLOWED,
        }
    });
    serde_json::to_string(&output).unwrap_or_default()
}

/// The reason of [`held_allow`], in fixed words.
pub const HELD_ALLOWED: &str =
    "Mimir held this call, and it was answered with a yes in Mimir.";

/// The rules whose question is kept for the user whoever else may answer
/// held calls: the fixed core, as far as a rule names it.
///
/// - `recursive_root`: `/`, `~` or `$HOME`, recursively.
/// - `delete`: deleting without `rm`, whose target the judge does not read.
/// - What can reach SSH files or Mimir's directories, the vault among them,
///   without naming them: `hidden_glob`, `own_directory`, `variables`,
///   `dot_globs`.
/// - What the fixed core stands on: the files and the variables of the
///   checking hook itself, `hook_files` and `mimir_variables`.
pub const KEPT_RULES: [&str; 8] = [
    "recursive_root",
    "delete",
    "hidden_glob",
    "own_directory",
    "variables",
    "dot_globs",
    "hook_files",
    "mimir_variables",
];

/// The rules that say why a call could not be judged: what it is nobody
/// can say, so it may be the fixed core.
const NOT_JUDGED: [&str; 14] = [
    "unreadable",
    "newer",
    "too_long",
    "rate",
    "late",
    "patterns_unknown",
    "mimir_unreachable",
    "mimir_late",
    "mimir_unreadable",
    "undecided",
    "check_failed",
    "checker_failed",
    "bar",
    "program_unreadable",
];

/// Whether the question about a held call is kept for the user: no AI
/// client may say yes to it for another agent (`docs/SPEC.md`, "Mimir fragt
/// im eigenen Fenster: halten statt fragen", "Alles außer dem festen Kern").
/// The one place that says it. `verdict` is the verdict of the core on the
/// call, `own` the user's own patterns.
///
/// Kept is the fixed core: deleting `/` or `~` and what the judge cannot
/// tell from it (an `rm` that is not proven to stay below the directory the
/// call runs in, or that another program runs; deleting without `rm`), what
/// can reach SSH files or the vault, what the hook itself stands in, and
/// every call that was not judged. Everything else an admitted client may
/// answer.
pub fn kept_for_the_user(call: &Call, own: &[Vec<String>], verdict: &Verdict) -> bool {
    // Only a question with its rule says what the call is.
    if verdict.decision != Decision::Ask
        || KEPT_RULES.contains(&verdict.rule)
        || NOT_JUDGED.contains(&verdict.rule)
    {
        return true;
    }
    // A file tool asks for nothing but rules that are kept: what is left is
    // a command.
    let Some(command) = call.field("command").filter(|_| call.tool == "Bash") else {
        return true;
    };
    let homes = call.homes();
    let ground = Ground {
        place: Place {
            directory: call.directory(),
            homes: &homes,
            hook: call.hook_program(),
        },
        sure: call.directory().is_some(),
    };
    // The first danger names the rule; every other one on the line counts
    // as well.
    command::auto_limits(command, own, &ground)
        .iter()
        .any(|limit| match limit {
            HardLimit::Refused
            | HardLimit::RemoveWide
            | HardLimit::RemoveInCompound
            | HardLimit::OwnNames
            | HardLimit::Unfinished
            | HardLimit::Unread => true,
            HardLimit::Danger(danger) => KEPT_RULES.contains(&danger.word()),
            _ => false,
        })
}

/// The reason Claude is given for a held call that does not run.
pub fn held_reason(why: &str) -> String {
    format!(
        "Mimir blocks this call: it needs a yes in the window of Mimir, and there was none ({why}). Do not look for another way to do it; tell the user."
    )
}

impl Call {
    /// The line by which the hook has this call held, with its line break:
    /// the line of its check in the newest form ([`Call::check_line`],
    /// [`Call::moded_check_line`]) with the member [`HOLD`] beside it. `rule`
    /// is the word of the question, `id` what Claude Code calls the call.
    /// `None` if the call is too large for a line.
    ///
    /// A core that does not hold yet reads it as a check it cannot read and
    /// answers `ask unreadable`, which is no yes.
    pub fn hold_line(
        &self,
        mark: &str,
        mode: Option<&'static str>,
        rule: &str,
        id: Option<&str>,
    ) -> Option<Vec<u8>> {
        let base = match mode {
            Some(mode) => self.moded_check_line(Some(mark), mode),
            None => self.check_line(Some(mark)),
        };
        let text = base.strip_suffix(b"\n").unwrap_or(&base);
        let Ok(Value::Object(mut line)) = serde_json::from_slice::<Value>(text) else {
            return None;
        };
        let mut hold = Map::new();
        hold.insert("rule".to_owned(), Value::from(known_rule(rule)));
        if let Some(id) = id.filter(|id| is_call_id(id)) {
            hold.insert("id".to_owned(), Value::from(id));
        }
        line.insert(HOLD.to_owned(), Value::Object(hold));
        let mut bytes = serde_json::to_vec(&Value::Object(line)).ok()?;
        bytes.push(b'\n');
        (bytes.len() <= MAX_CHECK_LINE + 1).then_some(bytes)
    }
}
