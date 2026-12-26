//! The mark by which an entry in the settings file of a host is Mimir's,
//! whichever build wrote it (finding M3 of the audit of the hooks on hosts,
//! 25 December 2026).
//!
//! Until then an entry was Mimir's only where its command began with the
//! exact text of a shell script this build knows: today's, and the ones a
//! hand-kept list of "previous" constants named. Two builds on one host did
//! not know each other's entries (each added its own beside them, so every
//! event was sent twice, and neither could remove the other's), and one
//! script of 23 December 2026 was in no list at all: its entries would have
//! stayed on hosts for good.
//!
//! Every command Mimir ever wrote for a host has one shape:
//!
//! ```text
//! /bin/sh -c <one word in single quotes> <name> <words…>
//! ```
//!
//! `<name>` is what the shell gets as `$0`: `mimir-hook`, `mimir-check` or
//! `mimir-record`, with the name of the instance behind it
//! ([`crate::instance::Instance::hook_word`]). No build changes that word,
//! so it is the mark: an entry with it is this instance's (a removal takes
//! it, a setup replaces it, the page shows it as "of another version"),
//! whatever its script says. Whether an entry is *on* is still asked of its
//! exact text, never of the mark.
//!
//! `tests/data/host_entry_forms.json` holds the script of every form found
//! in the history of this file; the tests below hold today's build to each.

use serde_json::Value;

/// Which of Mimir's hooks on a host an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// It reports an event ([`super::hook_command`]).
    Report,
    /// It checks a call ([`super::check_command_with`]).
    Check,
    /// It records what an agent did ([`super::record_command`]).
    Record,
}

/// The word of each kind, before the name of the instance.
const WORDS: [(Kind, &str); 3] = [
    (Kind::Report, "mimir-hook"),
    (Kind::Check, "mimir-check"),
    (Kind::Record, "mimir-record"),
];

/// What every command of Mimir's on a host begins with.
const SHELL: &str = "/bin/sh -c ";

/// What stands behind one word in single quotes at the start of `text`, as
/// [`crate::claude_hooks::shell_word`] writes one: pieces in single quotes
/// with `\'` between them. `None` where the text does not begin with a
/// quote or a quote is not closed.
fn behind_quoted_word(text: &str) -> Option<&str> {
    if !text.starts_with('\'') {
        return None;
    }
    let mut rest = text;
    loop {
        if let Some(inner) = rest.strip_prefix('\'') {
            let end = inner.find('\'')?;
            rest = &inner[end + 1..];
        } else if let Some(after) = rest.strip_prefix("\\'") {
            rest = after;
        } else {
            return Some(rest);
        }
    }
}

/// The word a command of the one shape hands its shell as `$0`; `None` for
/// a command of any other shape.
pub fn name_of(command: &str) -> Option<&str> {
    let rest = behind_quoted_word(command.strip_prefix(SHELL)?)?;
    let rest = rest.strip_prefix(' ')?;
    let name = rest.split(' ').next().unwrap_or_default();
    (!name.is_empty()).then_some(name)
}

/// Which of this instance's hooks a command is, by its mark; `None` for a
/// command of another shape, of another instance or of nobody.
pub fn kind_of(command: &str) -> Option<Kind> {
    let name = name_of(command)?;
    let instance = crate::instance::current();
    WORDS
        .into_iter()
        .find(|(_, word)| instance.hook_word(word) == name)
        .map(|(kind, _)| kind)
}

/// [`kind_of`] for a handler of a settings file: only one of the type
/// `command` runs anything.
pub fn kind_of_handler(handler: &Value) -> Option<Kind> {
    if handler.get("type").and_then(Value::as_str) != Some("command") {
        return None;
    }
    kind_of(handler.get("command").and_then(Value::as_str)?)
}

/// Whether a handler is this instance's hook of this kind, of whatever
/// build.
pub fn is_of(handler: &Value, kind: Kind) -> bool {
    kind_of_handler(handler) == Some(kind)
}

/// Whether a command of Mimir's is word for word what this build writes for
/// its kind, whatever sender, checker, event or level it names. An entry
/// that is Mimir's by its mark and is not this is "of another version".
pub fn is_of_today(command: &str) -> bool {
    match kind_of(command) {
        Some(Kind::Report) => super::is_whole_report(command),
        Some(Kind::Check) => super::is_whole_check(command),
        Some(Kind::Record) => super::is_whole_record(command),
        None => false,
    }
}

/// How many handlers of these hooks are this instance's by their mark and
/// not of today's build, and how many are nobody's of Mimir (the user's own
/// hooks, or those of another instance): what the page says beside the
/// entries it knows.
pub fn count(hooks: &Value) -> Counted {
    let mut counted = Counted::default();
    let handlers = hooks
        .as_object()
        .into_iter()
        .flat_map(|events| events.values())
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(|group| group.get("hooks").and_then(Value::as_array))
        .flatten();
    for handler in handlers {
        let command = handler.get("command").and_then(Value::as_str);
        match (kind_of_handler(handler), command) {
            (Some(_), Some(command)) if is_of_today(command) => counted.today += 1,
            (Some(_), _) => counted.other_version += 1,
            (None, _) => counted.foreign += 1,
        }
    }
    counted
}

/// How many handlers of these hooks are this instance's of each kind, by
/// their mark and whichever build wrote them: what a removal takes.
pub fn count_kinds(hooks: &Value) -> Kinds {
    let mut kinds = Kinds::default();
    let handlers = hooks
        .as_object()
        .into_iter()
        .flat_map(|events| events.values())
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(|group| group.get("hooks").and_then(Value::as_array))
        .flatten();
    for handler in handlers {
        match kind_of_handler(handler) {
            Some(Kind::Report) => kinds.report += 1,
            Some(Kind::Check) => kinds.check += 1,
            Some(Kind::Record) => kinds.record += 1,
            None => {}
        }
    }
    kinds
}

/// What [`count_kinds`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Kinds {
    pub report: u32,
    pub check: u32,
    pub record: u32,
}

/// What [`count`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counted {
    /// Handlers of this instance as this build writes them.
    pub today: u32,
    /// Handlers of this instance that another build wrote.
    pub other_version: u32,
    /// Handlers that are not this instance's.
    pub foreign: u32,
}

#[cfg(test)]
mod tests {
    use super::super::{
        is_checking_on, is_mimirs, is_mimirs_check, is_mimirs_record, is_on, recorded_level,
        remove_checking, remove_recommended, remove_recording,
    };
    use super::*;
    use crate::claude_hooks::shell_word;
    use mimir_proto::RecordLevel;
    use serde_json::json;

    /// The script of every form of an entry found in the history of
    /// `remote_hooks.rs` and `guard.rs` (`git log -p --follow`), taken from
    /// there byte for byte.
    const FORMS: &str = include_str!("../../tests/data/host_entry_forms.json");

    struct Form {
        kind: Kind,
        since: String,
        script: String,
        tail: String,
    }

    fn forms() -> Vec<Form> {
        let read: Value = serde_json::from_str(FORMS).expect("the fixture is JSON");
        read["forms"]
            .as_array()
            .expect("a list of forms")
            .iter()
            .map(|form| Form {
                kind: match form["kind"].as_str().expect("a kind") {
                    "report" => Kind::Report,
                    "check" => Kind::Check,
                    "record" => Kind::Record,
                    other => panic!("unknown kind {other}"),
                },
                since: form["since"].as_str().expect("a commit").to_owned(),
                script: form["script"].as_str().expect("a script").to_owned(),
                tail: form["tail"].as_str().expect("a tail").to_owned(),
            })
            .collect()
    }

    /// The command a build with this form wrote, for this instance.
    fn command(form: &Form) -> String {
        let word = WORDS
            .into_iter()
            .find(|(kind, _)| *kind == form.kind)
            .map(|(_, word)| crate::instance::current().hook_word(word))
            .expect("a word");
        format!(
            "/bin/sh -c {} {word} {}",
            shell_word(&form.script),
            form.tail
        )
    }

    fn handler(command: &str) -> Value {
        json!({"type": "command", "command": command, "timeout": 5})
    }

    /// Hooks with this handler where its kind stands.
    fn hooks_with(form: &Form) -> Value {
        let handler = handler(&command(form));
        match form.kind {
            Kind::Report => json!({"Stop": [{"hooks": [handler]}]}),
            Kind::Check => json!({"PreToolUse": [{
                "matcher": crate::guard::MATCHER, "hooks": [handler]}]}),
            Kind::Record => json!({"PostToolUse": [{"hooks": [handler]}]}),
        }
    }

    /// Finding M3. Guards [`kind_of`] and its use in `is_mimirs`,
    /// `is_mimirs_check` and `is_mimirs_record`: with the three `mark::is_of`
    /// calls there taken out again (so that only the texts this build knows
    /// count), the form of the checking shell of 23 December 2026 (commit
    /// 8cf6704, in no list of "previous" shells) is not Mimir's, and the
    /// removal below leaves it on the host.
    #[test]
    fn every_form_a_build_ever_wrote_is_mimirs_and_a_removal_takes_it() {
        let forms = forms();
        // Each kind has more than one form: the fixture is not empty by
        // mistake.
        for kind in [Kind::Report, Kind::Check, Kind::Record] {
            assert!(forms.iter().filter(|form| form.kind == kind).count() >= 2);
        }
        for form in &forms {
            let command = command(form);
            let since = &form.since;
            assert_eq!(kind_of(&command), Some(form.kind), "{since}");
            let handler = handler(&command);
            assert_eq!(is_mimirs(&handler), form.kind == Kind::Report, "{since}");
            assert_eq!(
                is_mimirs_check(&handler),
                form.kind == Kind::Check,
                "{since}"
            );
            assert_eq!(
                is_mimirs_record(&handler),
                form.kind == Kind::Record,
                "{since}"
            );
            let hooks = hooks_with(form);
            let cleared = remove_recording(&remove_checking(&remove_recommended(&hooks)));
            assert_eq!(cleared, json!({}), "{since}");
        }
    }

    /// "On" stays the exact text: an entry of another build is Mimir's and
    /// never counts as reporting, checking or recording. Guards
    /// [`is_of_today`] against being answered by the mark: if `is_on`,
    /// `is_checking_on` or `recorded_level` took the mark for the text, the
    /// assertions for the forms marked `today: false` would fail.
    #[test]
    fn only_the_form_of_this_build_is_on() {
        let read: Value = serde_json::from_str(FORMS).expect("the fixture is JSON");
        let today: Vec<bool> = read["forms"]
            .as_array()
            .expect("a list of forms")
            .iter()
            .map(|form| form["today"].as_bool().expect("a flag"))
            .collect();
        for (form, today) in forms().iter().zip(today) {
            let hooks = hooks_with(form);
            let since = &form.since;
            let counted = count(&hooks);
            // The tails of the fixture are stand-ins, so no entry of it is
            // whole, and none checks, reports or records. (Until 26 December
            // 2026 a reporting and a recording entry were taken for today's
            // by their script alone, whatever program stood behind it;
            // finding M4 of that day.)
            assert!(!is_checking_on(&hooks, None), "{since}");
            assert!(!is_on(&hooks, None, "Stop", None), "{since}");
            assert_eq!(recorded_level(&hooks), None, "{since}");
            assert_eq!(counted.today, 0, "{since}");
            assert_eq!(counted.other_version, 1, "{since}");
            assert_eq!(counted.foreign, 0, "{since}");
            // The same script with what this build writes behind it is.
            let perl = super::super::HookSender {
                kind: mimir_proto::HookSenderKind::Perl,
                path: "/usr/bin/perl".to_owned(),
            };
            let whole = match form.kind {
                Kind::Report => super::super::hook_command(&perl, "Stop", None),
                Kind::Record => super::super::record_command(&perl, RecordLevel::Actions),
                Kind::Check => continue,
            }
            .expect("a command");
            assert!(is_of_today(&whole));
            let script = format!("/bin/sh -c {} ", shell_word(&form.script));
            assert_eq!(whole.starts_with(&script), today, "{since}");
        }
    }

    /// Finding HT-H1 of the review of 25 December 2026, as a rule for the
    /// text: no script for a host has an expansion that cuts something off
    /// (`${name#word}`, `${name%word}`) inside a `case` pattern. bash does
    /// not match such a pattern where the quoted result is empty, dash and
    /// busybox do, and the script sends nothing without a word. That the
    /// line arrives under every shell is held by
    /// `tests/host_commands_arrive.rs`; this holds the form of before out of
    /// the scripts of today, and keeps it in the fixture as it was.
    #[test]
    fn no_script_of_today_cuts_a_word_inside_a_case_pattern() {
        for script in [
            super::super::HOOK_SCRIPT,
            super::super::RECORD_SHELL,
            crate::guard::CHECK_SHELL,
        ] {
            for case in script.split("case ").skip(1) {
                let patterns = case.split("esac").next().unwrap_or_default();
                let patterns = patterns.split_once(" in ").map_or("", |(_, rest)| rest);
                assert!(!patterns.contains("\"${"), "{patterns}");
            }
        }
        let of_before: Vec<Form> = forms()
            .into_iter()
            .filter(|form| form.since == "b212ae1")
            .collect();
        assert_eq!(of_before.len(), 2);
        for form in of_before {
            assert!(form.script.contains("\"${0#mimir-"), "{}", form.since);
        }
    }

    /// The mark is the whole shape and the exact name: nothing that merely
    /// looks like it is taken from the user. Guards [`name_of`]: if it took
    /// the first word that contains `mimir-hook`, the user's own script
    /// below would be removed with Mimir's entries.
    #[test]
    fn a_command_of_another_shape_or_name_is_nobodys() {
        let name = crate::instance::current().hook_word("mimir-hook");
        for command in [
            // The user's own hook that names Mimir.
            "/home/dev/bin/notify mimir-hook Stop".to_owned(),
            format!("/bin/sh -c 'echo {name}'"),
            format!("/bin/sh -c 'true' my-{name} Stop"),
            format!("/bin/sh -c 'true' {name}-of-another-instance Stop"),
            // No word in quotes, a quote that is not closed, another shell.
            format!("/bin/sh -c true {name} Stop"),
            format!("/bin/sh -c 'true {name} Stop"),
            format!("/bin/bash -c 'true' {name} Stop"),
            format!("/bin/sh -c 'true'{name} Stop"),
            String::new(),
        ] {
            assert_eq!(kind_of(&command), None, "{command}");
            let hooks = json!({"Stop": [{"hooks": [handler(&command)]}]});
            assert_eq!(remove_recommended(&hooks), hooks, "{command}");
            assert_eq!(count(&hooks).foreign, 1, "{command}");
        }
        // A handler that runs nothing is no entry of Mimir's either.
        let prompt = json!({"type": "prompt", "command": format!("/bin/sh -c 'true' {name} Stop")});
        assert_eq!(kind_of_handler(&prompt), None);
        // A script with a single quote in it is still one word.
        let quoted = format!("/bin/sh -c {} {name} Stop", shell_word("echo 'a b'"));
        assert_eq!(kind_of(&quoted), Some(Kind::Report));
    }
}
