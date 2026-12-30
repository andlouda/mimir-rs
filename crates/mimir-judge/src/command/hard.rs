//! The hard list: what is asked about also where the user lets everything
//! else run unasked in a pane (`docs/SPEC.md`, "Automodus eines Panes").
//!
//! Auto mode lifts the question for commands that reach another machine,
//! for compound ones and for `rm` inside the directory a command stands
//! in. It lifts nothing else. What stays is said here, in the judge, so the
//! gate, the hook and the page read one list and no pane mode can take an
//! entry off it:
//!
//! - every fixed pattern ([`Pattern::ALL`], all of them: a root or home
//!   changed recursively, deleting without `rm`, disks, shutting down,
//!   another user (`sudo`), Mimir's variables and directories, the files
//!   the checking hook stands in, another terminal, and every command the
//!   judge could not read to its end);
//! - every pattern of the user's own;
//! - `rm` that is not written out as staying below the directory it runs
//!   in ([`rm_is_wide`]), and every `rm` in a compound command, where a
//!   `cd` before it or a wrapper around it decides what its words name.
//!
//! A command that names SSH files is refused before any of this is asked,
//! in every mode.
//!
//! The judge reads the words of a command line. It does not look at the
//! disk and does not run the shell: `rm -r build/` deletes what a link
//! named `build` leads to, and a script that is started deletes whatever
//! it likes. No list of words is a wall against a program that runs with
//! the user's rights; the box of a pane is.

use super::{Danger, Judgment};

/// Why a command is asked about also in auto mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HardLimit {
    /// One of the fixed patterns or one of the user's own.
    Danger(Danger),
    /// `rm` in a compound command.
    RemoveInCompound,
    /// `rm` whose words do not stay below the directory it runs in.
    RemoveWide,
}

impl HardLimit {
    /// One fixed word for it: that of the danger, `rm_compound` or
    /// `rm_wide`.
    pub fn word(&self) -> &'static str {
        match self {
            HardLimit::Danger(danger) => danger.word(),
            HardLimit::RemoveInCompound => "rm_compound",
            HardLimit::RemoveWide => "rm_wide",
        }
    }
}

impl Danger {
    /// Whether auto mode leaves this danger asked by itself. `rm` and
    /// reaching another machine are the two it can lift; whether it lifts
    /// an `rm` the whole judgment says ([`Judgment::hard_limits`]).
    pub fn is_hard(&self) -> bool {
        match self {
            Danger::Remove | Danger::Remote => false,
            Danger::Pattern(_) | Danger::Own(_) => true,
        }
    }
}

impl Judgment {
    /// Everything on the hard list this command touches, in the order of
    /// its dangers. Empty for a command auto mode may let through.
    pub fn hard_limits(&self) -> Vec<HardLimit> {
        let mut hard: Vec<HardLimit> = self
            .dangers
            .iter()
            .filter(|danger| danger.is_hard())
            .cloned()
            .map(HardLimit::Danger)
            .collect();
        if self.dangers.contains(&Danger::Remove) {
            if self.compound || self.words.is_empty() {
                hard.push(HardLimit::RemoveInCompound);
            } else if rm_is_wide(&self.words[1..]) {
                hard.push(HardLimit::RemoveWide);
            }
        }
        hard
    }

    /// Whether a pane in auto mode lets this command run without a
    /// question: it is not refused, it was read (a simple command with its
    /// words, or a compound one), and nothing of the hard list is in it.
    pub fn runs_in_auto(&self) -> bool {
        !self.refused
            && (self.compound || !self.words.is_empty())
            && self.hard_limits().is_empty()
    }
}

/// Whether the arguments of an `rm` reach beyond the directory it runs in,
/// or cannot be read to say: no target at all, a target that is absolute,
/// in a home, or climbs (`..`), one written with a variable, a
/// substitution, a brace or a backslash, the directory itself (`.`), and
/// for a recursive `rm` a first name that is a wildcard or begins with a
/// dot (`rm -r *`, `rm -r .config`: where a command stands the judge is
/// not told, and a pane begins in the home).
pub fn rm_is_wide(arguments: &[String]) -> bool {
    let mut recursive = false;
    let mut only_targets = false;
    let mut targets: Vec<&str> = Vec::new();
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
                if long.starts_with("no-preserve") {
                    return true;
                }
            } else if word.contains('r') || word.contains('R') {
                recursive = true;
            }
            continue;
        }
        targets.push(word);
    }
    targets.is_empty() || targets.iter().any(|target| !stays_below(target, recursive))
}

/// Whether a target of `rm` is written out as a path below the directory
/// the command runs in.
fn stays_below(target: &str, recursive: bool) -> bool {
    if target.is_empty() || target.starts_with('/') || target.starts_with('~') {
        return false;
    }
    let unread = |character: char| {
        matches!(character, '$' | '`' | '{' | '}' | '\\' | '\n' | '\r' | '\0')
    };
    if target.chars().any(unread) {
        return false;
    }
    let names: Vec<&str> = target
        .split('/')
        .filter(|name| !name.is_empty() && *name != ".")
        .collect();
    let Some(first) = names.first() else {
        // `.` and `./`: the directory itself.
        return false;
    };
    if names.contains(&"..") {
        return false;
    }
    if recursive {
        let wild = |character: char| matches!(character, '*' | '?' | '[' | ']');
        if first.chars().any(wild) || first.starts_with('.') {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split(' ').map(str::to_owned).collect()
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
            "-rf .",
            "-rf ./",
            "-rf *",
            "-r ./*",
            "-rf .config",
            "-R .*",
            "--recursive *",
            "--r *",
            "x --no-preserve-root",
            "-rf",
            "-f",
            "/etc/passwd",
            "~/notes",
            "$file",
            "`pwd`/x",
            "a{b,c}",
            "a\\ b",
            "-rf -- -x /",
        ];
        for line in wide {
            assert!(rm_is_wide(&words(line)), "{line}");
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
        ];
        for line in below {
            assert!(!rm_is_wide(&words(line)), "{line}");
        }
    }
}
