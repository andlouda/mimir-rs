//! The verdict on a call: at a usual entry, and at one that decides only its bar list.

use super::*;
use crate::command::{Danger, Ground};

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
        // The first says it. But a pattern of the user's own never stands
        // behind `rm` or another machine, which auto mode can leave out:
        // whoever hears only the word must hear that one.
        let own_one = || {
            let is_own = |danger: &&Danger| matches!(danger, Danger::Own(_));
            judgment.dangers.iter().find(is_own)
        };
        return match judgment.dangers.first() {
            Some(first) if !first.is_hard() => {
                Verdict::ask(own_one().unwrap_or(first).word())
            }
            Some(first) => Verdict::ask(first.word()),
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

/// Whether auto mode of the pane leaves this question out: it is the one for
/// `rm` or for another machine, and nothing of the hard list is in the
/// command ([`command::auto_limits`]). Below what an `rm` may stay is the
/// working directory the event of Claude Code named, never a guess.
///
/// Whoever answers for a pane asks this after it knows that the pane is in
/// auto mode and that this directory lies in or below the one auto mode
/// began in (`Gate::auto_for_hooks` of `mimir-core`); it says nothing of
/// either itself.
pub fn auto_leaves_out(call: &Call, own: &[Vec<String>], verdict: &Verdict) -> bool {
    let is_liftable =
        verdict.decision == Decision::Ask && matches!(verdict.rule, "rm" | "remote");
    let Some(command) = call.field("command").filter(|_| call.tool == "Bash") else {
        return false;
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
    is_liftable && command::auto_limits(command, own, &ground).is_empty()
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
