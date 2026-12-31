//! Ending processes in a pane in auto mode (finding M2 of the review of
//! `cee393bc`). The tmux server is a process like any other, and with it
//! every pane of the user goes. So what is ended has to stand on the line, by
//! its number: a name, a pattern, a group, a substitution or a pipe can reach
//! it, whichever program is handed them.

use super::super::is_short_cluster;
use super::super::place::is_a_number;

/// Programs that end processes by a name, a pattern or a port.
const BY_NAME: [&str; 8] = [
    "pkill",
    "killall",
    "killall5",
    "skill",
    "slay",
    "xkill",
    "fkill",
    "kill-port",
];

/// Whether a program ends processes nobody named one by one. `fed`: its last
/// words come from a pipe.
pub(super) fn ends_others(program: &str, arguments: &[&str], fed: bool) -> bool {
    match program {
        "kill" => fed || !names_each(arguments),
        "fuser" => arguments.iter().any(|word| {
            (is_short_cluster(word) && word.contains('k'))
                || (word.len() > 2 && "--kill".starts_with(word))
        }),
        _ => BY_NAME.contains(&program),
    }
}

/// Whether every target of `kill` is one process by its number, or one job
/// of the shell by its.
fn names_each(arguments: &[&str]) -> bool {
    let targets = match arguments {
        // They only tell.
        ["-l" | "-L" | "--list" | "-t" | "--table", ..] => return true,
        ["-s" | "-n" | "--signal", _, targets @ ..] => targets,
        // `-9`, `-TERM`, `--signal=TERM`: the first word alone is a signal.
        [signal, targets @ ..] if signal.starts_with('-') && *signal != "--" => targets,
        targets => targets,
    };
    let targets = match targets {
        ["--", targets @ ..] => targets,
        targets => targets,
    };
    targets.iter().all(|target| is_one_process(target))
}

/// `0` is the group of the shell, `1` the first process of the machine, and
/// a number with a `-` in front a whole group.
fn is_one_process(target: &str) -> bool {
    match target.strip_prefix('%') {
        Some(job) => is_a_number(job),
        None => target.parse::<u32>().is_ok_and(|number| number > 1),
    }
}
