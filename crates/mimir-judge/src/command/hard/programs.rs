//! The programs of a command line in a pane in auto mode, each with what it
//! is asked about for beyond the fixed patterns.
//!
//! The commands and their programs are those of [`super::super::program`]:
//! behind assignments, keywords and wrappers, in the script of `sh -c` and
//! `eval`, in substitutions, and here also in the command `ssh` hands to a
//! host. What stands in the text of an interpreter, in a script or in a
//! container is not read (`docs/SPEC.md`, "Was der Richter nie sieht").

use super::super::own_directory::{recurses, Behind};
use super::super::place::{is_a_number, relative_of, DIRECTORY_OPTIONS};
use super::super::program::CommandWord;
use super::super::segment::{ssh_options, SSH_VALUE_OPTIONS};
use super::super::whole_home::operands;
use super::super::{
    base_name, is_short_cluster, lex, recalled, Found, MAX_DEPTH, MAX_STEPS, SHELLS, WRAPPERS,
};
use super::ground::{targets, Target};
use super::lasting::{lasts, sets_a_lasting_variable, sets_what_runs_later};
use super::steps::{climbs, Step, Steps};
use super::writes::{taking, writing, writing_into, Sorted};
use super::HardLimit;
use crate::names;

/// Programs that change a disk, a file system, a volume or what is mounted.
/// `mkfs*` and `fsck*` are known by how they begin.
const DISK: [&str; 42] = [
    "mke2fs",
    "mkdosfs",
    "mkntfs",
    "mkswap",
    "blkdiscard",
    "wipefs",
    "fdisk",
    "sfdisk",
    "cfdisk",
    "gdisk",
    "sgdisk",
    "cgdisk",
    "parted",
    "partprobe",
    "partx",
    "cryptsetup",
    "hdparm",
    "sdparm",
    "sg_format",
    "nvme",
    "badblocks",
    "tune2fs",
    "resize2fs",
    "e2fsck",
    "debugfs",
    "pvcreate",
    "pvremove",
    "vgcreate",
    "vgremove",
    "lvcreate",
    "lvremove",
    "lvresize",
    "dmsetup",
    "mdadm",
    "zpool",
    "zfs",
    "losetup",
    "mount",
    "umount",
    "swapon",
    "swapoff",
    "flashrom",
];

/// Programs that run something as another user, or out of reach of the pane
/// it was started in.
const ELSEWHERE: [&str; 17] = [
    "sudo",
    "sudoedit",
    "su",
    "doas",
    "pkexec",
    "run0",
    "systemd-run",
    "runuser",
    "machinectl",
    "sg",
    "newgrp",
    "setpriv",
    "chroot",
    "nsenter",
    "unshare",
    "visudo",
    "passwd",
];

/// The programs for containers that take the options of `docker`.
const CONTAINERS: [&str; 4] = ["docker", "podman", "nerdctl", "docker-compose"];
/// Their options that let a container out: a directory of the host, a
/// device, more rights, or a namespace of the host.
const OUT_OF_CONTAINER: [&str; 14] = [
    "--volume",
    "--mount",
    "--volumes-from",
    "--privileged",
    "--device",
    "--cap-add",
    "--security-opt",
    "--pid",
    "--ipc",
    "--uts",
    "--userns",
    "--cgroupns",
    "--network",
    "--net",
];

/// What one line was read to.
pub(super) struct Look<'a> {
    homes: &'a [&'a str],
    /// How many commands were looked at.
    steps: usize,
    pub(super) hard: Vec<HardLimit>,
}

impl<'a> Look<'a> {
    pub(super) fn new(homes: &'a [&'a str]) -> Self {
        Self {
            homes,
            steps: 0,
            hard: Vec::new(),
        }
    }

    fn found(&mut self, limit: Option<HardLimit>) {
        self.hard.extend(limit);
    }

    /// Reads a line, and every line inside it. `floor` is the directory
    /// "below" is counted from where the line begins; each of its commands
    /// has its own ([`Steps`]).
    pub(super) fn line(&mut self, text: &str, floor: Option<&str>, depth: usize) {
        let steps = Steps::of(text, floor, self.homes);
        self.steps += steps.each.len() + steps.substitutions.len() + 1;
        if depth > MAX_DEPTH || self.steps > MAX_STEPS {
            self.hard.push(HardLimit::Unread);
            return;
        }
        for segment in &lex(text).segments {
            for output in &segment.outputs {
                self.output(output, &steps);
            }
        }
        for step in &steps.each {
            self.step(step, depth);
        }
        for line in &steps.substitutions {
            self.line(line, steps.standing(), depth + 1);
        }
    }

    /// A file a redirection of the line writes. Which command it belongs to
    /// is not asked: it has to do from every directory the line runs in.
    fn output(&mut self, output: &str, steps: &Steps) {
        if steps.moves && climbs(output) {
            self.found(writing(output, None, self.homes));
        }
        for floor in &steps.floors {
            self.found(writing(output, floor.as_deref(), self.homes));
        }
    }

    /// One command of a line, with every program it runs.
    fn step(&mut self, step: &Step, depth: usize) {
        let words = step.words();
        let floor = step.floor.as_deref();
        if floor.is_none() && words.iter().any(|word| begins_in_mimirs(word)) {
            self.hard.push(HardLimit::OwnNames);
        }
        if step.found.programs.is_empty() && sets_a_lasting_variable(&words) {
            self.hard.push(HardLimit::Lasts);
        }
        if self.hands_on_unread(step) {
            self.hard.push(HardLimit::Unread);
        }
        let here = self.stands_in(&words, floor);
        let here = here.as_deref();
        // Behind one of these the paths come from a pipe.
        let mut fed = false;
        for at in &step.found.programs {
            let program = base_name(words[*at]);
            let arguments = &words[*at + 1..];
            self.program(program, arguments, (floor, here), fed, step.command.piped);
            if is_ssh(program) {
                if let Some(remote) = remote_line(arguments) {
                    // Where a login begins on a host nobody told.
                    self.line(&remote, None, depth + 1);
                }
            }
            fed |= is_fed_by(program);
        }
        for line in &step.found.lines {
            self.line(line, if fed { None } else { here }, depth + 1);
        }
    }

    /// Whether a command hands words on to be read as a command that are
    /// not on the line: `eval`, a shell or `ssh` with a word the shell fills
    /// in first, a shell or a wrapper whose words come from a pipe, and `{}`
    /// in a script `find` or `xargs` puts a name into.
    fn hands_on_unread(&self, step: &Step) -> bool {
        let raw: Vec<&str> = step.command.words.iter().map(CommandWord::raw).collect();
        let last = step.found.programs.last();
        let mut fed = false;
        for at in &step.found.programs {
            let program = base_name(step.command.words[*at].text());
            let is_shell = SHELLS.contains(&program) || matches!(program, "eval" | "su");
            if (is_shell || is_ssh(program))
                && raw[*at + 1..]
                    .iter()
                    .any(|word| recalled::is_filled_in(word))
            {
                return true;
            }
            // A wrapper at the end runs what the pipe names, and a program
            // of many commands takes its first word from there.
            let runs_the_pipe = last == Some(at)
                && (WRAPPERS.contains(&program)
                    || (matches!(program, "git" | "find" | "docker" | "podman")
                        && raw.len() == *at + 1));
            if fed && (is_shell || is_ssh(program) || runs_the_pipe) {
                return true;
            }
            fed |= is_fed_by(program);
        }
        step.found.lines.iter().any(|line| line.contains("{}"))
    }

    /// Where one command runs that is told by an option of its own (`git -C
    /// x`, `make --directory=x`): below the floor or nowhere that is known.
    fn stands_in(&self, words: &[&str], floor: Option<&str>) -> Option<String> {
        let floor = floor?;
        let mut here = floor.to_owned();
        for (at, word) in words.iter().enumerate() {
            let named = if *word == "-C" || DIRECTORY_OPTIONS.contains(word) {
                words.get(at + 1).copied()
            } else if let Some(glued) = word.strip_prefix("-C") {
                Some(glued)
            } else {
                word.split_once('=')
                    .filter(|(option, _)| DIRECTORY_OPTIONS.contains(option))
                    .map(|(_, directory)| directory)
            };
            let Some(named) = named.filter(|named| !named.starts_with('-') && !is_a_number(named))
            else {
                continue;
            };
            match targets(named, Some(&here), self.homes).as_slice() {
                [Target::Floor] => {}
                [Target::Below(below)] => here = format!("{here}/{below}"),
                _ => return None,
            }
        }
        Some(here)
    }

    /// One program with its arguments. `floors`: that of the line, and the
    /// directory the command itself says it runs in.
    fn program(
        &mut self,
        program: &str,
        arguments: &[&str],
        floors: (Option<&str>, Option<&str>),
        fed: bool,
        piped: bool,
    ) {
        let (outer, here) = floors;
        let homes = self.homes;
        if DISK.contains(&program) || program.starts_with("mkfs") || program.starts_with("fsck") {
            self.hard.push(HardLimit::Disk);
        }
        if ELSEWHERE.contains(&program) {
            self.hard.push(HardLimit::OtherUser);
        }
        if CONTAINERS.contains(&program) && leaves_its_container(arguments) {
            self.hard.push(HardLimit::Container);
        }
        if lasts(program, arguments) {
            self.hard.push(HardLimit::Lasts);
        }
        // `parallel` hands every line of its input to a shell.
        // (The line of `eval` is read like any other.)
        let is_unread = program != "eval" && recalled::runs_what_is_not_there(program, arguments);
        if is_unread || program == "parallel" {
            self.hard.push(HardLimit::Unread);
        }
        if sets_what_runs_later(program, arguments) {
            self.hard.push(HardLimit::StartupFile);
        }
        if ends_others(program, arguments) {
            self.hard.push(HardLimit::Processes);
        }
        let before = self.hard.len();
        match program {
            "truncate" => self.hard.push(HardLimit::Overwrites),
            "chmod" | "chown" | "chgrp" => self.rights(program, arguments, here),
            "git" => self.cleaning(arguments, here),
            "rsync" => self.mirroring(arguments, here),
            "cp" | "install" | "ln" | "mv" => self.copying(program, arguments, here),
            "tee" => {
                for file in Sorted::of(arguments, "", &[]).plain {
                    self.found(writing(file, here, homes));
                }
            }
            "dd" => {
                for file in arguments.iter().filter_map(|word| word.strip_prefix("of=")) {
                    self.found(writing(file, here, homes));
                }
            }
            // `-E` is a flag for `sed` and takes a script for `perl`.
            "sed" | "gsed" => self.editing(arguments, "efl", here),
            "perl" => self.editing(arguments, "eE", here),
            "tar" | "bsdtar" | "unzip" | "cpio" | "7z" | "7za" | "7zr" => {
                self.unpacking(program, arguments, outer);
            }
            "curl" | "wget" => self.fetching(program, arguments, here),
            "patch" | "split" | "csplit" => self.found(writing(".", here, homes)),
            "fd" | "fdfind" => {
                let runs = |word: &&str| {
                    word.starts_with("--exec")
                        || (is_short_cluster(word) && word.contains(['x', 'X']))
                };
                if arguments.iter().any(runs) {
                    self.hard.push(HardLimit::Unread);
                }
            }
            "find" => {
                if arguments
                    .iter()
                    .any(|word| word.starts_with("-fprint") || *word == "-fls")
                {
                    self.hard.push(HardLimit::Overwrites);
                }
            }
            _ => {
                self.walking(program, arguments, here, fed, piped);
                return;
            }
        }
        // What it is given stands in the pipe and not on the line.
        if fed && !matches!(program, "git" | "curl" | "wget" | "find") {
            self.hard.push(HardLimit::Unread);
        }
        if self.hard.len() == before {
            self.walking(program, arguments, here, fed, piped);
        }
    }

    /// A program that walks a tree and is given a place nobody can name.
    /// That it takes a home or something of Mimir's with it is the pattern
    /// `own_directory`, wherever the directory is known.
    fn walking(
        &mut self,
        program: &str,
        arguments: &[&str],
        here: Option<&str>,
        fed: bool,
        piped: bool,
    ) {
        let mut options = Behind::default();
        for word in arguments {
            options.option(word);
        }
        if !recurses(program, &options) {
            return;
        }
        let (places, alone) = operands(program, arguments);
        let reads_the_pipe = piped && matches!(program, "rg" | "ag" | "ack");
        let unknown = |word: &str| {
            word.contains(['$', '`']) || (here.is_none() && relative_of(word).is_some())
        };
        let is_unknown = places
            .iter()
            .filter_map(|at| arguments.get(*at))
            .any(|word| !word.starts_with('-') && unknown(word));
        if fed || is_unknown || (alone && here.is_none() && !reads_the_pipe) {
            self.hard.push(HardLimit::WalksTree);
        }
    }

    /// `chmod`, `chown` and `chgrp` of a whole tree.
    fn rights(&mut self, program: &str, arguments: &[&str], here: Option<&str>) {
        let sorted = Sorted::of(arguments, "", &[]);
        if !sorted.has(&["R", "--recursive"]) {
            return;
        }
        // The first word says the rights or the owner, unless a file is the
        // example, or the rights are written like an option (`-w`).
        let is_said = sorted.has(&["--reference"])
            || (program == "chmod" && sorted.has(&["r", "w", "x", "X", "s", "t"]));
        for tree in sorted.plain.iter().skip(usize::from(!is_said)) {
            self.found(taking(tree, true, here, self.homes));
        }
    }

    /// `git clean`: deletes what is not in the repository, from where it
    /// stands down.
    fn cleaning(&mut self, arguments: &[&str], here: Option<&str>) {
        let Some(at) = arguments.iter().position(|word| *word == "clean") else {
            return;
        };
        let sorted = Sorted::of(&arguments[at + 1..], "e", &["--exclude"]);
        if sorted.has(&["n", "--dry-run"]) {
            return;
        }
        if here.is_none() {
            self.hard.push(HardLimit::Overwrites);
        }
        for path in &sorted.plain {
            self.found(taking(path, true, here, self.homes));
        }
    }

    /// `rsync`: what it deletes, and where it writes.
    fn mirroring(&mut self, arguments: &[&str], here: Option<&str>) {
        let deletes = |word: &&str| {
            word.starts_with("--del")
                || word.starts_with("--remove-s")
                || word.starts_with("--write")
        };
        if arguments.iter().any(deletes) {
            self.hard.push(HardLimit::Overwrites);
        }
        let last = arguments.iter().rev().find(|word| !word.starts_with('-'));
        // On another machine the user of that machine writes.
        if let Some(target) = last.filter(|target| !target.contains(':')) {
            self.found(writing_into(target, here, self.homes));
        }
    }

    /// `cp`, `install`, `ln` and `mv`: where they write, and what `mv` takes
    /// away.
    fn copying(&mut self, program: &str, arguments: &[&str], here: Option<&str>) {
        let sorted = Sorted::of(
            arguments,
            "tSmog",
            &[
                "--target-directory",
                "--suffix",
                "--mode",
                "--owner",
                "--group",
            ],
        );
        let into = sorted.values_of(&["t", "--target-directory"]);
        let mut sources = sorted.plain.clone();
        let target = match into.first() {
            Some(directory) => Some(*directory),
            None if sources.len() > 1 => sources.pop(),
            None => None,
        };
        let target = target.unwrap_or(".");
        self.found(writing(target, here, self.homes));
        // Where the target is a directory each source keeps its name there:
        // `cp .bashrc ~` writes `~/.bashrc`. Of a whole tree, and of a name
        // that is not written out, nobody can tell which.
        let is_a_tree = sorted.has(&["r", "R", "a", "--recursive", "--archive"]);
        for source in &sources {
            let name = base_name(source.trim_end_matches('/'));
            let is_written = !name.is_empty()
                && !matches!(name, "." | "..")
                && !name.contains(['$', '`', '{', '\\', '*', '?', '[']);
            if is_written {
                let there = format!("{}/{name}", target.trim_end_matches('/'));
                self.found(writing(&there, here, self.homes));
            }
            if is_a_tree || !is_written {
                self.found(writing_into(target, here, self.homes));
            }
        }
        if program == "mv" {
            for source in sources {
                self.found(taking(source, false, here, self.homes));
            }
        }
    }

    /// `sed -i` and `perl -i`: the files they change in place.
    fn editing(&mut self, arguments: &[&str], with_value: &str, here: Option<&str>) {
        let sorted = Sorted::of(arguments, with_value, &["--expression", "--file"]);
        if !sorted.has(&["i", "--in-place"]) {
            return;
        }
        let script = sorted
            .values
            .iter()
            .any(|(name, _)| matches!(*name, "e" | "E" | "f" | "--expression" | "--file"));
        for file in sorted.plain.iter().skip(usize::from(!script)) {
            self.found(writing(file, here, self.homes));
        }
    }

    /// The programs that unpack: where to. `outer` is the floor of the line:
    /// their own option names the place they write into.
    fn unpacking(&mut self, program: &str, arguments: &[&str], outer: Option<&str>) {
        let first = arguments.first().copied().unwrap_or_default();
        match program {
            "tar" | "bsdtar" => {
                let runs = |word: &&str| {
                    word.starts_with("--to-command")
                        || word.starts_with("--checkpoint-action")
                        || word.starts_with("--use-compress")
                };
                if arguments.iter().any(runs) {
                    self.hard.push(HardLimit::Unread);
                }
                let letters = |word: &str| !word.starts_with("--") && word.contains('x');
                let unpacks = letters(first)
                    || arguments.iter().any(|word| {
                        matches!(*word, "--extract" | "--get")
                            || (is_short_cluster(word) && word.contains('x'))
                    });
                if !unpacks {
                    return;
                }
                if arguments.iter().any(|word| {
                    word.starts_with("--absolute") || (is_short_cluster(word) && word.contains('P'))
                }) {
                    self.hard.push(HardLimit::Overwrites);
                }
                let sorted = Sorted::of(arguments, "Cf", &["--directory", "--file"]);
                self.into(&sorted.values_of(&["C", "--directory"]), outer);
            }
            "unzip" => {
                let sorted = Sorted::of(arguments, "dP", &[]);
                if !sorted.has(&["l", "t", "v", "p", "Z"]) {
                    self.into(&sorted.values_of(&["d"]), outer);
                }
            }
            "cpio" => {
                if arguments.iter().any(|word| {
                    word.starts_with("--extract")
                        || word.starts_with("--pass")
                        || (is_short_cluster(word) && word.contains(['i', 'p']))
                }) {
                    self.hard.push(HardLimit::Overwrites);
                }
            }
            _ => {
                if matches!(first, "x" | "e") {
                    let into: Vec<&str> = arguments
                        .iter()
                        .filter_map(|word| word.strip_prefix("-o"))
                        .collect();
                    self.into(&into, outer);
                }
            }
        }
    }

    /// Writing into these directories, or where the command stands if there
    /// is none.
    fn into(&mut self, directories: &[&str], floor: Option<&str>) {
        if directories.is_empty() {
            self.found(writing_into(".", floor, self.homes));
        }
        for directory in directories {
            self.found(writing_into(directory, floor, self.homes));
        }
    }

    /// `curl` and `wget`: the file they write.
    fn fetching(&mut self, program: &str, arguments: &[&str], here: Option<&str>) {
        if program == "curl" {
            let sorted = Sorted::of(
                arguments,
                "AbcCdDeEFhHKmoPQrtTuUwxXyYz",
                &[
                    "--output",
                    "--output-dir",
                    "--header",
                    "--data",
                    "--data-raw",
                    "--data-binary",
                    "--request",
                    "--user",
                    "--url",
                    "--form",
                    "--user-agent",
                    "--write-out",
                    "--dump-header",
                    "--cookie-jar",
                    "--max-time",
                    "--connect-timeout",
                    "--retry",
                    "--proxy",
                    "--config",
                ],
            );
            let files = [
                "o",
                "--output",
                "--output-dir",
                "D",
                "--dump-header",
                "c",
                "--cookie-jar",
            ];
            for file in sorted.values_of(&files) {
                self.found(writing(file, here, self.homes));
            }
            for directory in sorted.values_of(&["--output-dir"]) {
                self.found(writing_into(directory, here, self.homes));
            }
            if sorted.has(&["O", "J", "--remote-name", "--remote-name-all"]) {
                self.found(writing(".", here, self.homes));
            }
            return;
        }
        let sorted = Sorted::of(
            arguments,
            "aAeiBDIlOoPQRtTUwX",
            &[
                "--output-document",
                "--output-file",
                "--append-output",
                "--directory-prefix",
                "--header",
                "--user-agent",
                "--post-data",
                "--input-file",
            ],
        );
        let files = [
            "O",
            "--output-document",
            "o",
            "--output-file",
            "a",
            "--append-output",
            "P",
            "--directory-prefix",
        ];
        for file in sorted.values_of(&files) {
            self.found(writing(file, here, self.homes));
        }
        for directory in sorted.values_of(&["P", "--directory-prefix"]) {
            self.found(writing_into(directory, here, self.homes));
        }
        if !sorted.has(&[
            "O",
            "--output-document",
            "P",
            "--directory-prefix",
            "--spider",
        ]) {
            self.found(writing(".", here, self.homes));
        }
    }
}

/// Whether a program hands a command to another machine.
fn is_ssh(program: &str) -> bool {
    matches!(program, "ssh" | "slogin" | "autossh")
}

/// Whether the words of what a program runs come from its input.
fn is_fed_by(program: &str) -> bool {
    matches!(program, "xargs" | "parallel")
}

/// The command `ssh` hands to the host, as one line; `None` where there is
/// none.
fn remote_line(arguments: &[&str]) -> Option<String> {
    let arguments: Vec<String> = arguments.iter().map(|word| (*word).to_owned()).collect();
    // What the options name was judged already; here they are only skipped.
    let mut skipped = Found::default();
    let (_, after) = ssh_options(&arguments, SSH_VALUE_OPTIONS, &mut skipped).split_first()?;
    let remote = ssh_options(after, SSH_VALUE_OPTIONS, &mut skipped);
    (!remote.is_empty()).then(|| remote.join(" "))
}

/// Whether a relative word begins in a directory called like one of
/// Mimir's: where nobody knows the directory it may be that one.
fn begins_in_mimirs(word: &str) -> bool {
    relative_of(word).is_some_and(|path| {
        let first = path.split('/').find(|name| !matches!(*name, "" | "."));
        first.is_some_and(names::is_a_directory)
    })
}

/// Whether a container is given a part of this machine.
fn leaves_its_container(arguments: &[&str]) -> bool {
    let Some(verb) = arguments.iter().position(|word| !word.starts_with('-')) else {
        return false;
    };
    let behind = &arguments[verb + 1..];
    behind.iter().enumerate().any(|(at, word)| {
        let name = word.split('=').next().unwrap_or(word);
        if matches!(name, "--network" | "--net") {
            let value = word
                .split_once('=')
                .map(|(_, value)| value)
                .or_else(|| behind.get(at + 1).copied());
            return value == Some("host");
        }
        OUT_OF_CONTAINER.contains(&name) || (is_short_cluster(word) && word.contains('v'))
    })
}

/// Whether a program ends processes it does not name one by one, or those
/// that hold the panes.
fn ends_others(program: &str, arguments: &[&str]) -> bool {
    match program {
        "kill" => arguments.iter().skip(1).any(|word| *word == "-1"),
        "pkill" | "killall" | "skill" => arguments.iter().any(|word| {
            word.contains("mimir")
                || word.contains("tmux")
                || word.starts_with("--u")
                || (is_short_cluster(word) && word.contains(['u', 'U']))
                || matches!(*word, "" | "." | ".*")
        }),
        _ => false,
    }
}
