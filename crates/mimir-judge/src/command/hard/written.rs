//! Which files and directories a program of a pane in auto mode writes or
//! takes away, read from its words (finding M3 of the review of
//! `cee393bc`): the targets of `cp`, `scp`, `rsync`, `tar`, `zip`, of `-o` and
//! the like. Whether one of them is asked about is said in one place for all
//! of them. Writing outside the directory is not, but for the places of
//! [`super::places`] ([`writing`], [`writing_into`]). Moving something away
//! from there is ([`taking`]), and deleting goes by the rule of `rm`
//! ([`rm_is_wide`]).

use super::super::segment::SCP_VALUE_OPTIONS;
use super::super::{base_name, is_short_cluster};
use super::carriers::option_values;
use super::programs::{Look, CONTAINERS};
use super::remove::rm_is_wide;
use super::writes::{taking, writing, writing_into, Sorted};
use super::{git, ssh, HardLimit};

/// The short options of `tar` that take a value.
pub(super) const TAR_VALUES: &str = "CfIFbgHKLNTVX";
const TAR_LONG: [&str; 6] = [
    "--directory",
    "--file",
    "--use-compress-program",
    "--files-from",
    "--exclude-from",
    "--exclude",
];

/// Options every kind of program writes a file or into a directory with.
const OUTPUTS: [&str; 17] = [
    "-o",
    "-out",
    "--out",
    "--output",
    "--output-file",
    "--output-dir",
    "--output-directory",
    "--outfile",
    "--outdir",
    "--outDir",
    "--out-dir",
    "--log-file",
    "--logfile",
    "--target-dir",
    "--dest",
    "--destination",
    "--backup-dir",
];
/// Programs whose `-o` is something else, or no option with a value.
const NO_OUTPUT: [&str; 25] = [
    "grep", "egrep", "fgrep", "zgrep", "rg", "ag", "ack", "ls", "ps", "find", "set", "shopt",
    "test", "[", "[[", "echo", "printf", "mount", "git", "ssh", "slogin", "autossh", "scp", "sftp",
    "sshfs",
];

/// Programs that put another file in the place of the one they are given,
/// and the options with which they leave it.
const COMPRESSORS: [&str; 14] = [
    "gzip",
    "gunzip",
    "bzip2",
    "bunzip2",
    "xz",
    "unxz",
    "lzma",
    "unlzma",
    "compress",
    "uncompress",
    "lzip",
    "lz4",
    "zstd",
    "unzstd",
];

/// Whether a word names a place on another machine: `host:path`, an address.
/// A path with a colon in it has a `/` in front of that.
pub(super) fn is_remote(word: &str) -> bool {
    let first = word.split('/').next().unwrap_or_default();
    first.contains(':') && !first.starts_with('~')
}

/// Whether a program is a compiler or a linker, by its name with a target in
/// front and a version behind (`aarch64-linux-gnu-gcc-12`).
fn compiles(program: &str) -> bool {
    let name = match program.rsplit_once('-') {
        Some((name, version))
            if version
                .chars()
                .all(|one| one.is_ascii_digit() || one == '.') =>
        {
            name
        }
        _ => program,
    };
    let last = name.rsplit('-').next().unwrap_or(name);
    matches!(
        last,
        "cc" | "gcc"
            | "g++"
            | "c++"
            | "clang"
            | "clang++"
            | "gfortran"
            | "ld"
            | "lld"
            | "mold"
            | "as"
            | "rustc"
            | "go"
            | "tcc"
            | "nasm"
            | "yasm"
            | "zig"
            | "ghc"
    )
}

/// The values of [`OUTPUTS`]. `glued`: also `-ofile`.
fn outputs<'a>(arguments: &[&'a str], glued: bool) -> Vec<&'a str> {
    let mut files = Vec::new();
    for (at, word) in arguments.iter().enumerate() {
        if *word == "--" {
            break;
        }
        if OUTPUTS.contains(word) {
            files.extend(arguments.get(at + 1).copied());
        } else if let Some((option, value)) = word.split_once('=') {
            if OUTPUTS.contains(&option) {
                files.push(value);
            }
        } else if let Some(file) = word.strip_prefix("-o").filter(|_| glued) {
            files.push(file);
        }
    }
    files
}

/// The words of `tar`, also in the old form, whose letters stand without a
/// dash and take their values from the words behind them in their order
/// (`tar xfC x.tar /srv`).
fn tar_words<'a>(arguments: &[&'a str]) -> Sorted<'a> {
    let first = arguments.first().copied().unwrap_or_default();
    if first.is_empty() || first.starts_with('-') || !first.is_ascii() {
        return Sorted::of(arguments, TAR_VALUES, &TAR_LONG);
    }
    let mut values = Vec::new();
    let mut flags = Vec::new();
    let mut next = 1;
    for (at, letter) in first.char_indices() {
        let name = &first[at..=at];
        if !TAR_VALUES.contains(letter) {
            flags.push(name);
            continue;
        }
        if let Some(value) = arguments.get(next).copied() {
            values.push((name, value));
        }
        next += 1;
    }
    let behind = arguments.get(next..).unwrap_or_default();
    let mut sorted = Sorted::of(behind, TAR_VALUES, &TAR_LONG);
    values.append(&mut sorted.values);
    flags.append(&mut sorted.flags);
    Sorted {
        values,
        flags,
        plain: sorted.plain,
    }
}

impl Look<'_> {
    /// Each of these files is written.
    fn writes(&mut self, files: &[&str], here: Option<&str>) {
        for file in files {
            self.found(writing(file, here, self.homes));
        }
    }

    /// The same for what may be a directory (`--out-dir`).
    fn writes_into(&mut self, places: &[&str], here: Option<&str>) {
        for place in places {
            self.found(writing_into(place, here, self.homes));
        }
    }

    /// Each of these is deleted, by a program that is no `rm`: by the rule of
    /// `rm`, whose targets lie written out below the floor or ask. `whole`:
    /// with everything in it.
    fn deletes(&mut self, targets: &[&str], whole: bool, here: Option<&str>) {
        for target in targets {
            let option = if whole { "-r" } else { "-f" };
            let words = [option, "--", *target].map(str::to_owned);
            if rm_is_wide(&words, here, self.homes) {
                self.hard.push(HardLimit::Overwrites);
            }
        }
    }

    /// Each of these is moved away from where it is.
    fn takes(&mut self, files: &[&str], here: Option<&str>) {
        for file in files {
            self.found(taking(file, false, here, self.homes));
        }
    }

    /// The files any program is told to write by an option, and those of
    /// programs with no arm of their own.
    pub(super) fn outputs(&mut self, program: &str, arguments: &[&str], here: Option<&str>) {
        if compiles(program) {
            self.writes_into(&outputs(arguments, true), here);
        } else if program == "sort" {
            // Also at the end of a cluster: `sort -uo x x`.
            for (_, file) in option_values(arguments, "o", "kStTo", &["--output"]) {
                self.writes(&[file], here);
            }
        } else if !NO_OUTPUT.contains(&program) {
            // Of a program nobody knows only what looks like a path is
            // taken for a file.
            let mut files = outputs(arguments, false);
            files.retain(|file| file.contains(['/', '~', '$', '`']));
            self.writes_into(&files, here);
        }
        if program == "git" {
            self.writes_into(&git::writes(arguments), here);
            if let Some(tree) = git::removes(arguments) {
                self.deletes(&[tree], true, here);
            }
        }
        if ssh::is_ssh(program) || matches!(program, "scp" | "sftp") {
            self.writes(&ssh::writes(program, arguments), here);
        }
        // `docker cp x:/a /srv/b`
        let is_container = CONTAINERS.contains(&program) || program == "kubectl";
        if is_container && arguments.contains(&"cp") {
            if let Some(target) = arguments.last().filter(|word| !is_remote(word)) {
                self.found(writing_into(target, here, self.homes));
            }
        }
    }

    /// `scp` and `sftp`: the place on this machine the files land in.
    pub(super) fn sending(&mut self, program: &str, arguments: &[&str], here: Option<&str>) {
        let sorted = Sorted::of(arguments, SCP_VALUE_OPTIONS, &[]);
        let target = if program == "sftp" {
            if sorted.has(&["b"]) {
                // Its commands stand in a file.
                self.hard.push(HardLimit::Unread);
            }
            match sorted.plain.as_slice() {
                [_, target, ..] => Some(*target),
                // `sftp host:file` fetches it to where it stands.
                [from] if is_remote(from) => Some("."),
                _ => None,
            }
        } else {
            sorted
                .plain
                .last()
                .copied()
                .filter(|_| sorted.plain.len() > 1)
        };
        if let Some(target) = target.filter(|target| !is_remote(target)) {
            self.found(writing_into(target, here, self.homes));
        }
    }

    /// `rsync`: what it deletes, and where it writes.
    pub(super) fn mirroring(&mut self, arguments: &[&str], here: Option<&str>) {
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
        if let Some(target) = last.filter(|target| !is_remote(target)) {
            self.found(writing_into(target, here, self.homes));
        }
    }

    /// `cp`, `install`, `ln` and `mv`: where they write, and what `mv` takes
    /// away.
    pub(super) fn copying(&mut self, program: &str, arguments: &[&str], here: Option<&str>) {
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
        let target = match into.last() {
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
            self.takes(&sources, here);
        }
    }

    /// The programs that pack and unpack: where to, and what they take away
    /// once it is packed. `outer` is the floor of the line: their own option
    /// names the place they write into.
    pub(super) fn unpacking(&mut self, program: &str, arguments: &[&str], outer: Option<&str>) {
        let first = arguments.first().copied().unwrap_or_default();
        match program {
            "tar" | "bsdtar" | "gtar" => self.of_tar(arguments, outer),
            "unzip" => {
                let sorted = Sorted::of(arguments, "dP", &[]);
                if !sorted.has(&["l", "t", "v", "p", "Z"]) {
                    self.into(&sorted.values_of(&["d"]), outer);
                }
            }
            "zip" => {
                let sorted = Sorted::of(arguments, "bnPt", &[]);
                if let Some((archive, sources)) = sorted.plain.split_first() {
                    self.writes(&[*archive], outer);
                    if sorted.has(&["m", "--move"]) {
                        self.deletes(sources, true, outer);
                    }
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
                } else if !matches!(first, "l" | "t" | "h" | "b" | "i" | "") {
                    let mut plain = arguments[1..].iter().filter(|word| !word.starts_with('-'));
                    self.writes(plain.next().map_or(&[][..], std::slice::from_ref), outer);
                    if arguments.contains(&"-sdel") {
                        let sources: Vec<&str> = plain.copied().collect();
                        self.deletes(&sources, true, outer);
                    }
                }
            }
        }
    }

    fn of_tar(&mut self, arguments: &[&str], outer: Option<&str>) {
        let runs = |word: &&str| {
            word.starts_with("--to-command")
                || word.starts_with("--checkpoint-action")
                || word.starts_with("--use-compress")
        };
        if arguments.iter().any(runs) {
            self.hard.push(HardLimit::Unread);
        }
        let sorted = tar_words(arguments);
        let directories = sorted.values_of(&["C", "--directory"]);
        // The archive, where one is made or changed.
        if sorted.has(&[
            "c", "r", "u", "A", "--create", "--append", "--update", "--delete",
        ]) {
            let mut archives = sorted.values_of(&["f", "--file"]);
            archives.retain(|archive| !is_remote(archive));
            self.writes(&archives, outer);
        }
        if arguments.iter().any(|word| word.starts_with("--rem")) {
            // Its sources lie below the directory it is told, if it is.
            let here = if directories.is_empty() { outer } else { None };
            self.deletes(&sorted.plain, true, here);
            if sorted.plain.is_empty() {
                self.hard.push(HardLimit::Overwrites);
            }
        }
        let first = arguments.first().copied().unwrap_or_default();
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
        }) || sorted.has(&["P"])
        {
            self.hard.push(HardLimit::Overwrites);
        }
        self.into(&directories, outer);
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

    /// `patch` and `split`: the files they name themselves, and those they
    /// make where they stand.
    pub(super) fn parting(&mut self, program: &str, arguments: &[&str], here: Option<&str>) {
        self.writes(&["."], here);
        if program == "patch" {
            let long = ["--output", "--directory", "--input", "--reject-file"];
            let sorted = Sorted::of(arguments, "BDdFgiopVYz", &long);
            self.writes_into(
                &sorted.values_of(&["o", "--output", "d", "--directory", "--reject-file"]),
                here,
            );
            self.writes(sorted.plain.get(..1).unwrap_or_default(), here);
        } else if program == "split" {
            let sorted = Sorted::of(arguments, "abClnt", &["--lines", "--bytes"]);
            self.writes(sorted.plain.get(1..2).unwrap_or_default(), here);
        } else {
            let sorted = Sorted::of(arguments, "bfn", &["--prefix"]);
            self.writes(&sorted.values_of(&["f", "--prefix"]), here);
        }
    }

    /// Programs that take away what they are given, or put something else in
    /// its place.
    pub(super) fn removing(&mut self, program: &str, arguments: &[&str], here: Option<&str>) {
        if program == "mmv" {
            // It names what it takes by a pattern of its own.
            self.hard.push(HardLimit::Overwrites);
            return;
        }
        let sorted = Sorted::of(arguments, "", &[]);
        if COMPRESSORS.contains(&program) {
            let keeps = [
                "c",
                "k",
                "t",
                "l",
                "--stdout",
                "--keep",
                "--test",
                "--list",
                "--to-stdout",
            ];
            // These two keep it unless they are told.
            let removes = !matches!(program, "zstd" | "unzstd" | "lz4") || sorted.has(&["--rm"]);
            if removes && !sorted.has(&keeps) {
                self.deletes(&sorted.plain, sorted.has(&["r", "--recursive"]), here);
            }
            return;
        }
        let named = match program {
            // The first word says how the names change; it moves, as `mv`.
            "rename" | "prename" | "file-rename" => {
                self.takes(sorted.plain.get(1..).unwrap_or_default(), here);
                return;
            }
            // `gio trash x`
            "gio" if sorted.plain.first() != Some(&"trash") => return,
            "gio" => sorted.plain.get(1..).unwrap_or_default(),
            _ => sorted.plain.as_slice(),
        };
        self.deletes(named, program != "rmdir", here);
    }
}
