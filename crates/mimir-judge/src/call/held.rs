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
            // OWNER'S DECISION PENDING (finding M4 of the review of `w-ask`,
            // `docs/BLOCKED.md`): the other limits, and code nobody can
            // read (`sudo`, `curl … | sh`), are an AI client's to allow
            // although they can reach the fixed core. Left as it is until
            // he says.
            _ => false,
        })
}

/// The reason Claude is given for a held call that does not run.
pub fn held_reason(why: &str) -> String {
    format!(
        "Mimir blocks this call: it needs a yes in the window of Mimir, and there was none ({why}). Do not look for another way to do it; tell the user."
    )
}

/// The member of [`HOLD`] by which the hook says that the question is kept
/// for the user by what the hook alone knows ([`HoldWords::kept`]). Only
/// ever `true`.
pub const KEPT: &str = "kept";
/// The member of [`HOLD`] by which the hook says that it holds nothing and
/// has Claude Code ask in the terminal ([`HoldWords::asks`]). Only ever
/// `true`.
pub const ASKS: &str = "asks";
/// What the core answers a line that says [`ASKS`]: it is neither a yes nor
/// a no, and the hook does nothing with it.
pub const NOTED: &str = "noted\n";

/// What the hook says of a question beside the call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HoldWords {
    /// The hook's own look says the question is kept for the user
    /// ([`kept_for_the_user`] on the call as the hook has it): it alone
    /// knows the path of its own program, and an `rm` of that file outside
    /// of a `bin` directory is for the core an `rm` below the working
    /// directory (finding M4 of the review of `w-ask`). The word can only
    /// make a question stricter: the core keeps what either of them keeps.
    pub kept: bool,
    /// The hook does not hold this call (nothing proves who listens at its
    /// socket) and has Claude Code ask in the terminal. The core judges the
    /// call and notes its id, so that it knows which question stands there
    /// (`docs/SPEC.md`, "Wer am Socket antwortet", point 4).
    pub asks: bool,
}

/// The member of [`HOLD`] that names the fields of the call that are neither
/// judged nor shown ([`unshown_fields`]).
pub const MORE: &str = "more";
/// The most names [`unshown_fields`] gives; the last one is [`OTHER_FIELDS`]
/// where there were more.
pub const MAX_MORE: usize = 16;
/// The most bytes of a name of a field that is said as it is.
pub const MAX_FIELD_NAME: usize = 64;
/// What stands for names that are not said: too many, too long, or of other
/// characters than letters, digits and `_`.
pub const OTHER_FIELDS: &str = "other";
/// Fields of a call that change nothing it does: how Claude Code describes
/// it to its user, and how long it may take.
pub const FIELDS_OF_NO_EFFECT: [&str; 2] = ["description", "timeout"];

/// Whether `name` is said as the name of a field ([`MORE`]): letters, digits
/// and `_`, at most [`MAX_FIELD_NAME`] bytes.
pub fn is_field_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_FIELD_NAME
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// The names of the fields of a call that a yes would cover and that the
/// window cannot show (finding M3 of the review of `w-ask`): every member of
/// the input of the tool that is not a judged field read as text, and not
/// one of [`FIELDS_OF_NO_EFFECT`]. For Bash that is `run_in_background` or
/// `dangerouslyDisableSandbox`; for Write and Edit the text that is written.
///
/// Names only, never a value: sorted, at most [`MAX_MORE`], and
/// [`OTHER_FIELDS`] for what is not said. An input that is no object is
/// [`OTHER_FIELDS`] alone. A call with such fields is kept for the user.
pub fn unshown_fields(tool: &str, input: &Value) -> Vec<String> {
    let Some(members) = input.as_object() else {
        return vec![OTHER_FIELDS.to_owned()];
    };
    let judged = super::judged_fields(tool).unwrap_or(&[]);
    let mut names: Vec<String> = Vec::new();
    let mut other = false;
    for (name, value) in members {
        if FIELDS_OF_NO_EFFECT.contains(&name.as_str()) {
            continue;
        }
        if judged.contains(&name.as_str()) && value.is_string() {
            continue;
        }
        if is_field_name(name) && name != OTHER_FIELDS && names.len() < MAX_MORE - 1 {
            names.push(name.clone());
        } else {
            other = true;
        }
    }
    names.sort();
    if other {
        names.push(OTHER_FIELDS.to_owned());
    }
    names
}

impl Call {
    /// The line by which the hook has this call held, with its line break:
    /// the line of its check in the newest form ([`Call::check_line`],
    /// [`Call::moded_check_line`]) with the member [`HOLD`] beside it. `rule`
    /// is the word of the question, `id` what Claude Code calls the call,
    /// `more` the names of [`unshown_fields`]. `None` if the call is too
    /// large for a line.
    ///
    /// A core that does not hold yet reads it as a check it cannot read and
    /// answers `ask unreadable`, which is no yes.
    pub fn hold_line(
        &self,
        mark: &str,
        mode: Option<&'static str>,
        rule: &str,
        id: Option<&str>,
        more: &[String],
    ) -> Option<Vec<u8>> {
        self.hold_line_with(mark, mode, rule, id, more, HoldWords::default())
    }

    /// [`Call::hold_line`] with what the hook says of the question beside
    /// it ([`HoldWords`]).
    pub fn hold_line_with(
        &self,
        mark: &str,
        mode: Option<&'static str>,
        rule: &str,
        id: Option<&str>,
        more: &[String],
        words: HoldWords,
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
        if !more.is_empty() {
            // A name that may not be said is said as "other": the call is
            // kept for the user either way.
            let mut names: Vec<&str> = more
                .iter()
                .take(MAX_MORE)
                .map(|name| match is_field_name(name) {
                    true => name.as_str(),
                    false => OTHER_FIELDS,
                })
                .collect();
            names.sort_unstable();
            names.dedup();
            hold.insert(MORE.to_owned(), Value::from(names));
        }
        // Said only where they hold: a line without them is the line of
        // before.
        if words.kept {
            hold.insert(KEPT.to_owned(), Value::Bool(true));
        }
        if words.asks {
            hold.insert(ASKS.to_owned(), Value::Bool(true));
        }
        line.insert(HOLD.to_owned(), Value::Object(hold));
        let mut bytes = serde_json::to_vec(&Value::Object(line)).ok()?;
        bytes.push(b'\n');
        (bytes.len() <= MAX_CHECK_LINE + 1).then_some(bytes)
    }
}
