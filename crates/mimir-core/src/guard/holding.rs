//! A checking hook that holds (`docs/SPEC.md`, "Mimir fragt im eigenen
//! Fenster: halten statt fragen"): the shell around it, and the line by which
//! it has the core put its question to the user.
//!
//! # The shell
//!
//! The shell of an entry that holds ([`hold_check_shell`]) is the shell of
//! every checking hook ([`super::CHECK_SHELL`]) word for word, but for three
//! places: the deadline of the checker, which waits for an answer of the
//! user ([`HOLD_DEADLINE_SECONDS`]); one more word in the otherwise empty
//! environment of the checker, by which it knows that its entry holds
//! ([`HOLD_VARIABLE`]); and what the shell says itself when the checker did
//! not run or end as it must: in a pane of Mimir a denial, and never a
//! question in the terminal. It is made from the other one, so that neither
//! can be changed without the other ([`hold_check_shell`]).
//!
//! # The line
//!
//! The line of a check with one member more ([`HOLD`]). The core reads it as
//! strictly as every check and judges the call itself once more: nothing the
//! hook says of the question is taken at its word.

use mimir_proto::PermissionMode;
use serde_json::Value;

use super::{
    held_reason, is_call_id, read_check_line, Call, CheckLine, CHECK_KILL_AFTER_SECONDS,
    CHECK_SHELL, HOLD, HOLD_MARGIN_SECONDS, HOLD_PATIENCE_SECONDS, HOLD_VALUE, HOLD_VARIABLE,
    HOOK_PATIENCE_SECONDS, MAX_CHECK_LINE, RULES,
};
use crate::pane_mark::PaneMark;

/// After how many seconds the shell of an entry that holds ends a checker
/// that has not ended: the three seconds of the check, the minutes the user
/// has for the answer, the margin by which the hook outlasts the core, and
/// room to spare.
pub const HOLD_DEADLINE_SECONDS: u64 = 315;
/// The timeout of a checking entry that holds, in seconds: above the latest
/// end of its checker under the shell, as [`super::HOOK_TIMEOUT`] is for an
/// entry that asks.
pub const HOLD_HOOK_TIMEOUT: u64 = 330;

// The checker has answered before the shell ends it, and the shell has ended
// it, `KILL` included, before Claude Code kills the hook (and lets the call
// go on).
const _: () = assert!(
    HOOK_PATIENCE_SECONDS + HOLD_PATIENCE_SECONDS + HOLD_MARGIN_SECONDS + 5 < HOLD_DEADLINE_SECONDS
);
const _: () = assert!(HOLD_DEADLINE_SECONDS + CHECK_KILL_AFTER_SECONDS + 5 <= HOLD_HOOK_TIMEOUT);

/// The three places in which the shell of an entry that holds differs from
/// [`CHECK_SHELL`], each as what stands there and what stands in its place.
fn places() -> [(&'static str, String); 3] {
    let denial = format!(
        "{{\\\"hookSpecificOutput\\\":{{\\\"hookEventName\\\":\\\"PreToolUse\\\",\\\"permissionDecision\\\":\\\"deny\\\",\\\"permissionDecisionReason\\\":\\\"{}\\\"}}}}",
        held_reason("checker_failed")
    );
    [
        // The deadline.
        (
            r#"set -- "$T" -k 2 5 "$@";"#,
            format!(r#"set -- "$T" -k {CHECK_KILL_AFTER_SECONDS} {HOLD_DEADLINE_SECONDS} "$@";"#),
        ),
        // The word that says "this entry holds", set here and by nobody else:
        // `env -i` hands the checker nothing of the agent's environment.
        (
            r#"${MIMIR_PANE_MARK+"MIMIR_PANE_MARK=$MIMIR_PANE_MARK"} "$@" 2>/dev/null);"#,
            format!(
                r#"${{MIMIR_PANE_MARK+"MIMIR_PANE_MARK=$MIMIR_PANE_MARK"}} {HOLD_VARIABLE}={HOLD_VALUE} "$@" 2>/dev/null);"#
            ),
        ),
        // What the shell says itself: in a pane (both variables) a denial.
        (
            r#"esac; printf "%s\n" "{\"hookSpecificOutput\":"#,
            format!(
                r#"esac; case "${{MIMIR_HOOK_SOCKET+s}}${{MIMIR_PANE_MARK:+m}}" in "sm") printf "%s\n" "{denial}"; exit 0;; esac; printf "%s\n" "{{\"hookSpecificOutput\":"#
            ),
        ),
    ]
}

/// The shell around a checking hook whose entry holds: [`CHECK_SHELL`] with
/// its three places changed (see the top of this file). `None` if one of the
/// places is not found in it exactly once: then no such entry is written,
/// and never one that holds with the deadline of one that asks.
pub fn hold_check_shell() -> Option<String> {
    let mut shell = CHECK_SHELL.to_owned();
    for (from, to) in places() {
        if shell.matches(from).count() != 1 {
            return None;
        }
        shell = shell.replacen(from, &to, 1);
    }
    // One word in single quotes for any shell, as the other one.
    (!shell.contains('\'') && !shell.contains('!')).then_some(shell)
}

/// What a checking hook that holds starts with: the shell of
/// [`hold_check_shell`] and the name it gets as `$0`, the same names as
/// behind [`super::check_prefix`]. The checker and its words follow.
pub fn hold_check_prefix(name: &str) -> Option<String> {
    let shell = hold_check_shell()?;
    Some(format!(
        "/bin/sh -c {} {name} ",
        crate::claude_hooks::shell_word(&shell)
    ))
}

/// What the checking hook says of a call it has held.
#[derive(Debug)]
pub struct HoldLine {
    /// `None` for a mark that is none: no pane is found for the line.
    pub mark: Option<PaneMark>,
    /// The call, read as the call of a check is.
    pub call: Call,
    /// The permission mode the hook says the agent runs in. Data.
    pub mode: Option<PermissionMode>,
    /// The rule the hook asks by, one of [`RULES`]. Data: the core judges
    /// the call itself.
    pub rule: &'static str,
    /// What Claude Code calls the call, where the hook knew it.
    pub id: Option<String>,
    /// The names of the fields of the call that are neither judged nor
    /// shown, as the hook says them ([`mimir_judge::call::unshown_fields`]).
    /// A call with one is kept for the user: nobody else says yes to what
    /// the window cannot show.
    pub more: Vec<String>,
    /// The hook says the question is kept for the user
    /// ([`mimir_judge::call::HoldWords::kept`]). It only ever makes a
    /// question stricter: the core keeps what its own look keeps as well.
    pub kept: bool,
    /// The hook holds nothing and has Claude Code ask in the terminal
    /// ([`mimir_judge::call::HoldWords::asks`]): the core notes the call and
    /// puts no question into the window.
    pub asks: bool,
}

/// What a line on the socket of the hooks is, for a call that is held.
#[derive(Debug)]
pub enum HoldRead {
    /// It does not say `hold`: the readers of checks and of events take it.
    NotAHold,
    /// It says `hold` and is not exactly such a line: the answer is no.
    Unreadable,
    Hold(Box<HoldLine>),
}

/// Reads a line (without its line break) as a call that is held: a check in
/// one of its forms ([`read_check_line`], as strict as there) with the
/// member [`HOLD`] beside it, an object of a rule of [`RULES`] and at most
/// the id of the call ([`is_call_id`]), and nothing else.
///
/// Whoever can write to the socket can send such a line. All it does is put
/// a question to the user, who sees the call itself; the core judges that
/// call by its own rules and takes nothing of the line for a verdict.
pub fn read_hold_line(line: &[u8]) -> HoldRead {
    let Ok(Value::Object(mut fields)) = serde_json::from_slice::<Value>(line) else {
        return HoldRead::NotAHold;
    };
    let Some(hold) = fields.remove(HOLD) else {
        return HoldRead::NotAHold;
    };
    if line.len() > MAX_CHECK_LINE {
        return HoldRead::Unreadable;
    }
    let Value::Object(mut hold) = hold else {
        return HoldRead::Unreadable;
    };
    let rule = match hold.remove("rule") {
        Some(Value::String(rule)) => RULES.iter().find(|known| **known == rule).copied(),
        _ => None,
    };
    let Some(rule) = rule else {
        return HoldRead::Unreadable;
    };
    let id = match hold.remove("id") {
        None => None,
        Some(Value::String(id)) if is_call_id(&id) => Some(id),
        Some(_) => return HoldRead::Unreadable,
    };
    let more = match hold.remove(mimir_judge::call::MORE) {
        None => Vec::new(),
        Some(Value::Array(names)) if names.len() <= mimir_judge::call::MAX_MORE => {
            let mut read = Vec::with_capacity(names.len());
            for name in names {
                match name {
                    Value::String(name) if mimir_judge::call::is_field_name(&name) => {
                        read.push(name);
                    }
                    _ => return HoldRead::Unreadable,
                }
            }
            read
        }
        Some(_) => return HoldRead::Unreadable,
    };
    // Two words of the hook, each there as `true` or not at all.
    let mut word = |name: &str| match hold.remove(name) {
        None => Some(false),
        Some(Value::Bool(true)) => Some(true),
        Some(_) => None,
    };
    let (Some(kept), Some(asks)) = (word(mimir_judge::call::KEPT), word(mimir_judge::call::ASKS))
    else {
        return HoldRead::Unreadable;
    };
    if !hold.is_empty() {
        return HoldRead::Unreadable;
    }
    // What is left is the check, read as every check is.
    let Ok(check) = serde_json::to_vec(&Value::Object(fields)) else {
        return HoldRead::Unreadable;
    };
    match read_check_line(&check) {
        // The id of a held call stands in its own member, and nowhere else.
        CheckLine::Check { id: Some(_), .. } => HoldRead::Unreadable,
        CheckLine::Check {
            mark, call, mode, ..
        } => HoldRead::Hold(Box::new(HoldLine {
            mark,
            call,
            mode,
            rule,
            id,
            more,
            kept,
            asks,
        })),
        CheckLine::NotACheck | CheckLine::Unreadable(_) => HoldRead::Unreadable,
    }
}
