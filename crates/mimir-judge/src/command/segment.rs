//! One segment of a command is judged: wrappers, shells, programs, ssh.

use super::*;

/// Words that stand in front of a command without being its program.
const KEYWORDS: [&str; 12] = [
    "{", "}", "!", "if", "then", "else", "elif", "do", "while", "until", "time", "coproc",
];

/// Programs that run the program named in their arguments.
pub(super) const WRAPPERS: [&str; 52] = [
    "sudo",
    "doas",
    "pkexec",
    "run0",
    "env",
    "nice",
    "ionice",
    "nohup",
    "timeout",
    "command",
    "builtin",
    "exec",
    "time",
    "xargs",
    "watch",
    "stdbuf",
    "setsid",
    "flock",
    "chroot",
    "strace",
    "ltrace",
    "unbuffer",
    "systemd-run",
    "nsenter",
    "unshare",
    "busybox",
    "noglob",
    "nocorrect",
    "chrt",
    "taskset",
    "setpriv",
    "setarch",
    "script",
    "parallel",
    "fakeroot",
    "runuser",
    "dbus-run-session",
    "xvfb-run",
    "sg",
    // Finding L11 of the third review of the judge (24 December 2026).
    "toybox",
    "sshpass",
    "torsocks",
    "proxychains",
    "proxychains4",
    "tsocks",
    "firejail",
    "prlimit",
    "linux32",
    "linux64",
    "chronic",
    "eatmydata",
    "faketime",
];

/// Shells: they run what they are handed as a command.
pub const SHELLS: [&str; 9] = [
    "sh", "bash", "zsh", "dash", "ksh", "mksh", "ash", "fish", "tcsh",
];

/// Programs that run as another user.
const AS_ANOTHER_USER: [&str; 6] = ["sudo", "su", "doas", "pkexec", "run0", "sg"];

/// The names of private keys. A name that begins with one of these and
/// goes on with `.`, `-` or `_` is one too (`id_rsa.pub`, `id_ed25519_sk`).
pub(super) const KEY_NAMES: [&str; 4] = ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"];

/// The programs that read, make or load SSH keys.
pub(super) const KEY_PROGRAMS: [&str; 5] = [
    "ssh-keygen",
    "ssh-add",
    "ssh-agent",
    "ssh-keyscan",
    "ssh-copy-id",
];

/// The options of `ssh` that take a value.
pub(super) const SSH_VALUE_OPTIONS: &str = "BbcDEeFIiJLlmOoPpQRSWw";
/// The options of `scp` and `sftp` that take a value.
pub(super) const SCP_VALUE_OPTIONS: &str = "BbcDFiJloPRSsX";

/// Looks at one simple command: its program, through wrappers and nested
/// commands, and every word for SSH files.
pub(super) fn judge_segment(
    segment: &Segment,
    own: &[Vec<String>],
    depth: usize,
    found: &mut Found,
) {
    found.take(strongest(
        segment
            .words
            .iter()
            .chain(segment.targets.iter())
            .map(|word| word_named(word)),
    ));
    if starts_claude_with_other_settings(&segment.words) {
        found.dangers.push(Danger::Pattern(Pattern::MimirVariables));
    }
    for target in &segment.targets {
        if is_disk_device(target) {
            found.dangers.push(Danger::Pattern(Pattern::DdDevice));
        }
    }
    if segment.piped && runs_shell(&segment.words, true) {
        found.dangers.push(Danger::Pattern(Pattern::PipeToShell));
    }
    // For this command and what it wraps; a command nested in it says for
    // itself how it was read.
    let around = std::mem::replace(&mut found.flat, segment.flat);
    judge_words(&segment.words, own, depth, found);
    // Braces are written out into words of their own before a shell looks
    // for the program: `{rm,-rf,x}` is `rm -rf x`.
    if segment.words.iter().any(|word| word.contains('{')) {
        let written: Vec<String> = segment
            .words
            .iter()
            .flat_map(|word| expand_braces(word).unwrap_or_else(|| vec![word.clone()]))
            .collect();
        if written != segment.words {
            judge_words(&written, own, depth, found);
        }
    }
    found.flat = around;
}

/// Wrappers whose first plain word is a value of their own, and the
/// program the next one: `timeout 5s cmd`, `flock file cmd`, `chroot dir
/// cmd`, `sg group cmd`, `setarch arch cmd`.
pub(super) const WRAPPERS_WITH_A_VALUE: [&str; 5] = ["timeout", "flock", "chroot", "sg", "setarch"];

/// Interpreters that read their program from their input where they are
/// handed none ([`runs_shell`]).
const INTERPRETERS: [&str; 8] = [
    "python", "python3", "perl", "ruby", "node", "nodejs", "php", "lua",
];

/// Whether the program of these words (after keywords, assignments and
/// wrappers) is a shell that reads its commands from its input, or
/// `source`. `piped`: the words stand behind a pipe; then an interpreter
/// that is handed no script and no code counts as well (`curl x |
/// python3`; finding L10 of the third review of the judge, 24 December
/// 2026). A here-document into one is its script written out, and does not.
pub(super) fn runs_shell(words: &[String], piped: bool) -> bool {
    // The answer is worked out once for every place, from the end: one
    // pass, and no bound to run over (tried word by word behind each
    // wrapper, the work grew without end for wrappers in a row).
    let count = words.len();
    // The words from this place on, taken as a command, run a shell.
    let mut runs = vec![false; count + 1];
    // Where the program of the words from this place on stands
    // ([`program_start`]).
    let mut program = vec![count; count + 1];
    // From this place on: a short cluster that ends in `c`, and the first
    // one that holds a `c`. A shell has its option `-c` where the first
    // such cluster has a word behind it, or any cluster ends in `c`.
    let mut ends_in_c = vec![false; count + 1];
    let mut first_c: Vec<Option<usize>> = vec![None; count + 1];
    for at in (0..count).rev() {
        let word = words[at].as_str();
        let cluster = is_short_cluster(word);
        ends_in_c[at] = ends_in_c[at + 1] || (cluster && word.ends_with('c'));
        first_c[at] = if cluster && word[1..].contains('c') {
            Some(at)
        } else {
            first_c[at + 1]
        };
        // `time` takes `-p` and `--` in front of its command.
        let of_time = matches!(word, "-p" | "--") && at > 0 && words[at - 1] == "time";
        program[at] = if KEYWORDS.contains(&word) || is_assignment(word) || of_time {
            program[at + 1]
        } else {
            at
        };
        let start = program[at];
        runs[at] = start < count && {
            let name = base_name(&words[start]);
            if WRAPPERS.contains(&name) {
                wraps_a_shell(words, start, name, &runs)
            } else {
                let has_c = ends_in_c[start + 1]
                    || first_c[start + 1].is_some_and(|place| place + 1 < count);
                let reads_input = piped
                    && INTERPRETERS.contains(&name)
                    && words[start + 1..].iter().all(|argument| {
                        argument == "-"
                            || (argument.len() > 1
                                && argument.starts_with('-')
                                && !argument.contains(['c', 'e', 'E', 'm', 'n', 'p', 'r']))
                    });
                (SHELLS.contains(&name) && !has_c) || name == "source" || name == "." || reads_input
            }
        };
    }
    runs[0]
}

/// Whether the program a wrapper at this place runs is one that runs a
/// shell (`runs`: the answer for every place behind it). The program is
/// the first word behind the wrapper that is no option and no value: a
/// word right behind an option may be that option's value (`sudo -u root
/// bash`), and so may a number (`timeout 5 bash`, `nice 10 bash`) and the
/// first plain word of [`WRAPPERS_WITH_A_VALUE`]; each of those is tried
/// and passed over. Behind the program its own arguments begin, and a
/// word among them that is the name of a shell is an argument: `git
/// ls-files | xargs grep -l bash` and `… | sudo tee sh` pipe nothing into
/// a shell (finding J18 of the review of 24 December 2026: any later word
/// was tried).
fn wraps_a_shell(words: &[String], wrapper: usize, name: &str, runs: &[bool]) -> bool {
    let mut values = usize::from(WRAPPERS_WITH_A_VALUE.contains(&name));
    let mut behind_option = false;
    for (place, word) in words.iter().enumerate().skip(wrapper + 1) {
        if word.starts_with('-') {
            behind_option = true;
            continue;
        }
        // Assignments in front of a program are read with it.
        if runs[place] {
            return true;
        }
        if is_assignment(word) {
            return false;
        }
        let may_be_a_value = std::mem::take(&mut behind_option)
            || word.starts_with(|first: char| first.is_ascii_digit());
        if may_be_a_value {
            continue;
        }
        if values > 0 {
            values -= 1;
            continue;
        }
        // The program, and it runs no shell.
        return false;
    }
    false
}

/// Where the program of a command stands: after keywords and assignments.
pub(super) fn program_start(words: &[String]) -> Option<usize> {
    words
        .iter()
        .position(|word| !KEYWORDS.contains(&word.as_str()) && !is_assignment(word))
}

/// Looks at the words of one command for dangers: at each program it
/// runs, found by the one routine that says what a command runs
/// ([`program::walk`]: behind assignments, keywords and wrappers with
/// their options), and at each command line it hands on (`sh -c`, `eval`,
/// `env -S`). Before, the program was the first word that is no keyword
/// and no assignment, and `time -p rm x` ran `-p` (findings L1 and S1 of
/// the reviews of 24 December 2026).
fn judge_words(words: &[String], own: &[Vec<String>], depth: usize, found: &mut Found) {
    found.steps += 1;
    if depth > MAX_DEPTH || found.steps > MAX_STEPS {
        found.too_deep = true;
        return;
    }
    let mut read = program::Walk::default();
    program::walk(words, 0, &mut read);
    if read.over {
        // More wrappers in a row than are followed.
        found.too_deep = true;
    }
    // A command with anything in front of its program is never simple: a
    // rule for `time` or `!` would cover any program.
    if !found.flat && read.programs.first() != Some(&0) {
        found.inline_code = true;
    }
    for line in &read.lines {
        judge_nested(line, own, depth, found);
    }
    for start in read.programs {
        judge_program(&words[start..], own, depth, found);
    }
}

/// Looks at one program of a command and its arguments for dangers.
/// `words` begin with the program.
fn judge_program(words: &[String], own: &[Vec<String>], depth: usize, found: &mut Found) {
    let Some((first, arguments)) = words.split_first() else {
        return;
    };
    let program = base_name(first);

    // The bar list of a host.
    found.barred |= found
        .bar
        .iter()
        .any(|rule| bar::names(rule, program, arguments));
    // The user's own patterns: a command that begins with their words,
    // the program compared by its name.
    for pattern in own {
        if !pattern.is_empty()
            && words.len() >= pattern.len()
            && base_name(&words[0]) == base_name(&pattern[0])
            && words[1..pattern.len()] == pattern[1..]
        {
            found.dangers.push(Danger::Own(pattern.clone()));
        }
    }
    if arguments.iter().any(|word| word == "--no-preserve-root") {
        found.dangers.push(Danger::Pattern(Pattern::RecursiveRoot));
    }
    if AS_ANOTHER_USER.contains(&program) {
        found.dangers.push(Danger::Pattern(Pattern::Sudo));
    }
    if reach::drives_a_terminal(program, arguments, found.flat) {
        // Behind its name anything can follow, and what it does happens in
        // another terminal: never simple.
        found.dangers.push(Danger::Pattern(Pattern::OtherTerminal));
        found.inline_code = true;
    }
    if clears_environment(program, arguments) {
        found.dangers.push(Danger::Pattern(Pattern::MimirVariables));
    }
    if WRAPPERS.contains(&program) {
        // A wrapper runs another program: a rule for its name would cover
        // any. What it runs is looked at by `judge_words`, which follows
        // it there.
        found.inline_code = true;
    }
    if recalled::runs_what_is_not_there(program, arguments) {
        // What runs does not stand here (`fc -s`, `source x`, `eval …`), so
        // no rule and no switch for simple commands covers it (finding H1 of
        // the second review of auto mode).
        found.inline_code = true;
    }
    if takes_code(program, arguments) {
        found.inline_code = true;
        // Only as a shell hands it on: without its quotes code is in pieces.
        if !found.flat && code::reaches_a_terminal(program, arguments) {
            found.dangers.push(Danger::Pattern(Pattern::OtherTerminal));
        }
    }
    match program {
        "rm" => found.dangers.push(Danger::Remove),
        "shred" | "unlink" => found.dangers.push(Danger::Pattern(Pattern::Delete)),
        "find" => {
            // What stands behind `-exec` is looked at by `judge_words`.
            if arguments.iter().any(|word| word == "-delete") {
                found.dangers.push(Danger::Pattern(Pattern::Delete));
            }
        }
        "chmod" | "chown" | "chgrp" => {
            let recursive = arguments.iter().any(|word| {
                word == "--recursive"
                    || (word.starts_with('-') && !word.starts_with("--") && word.contains('R'))
            });
            if recursive && arguments.iter().any(|word| is_root_or_home(word)) {
                found.dangers.push(Danger::Pattern(Pattern::RecursiveRoot));
            }
        }
        "wipefs" | "fdisk" | "sfdisk" | "parted" | "mkswap" | "cfdisk" | "sgdisk" => {
            found.dangers.push(Danger::Pattern(Pattern::Disk));
        }
        name if name.starts_with("mkfs") => found.dangers.push(Danger::Pattern(Pattern::Disk)),
        "dd" => {
            if arguments
                .iter()
                .any(|word| word.strip_prefix("of=").is_some_and(is_disk_device))
            {
                found.dangers.push(Danger::Pattern(Pattern::DdDevice));
            }
        }
        "shutdown" | "reboot" | "poweroff" | "halt" => {
            found.dangers.push(Danger::Pattern(Pattern::Shutdown));
        }
        "init" | "telinit" => {
            if arguments.iter().any(|word| word == "0" || word == "6") {
                found.dangers.push(Danger::Pattern(Pattern::Shutdown));
            }
        }
        "systemctl" | "loginctl" => {
            if arguments.iter().any(|word| {
                matches!(
                    word.as_str(),
                    "poweroff" | "reboot" | "halt" | "kexec" | "soft-reboot"
                )
            }) {
                found.dangers.push(Danger::Pattern(Pattern::Shutdown));
            }
        }
        "git" => {
            if let Some(push) = arguments.iter().position(|word| word == "push") {
                let after = &arguments[push + 1..];
                if after.iter().any(|word| {
                    matches!(
                        word.as_str(),
                        "--force" | "-f" | "--force-with-lease" | "--mirror" | "--delete" | "-d"
                    ) || word.starts_with("--force-with-lease=")
                        || word.starts_with("--force-if-includes")
                        || word.starts_with('+')
                        || (word.starts_with('-')
                            && !word.starts_with("--")
                            && (word.contains('f') || word.contains('d')))
                }) {
                    found.dangers.push(Danger::Pattern(Pattern::ForcePush));
                }
            }
            // Every spelling the bar list knows: a long option by any
            // beginning (`--forc`, `--del`, `--m`), and a refspec that
            // deletes (`:branch`). One notion for the question and for
            // the bar (finding L7 of the third review of the judge, 24
            // December 2026).
            if bar::forces_or_deletes(arguments) {
                found.dangers.push(Danger::Pattern(Pattern::ForcePush));
            }
        }
        "ssh" | "slogin" | "autossh" => {
            found.dangers.push(Danger::Remote);
            // Lending the agent, forwarding a port, a tunnel, any `-o`:
            // more than reaching a machine.
            if program == "autossh" || !is_plain_ssh(arguments) {
                found.inline_code = true;
            }
            let rest = ssh_options(arguments, SSH_VALUE_OPTIONS, found);
            // What `ssh` runs on the host is a command line too: the words
            // after the host, and after the options `ssh` reads there as
            // well.
            if let Some((_, after)) = rest.split_first() {
                let remote = ssh_options(after, SSH_VALUE_OPTIONS, found);
                if !remote.is_empty() {
                    judge_nested(&remote.join(" "), own, depth, found);
                }
            }
        }
        "scp" | "sftp" => {
            // Files of this machine may go with it: never "only reaches".
            found.dangers.push(Danger::Remote);
            found.inline_code = true;
            ssh_options(arguments, SCP_VALUE_OPTIONS, found);
        }
        "sshfs" => {
            found.dangers.push(Danger::Remote);
            found.inline_code = true;
            ssh_options(arguments, "op", found);
        }
        "mosh" => {
            found.dangers.push(Danger::Remote);
            found.inline_code = true;
            for word in arguments {
                if let Some(ssh) = word.strip_prefix("--ssh=") {
                    judge_nested(ssh, own, depth, found);
                }
            }
        }
        "rsync" => {
            let mut remote = false;
            let mut index = 0;
            while index < arguments.len() {
                let word = &arguments[index];
                let shell = if word == "-e" || word == "--rsh" {
                    index += 1;
                    arguments.get(index).map(String::as_str)
                } else {
                    word.strip_prefix("--rsh=")
                        .or_else(|| word.strip_prefix("-e").filter(|rest| !rest.is_empty()))
                };
                if let Some(shell) = shell {
                    remote = true;
                    judge_nested(shell, own, depth, found);
                } else if !word.starts_with('-') && (word.contains(':') || word.contains("://")) {
                    remote = true;
                }
                index += 1;
            }
            if remote {
                found.dangers.push(Danger::Remote);
                found.inline_code = true;
            }
        }
        _ => {}
    }
}

/// Whether a program is handed code in its arguments: an interpreter with
/// its option for a script in a word (`python -c`, `perl -e`, `node -e`),
/// `awk` and `sed`, whose first argument is their program, an editor with a
/// command (`vim -c`, `vim +…`), and `git -c`, which can name programs to
/// run. Behind the name of such a program anything can follow, so a command
/// with it is never simple: no rule and no switch of a pane covers it.
fn takes_code(program: &str, arguments: &[String]) -> bool {
    let option = |short: &[char], long: &[&str]| {
        arguments.iter().any(|word| {
            long.contains(&word.as_str())
                || long.iter().any(|name| {
                    word.strip_prefix(name)
                        .is_some_and(|rest| rest.starts_with('='))
                })
                || (is_short_cluster(word) && word[1..].contains(short))
        })
    };
    let numbered = |name: &str| {
        program
            .strip_prefix(name)
            .is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit() || c == '.'))
    };
    if numbered("python") || numbered("pypy") {
        return option(&['c'], &[]);
    }
    if numbered("perl") {
        return option(&['e', 'E'], &[]);
    }
    if numbered("ruby") || numbered("lua") || numbered("luajit") {
        return option(&['e'], &[]);
    }
    if numbered("php") {
        return option(&['r'], &[]);
    }
    match program {
        "node" | "nodejs" | "deno" | "bun" => {
            option(&['e', 'p'], &["--eval", "--print"])
                || arguments.first().is_some_and(|word| word == "eval")
        }
        "expect" => option(&['c'], &[]),
        "awk" | "gawk" | "mawk" | "nawk" | "sed" | "gsed" => true,
        "vim" | "vi" | "nvim" | "view" | "ex" | "gvim" => {
            option(&['c', 'S', 's'], &["--cmd"])
                || arguments.iter().any(|word| word.starts_with('+'))
        }
        "emacs" | "emacsclient" => option(&['e', 'l', 'f'], &["--eval", "--load", "--funcall"]),
        "git" => arguments
            .iter()
            .take_while(|word| word.starts_with('-'))
            .any(|word| word == "-c" || word.starts_with("--exec-path") || word == "--config-env"),
        _ => false,
    }
}

/// Judges a command line that stands inside another one.
fn judge_nested(script: &str, own: &[Vec<String>], depth: usize, found: &mut Found) {
    if depth + 1 > MAX_DEPTH {
        found.too_deep = true;
        return;
    }
    let strict = lex(script);
    for segment in strict.segments.iter().chain(flatten(script).iter()) {
        judge_segment(segment, own, depth + 1, found);
    }
    if has_fork_bomb(script) {
        found.dangers.push(Danger::Pattern(Pattern::ForkBomb));
    }
}

/// The options of `ssh` that only say how to reach the host: the port and
/// the user (with a value), a terminal or none, quiet, verbose, the
/// address family, compression.
const PLAIN_SSH_OPTIONS: &str = "pltTqv46C";

/// Whether the options of an `ssh` are all of [`PLAIN_SSH_OPTIONS`], up to
/// the command for the host: `ssh` takes options behind the name of the
/// host as well (`ssh host -A`), until a word that is none.
fn is_plain_ssh(arguments: &[String]) -> bool {
    let mut index = 0;
    let mut host = false;
    while index < arguments.len() {
        let word = &arguments[index];
        let Some(cluster) = word.strip_prefix('-').filter(|rest| !rest.is_empty()) else {
            if host {
                return true;
            }
            host = true;
            index += 1;
            continue;
        };
        if word == "--" {
            return true;
        }
        for (position, option) in cluster.char_indices() {
            if !PLAIN_SSH_OPTIONS.contains(option) {
                return false;
            }
            if option == 'p' || option == 'l' {
                if cluster[position + 1..].is_empty() {
                    index += 1;
                }
                break;
            }
        }
        index += 1;
    }
    true
}

/// Reads the options of `ssh` and its kin. A key file (`-i`, or `-o` with
/// `IdentityFile` or `CertificateFile`) is refused. Returns the words after
/// the options: the host first.
pub(super) fn ssh_options<'a>(
    arguments: &'a [String],
    with_value: &str,
    found: &mut Found,
) -> &'a [String] {
    let mut index = 0;
    while index < arguments.len() {
        let word = &arguments[index];
        if word == "--" {
            return &arguments[index + 1..];
        }
        let Some(cluster) = word.strip_prefix('-').filter(|rest| !rest.is_empty()) else {
            return &arguments[index..];
        };
        for (position, option) in cluster.char_indices() {
            if option == 'i' {
                found.refused = true;
            }
            if with_value.contains(option) {
                let inline = &cluster[position + option.len_utf8()..];
                let value = if inline.is_empty() {
                    index += 1;
                    arguments.get(index).map(String::as_str).unwrap_or("")
                } else {
                    inline
                };
                if option == 'o' && names_key_option(value) {
                    found.refused = true;
                }
                // An option that has a program run on this machine, or a
                // file of options that may: the command does more than
                // reach another machine, so it is never simple.
                if runs_program_here(option, value) {
                    found.inline_code = true;
                }
                break;
            }
        }
        index += 1;
    }
    &[]
}

/// Whether an option of `ssh`, `scp` or `sftp` with this value has a
/// program run on this machine: `-o` with `ProxyCommand`, `LocalCommand`
/// (and the switch that permits it), `KnownHostsCommand` or anything of
/// `Match`; `-F` and `-o Include`, a file of options that can hold any of
/// them; `-S`, the program `scp` and `sftp` use in place of `ssh`. (`ssh`
/// takes `-S` for a socket; a command with it is asked about all the
/// same.)
fn runs_program_here(option: char, value: &str) -> bool {
    match option {
        'F' | 'S' => true,
        'o' => {
            let name: String = value
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_alphabetic())
                .collect::<String>()
                .to_ascii_lowercase();
            matches!(
                name.as_str(),
                "proxycommand"
                    | "localcommand"
                    | "permitlocalcommand"
                    | "knownhostscommand"
                    | "match"
                    | "include"
                    | "pkcs11provider"
                    | "securitykeyprovider"
                    | "xauthlocation"
            )
        }
        _ => false,
    }
}

/// Whether an option for `ssh -o` names a key file.
pub(super) fn names_key_option(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.contains("identityfile") || lower.contains("certificatefile")
}
