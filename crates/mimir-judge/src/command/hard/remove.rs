//! `rm` in a pane in auto mode: which one runs unasked.

use super::super::own_directory::holds_a_home;
use super::super::own_directory::is_user_directory_itself;
use super::super::program::CommandWord;
use super::super::{judge, recalled, Danger};
use super::ground::{targets, Target};
use super::steps::{is_plainly_written, Step, Steps};
use super::HardLimit;

/// The spellings of the program itself. `./rm` is a file somebody made.
const RM: [&str; 3] = ["rm", "/bin/rm", "/usr/bin/rm"];

/// Whether a command is an `rm` of its own: the program is `rm` itself,
/// written so, not something that runs one, and nothing in front of it.
fn is_rm(step: &Step) -> bool {
    let program = step.command.words.first().map(CommandWord::raw);
    step.is_plain() && program.is_some_and(|program| RM.contains(&program))
}

/// Why a line in which the judge found an `rm` is asked about; `None` where
/// every `rm` in it is a command of its own ([`is_rm`]) with every target
/// written out below the directory it runs in. What else stands on the line
/// is asked about where it is read (`super::programs`): one part that asks
/// has the whole line ask.
pub(super) fn limit(line: &str, floor: Option<&str>, homes: &[&str]) -> Option<HardLimit> {
    let steps = Steps::of(line, floor, homes);
    let removes_there = |text: &str| judge(text, &[]).dangers.contains(&Danger::Remove);
    // What `rm -r x/` deletes is what the link `x` leads to: not where the
    // same line makes one. And no shell but bash drops a comment at its
    // prompt: behind `rm` its words are targets.
    let leads_away = steps.each.iter().any(|step| {
        step.programs()
            .any(|program| matches!(program, "ln" | "link" | "mount"))
    });
    let (own, others): (Vec<&Step>, Vec<&Step>) = steps.each.iter().partition(|step| is_rm(step));
    if own.is_empty()
        || leads_away
        || steps.has_patterns
        || recalled::look(line).comment
        || others.iter().any(|step| removes_there(&step.written()))
        || steps.substitutions.iter().any(|text| removes_there(text))
    {
        return Some(HardLimit::RemoveInCompound);
    }
    let is_wide = |step: &&Step| {
        let arguments = &step.command.words[1..];
        let texts: Vec<String> = arguments
            .iter()
            .map(|word| word.text().to_owned())
            .collect();
        !arguments.iter().all(|word| is_plainly_written(word.raw()))
            || rm_is_wide(&texts, step.floor.as_deref(), homes)
    };
    own.iter().any(is_wide).then_some(HardLimit::RemoveWide)
}

/// Whether the arguments of an `rm` reach beyond the directory it runs in
/// (`floor`, with the home written as `~`), or cannot be read to say. Every
/// `rm` does where that directory is not known for sure. Else: no target at
/// all, one outside, one that is not written out, the directory itself,
/// one that climbs (`..`, also back down), one that begins with `~`, and
/// for a recursive `rm` a first name that is a wildcard or begins with a
/// dot (`rm -r *`, `rm -r .config`).
pub fn rm_is_wide(arguments: &[String], floor: Option<&str>, homes: &[&str]) -> bool {
    let Some(floor) = floor else {
        return true;
    };
    let mut recursive = false;
    let mut only_targets = false;
    let mut named: Vec<&str> = Vec::new();
    for word in arguments {
        if !only_targets && word == "--" {
            only_targets = true;
            continue;
        }
        if !only_targets && word.len() > 1 && word.starts_with('-') {
            if let Some(long) = word.strip_prefix("--") {
                // GNU takes any beginning of a long option that is one
                // option's alone; `--r` is `--recursive`.
                if !long.is_empty() && "recursive".starts_with(long) {
                    recursive = true;
                }
                if long.starts_with("no") {
                    return true;
                }
            } else if word.contains('r') || word.contains('R') {
                recursive = true;
            }
            continue;
        }
        named.push(word);
    }
    named.is_empty()
        || named
            .iter()
            .any(|word| !stays_below(word, recursive, floor, homes))
}

/// Whether a target of `rm` is written out as a path below the floor.
fn stays_below(word: &str, recursive: bool, floor: &str, homes: &[&str]) -> bool {
    if word.starts_with('~')
        || word.contains(['{', '}'])
        || word.split('/').any(|name| name == "..")
    {
        return false;
    }
    targets(word, Some(floor), homes).iter().all(|target| {
        let Target::Below(below) = target else {
            return false;
        };
        let full = format!("{floor}/{below}");
        if holds_a_home(&full, homes) || is_user_directory_itself(&full) {
            return false;
        }
        let first = below.split('/').next().unwrap_or_default();
        !(recursive && (first.contains(['*', '?', '[', ']']) || first.starts_with('.')))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOMES: [&str; 1] = ["/home/dev"];
    const FLOOR: &str = "~/project";

    fn is_wide(line: &str, floor: Option<&str>) -> bool {
        let words: Vec<String> = line.split(' ').map(str::to_owned).collect();
        rm_is_wide(&words, floor, &HOMES)
    }

    /// The production change this fails for: taking a case out of
    /// [`rm_is_wide`], or reading an option as a target.
    #[test]
    fn an_rm_is_wide_unless_every_target_is_written_out_below() {
        let wide = [
            "-rf /",
            "-rf ~",
            "-rf ~/x",
            "-rf $HOME",
            "-rf ${HOME}/x",
            "-rf ../x",
            "-rf a/../../x",
            "-rf a/../b",
            "-rf .",
            "-rf ./",
            "-rf *",
            "-r ./*",
            "-rf .config",
            "-R .*",
            "-f .*",
            "-f a/.*",
            "--recursive *",
            "--r *",
            "x --no-preserve-root",
            "-rf",
            "-f",
            "/etc/passwd",
            "/home/dev/other",
            "/home/dev/project",
            "/home/dev/project/../other",
            "/home/dev/projects/x",
            "~/notes",
            "$file",
            "`pwd`/x",
            "a{b,c}",
            "a\\ b",
            "-rf -- -x /",
        ];
        for line in wide {
            assert!(is_wide(line, Some(FLOOR)), "{line}");
        }
        let below = [
            "x",
            "-f x y",
            "*.o",
            "-f *",
            ".env",
            "-rf build",
            "-rf build/ target",
            "-r src/*.bak",
            "-rf ./node_modules",
            "-- -x",
            "-d empty",
            "-rf /home/dev/project/build",
        ];
        for line in below {
            assert!(!is_wide(line, Some(FLOOR)), "{line}");
            assert!(is_wide(line, None), "without a floor: {line}");
        }
    }
}
