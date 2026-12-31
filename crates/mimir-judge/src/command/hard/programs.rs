//! The programs of a command line in a pane in auto mode, each with what it
//! is asked about for beyond the fixed patterns.
//!
//! The commands and their programs are those of [`super::super::program`]:
//! behind assignments, keywords and wrappers, in the script of `sh -c` and
//! `eval`, in substitutions, and here also in the command `ssh` hands to a
//! host and in every line a program is handed in an option, a setting or a
//! variable ([`carriers`]). What they write is in [`super::written`], which
//! processes they end in [`super::processes`]. What stands in the text of an
//! interpreter, in a script or in a container is not read (`docs/SPEC.md`,
//! "Was der Richter nie sieht").

use super::super::own_directory::{recurses, Behind};
use super::super::place::{is_a_number, relative_of, Place, DIRECTORY_OPTIONS};
use super::super::program::CommandWord;
use super::super::whole_home::operands;
use super::super::{
    base_name, is_assignment, is_short_cluster, judge_at, lex, recalled, Danger, MAX_DEPTH,
    MAX_STEPS, SHELLS, WRAPPERS,
};
use super::carriers::{self, Carried, Words};
use super::ground::{targets, Target};
use super::lasting::{lasts, sets_a_lasting_variable, sets_what_runs_later};
use super::processes::ends_others;
use super::ssh::{is_ssh, remote_line};
use super::steps::{climbs, Step, Steps};
use super::unfinished::is_unfinished;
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
const ELSEWHERE: [&str; 20] = [
    "gosu",
    "su-exec",
    "capsh",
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
pub(super) const CONTAINERS: [&str; 4] = ["docker", "podman", "nerdctl", "docker-compose"];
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
    /// Where the line runs, and the user's own patterns: a line it carries is
    /// judged with both.
    place: &'a Place<'a>,
    own: &'a [Vec<String>],
    pub(super) homes: &'a [&'a str],
    /// How many commands were looked at, and how many lines they carry.
    steps: usize,
    carried: usize,
    pub(super) hard: Vec<HardLimit>,
}

/// How many carried lines are judged, all together. Each is read whole once
/// more; a line with more of them asks.
const MOST_CARRIED: usize = 64;

impl<'a> Look<'a> {
    pub(super) fn new(place: &'a Place<'a>, own: &'a [Vec<String>]) -> Self {
        Self {
            place,
            own,
            homes: place.homes,
            steps: 0,
            carried: 0,
            hard: Vec::new(),
        }
    }

    pub(super) fn found(&mut self, limit: Option<HardLimit>) {
        self.hard.extend(limit);
    }

    /// What a command hands another program to run ([`carriers`]): each line
    /// with the same judge as the line it stands on, and an `rm` in it is
    /// never a command of its own. `here` is where the command stands.
    fn carry(&mut self, carried: &Carried, here: Option<&str>, depth: usize) {
        for line in &carried.lines {
            self.carried += 1;
            if self.carried > MOST_CARRIED || depth >= MAX_DEPTH {
                self.hard.push(HardLimit::Unread);
                return;
            }
            let judgment = judge_at(&line.text, self.own, self.place);
            if judgment.refused {
                self.hard.push(HardLimit::Refused);
            }
            for danger in judgment.dangers {
                if danger.is_hard() {
                    self.hard.push(HardLimit::Danger(danger));
                } else if danger == Danger::Remove {
                    self.hard.push(HardLimit::RemoveInCompound);
                }
            }
            if recalled::look(&line.text).is_unread() || is_unfinished(&line.text) {
                self.hard.push(HardLimit::Unread);
            }
            let floor = if line.stands_here { here } else { None };
            self.line(&line.text, floor, depth + 1);
        }
        // Behind what the lines say: the first of all is the reason told, and
        // "an `rm`" says more than "not all of it could be read".
        if carried.unread {
            self.hard.push(HardLimit::Unread);
        }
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
        let raws: Vec<&str> = step.command.words.iter().map(CommandWord::raw).collect();
        // The variables set for it, in front of it or behind an `env`.
        let mut set = Carried::default();
        for at in 0..step.found.programs.last().copied().unwrap_or(0) {
            if is_assignment(words[at]) {
                set.assigned(words[at], raws[at]);
            }
        }
        self.carry(&set, None, depth);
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
            let behind = Words {
                texts: arguments,
                raws: &raws[*at + 1..],
            };
            let carried = carriers::carried(program, behind);
            self.carry(&carried, if fed { None } else { here }, depth);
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
        if ends_others(program, arguments, fed) {
            self.hard.push(HardLimit::Processes);
        }
        self.outputs(program, arguments, here);
        let before = self.hard.len();
        match program {
            "truncate" => self.hard.push(HardLimit::Overwrites),
            "chmod" | "chown" | "chgrp" => self.rights(program, arguments, here),
            "git" => self.cleaning(arguments, here),
            "rsync" => self.mirroring(arguments, here),
            "scp" | "sftp" => self.sending(program, arguments, here),
            "cp" | "install" | "ln" | "mv" => self.copying(program, arguments, here),
            "gzip" | "gunzip" | "bzip2" | "bunzip2" | "xz" | "unxz" | "lzma" | "unlzma"
            | "compress" | "uncompress" | "lzip" | "lz4" | "zstd" | "unzstd" | "rename"
            | "prename" | "file-rename" | "mmv" | "rmdir" | "trash" | "trash-put" | "gio" => {
                self.removing(program, arguments, here);
            }
            "tee" | "sponge" | "fallocate" | "strip" => {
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
            "tar" | "bsdtar" | "gtar" | "unzip" | "zip" | "cpio" | "7z" | "7za" | "7zr" => {
                self.unpacking(program, arguments, outer);
            }
            "curl" | "wget" => self.fetching(program, arguments, here),
            "patch" | "split" | "csplit" => self.parting(program, arguments, here),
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

/// Whether the words of what a program runs come from its input.
fn is_fed_by(program: &str) -> bool {
    matches!(program, "xargs" | "parallel")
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
