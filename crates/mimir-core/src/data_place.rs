//! The place of the entries of a run, said once at its start: there is
//! none, there is one that cannot be used, or it is open.
//!
//! Until 25 December 2026 a data directory that did not open was taken for
//! "no data directory" (finding SF-1 of the audit of what Mimir writes to
//! this machine): every reader that needed a store first found none, and
//! with it nothing of what makes Mimir stricter: the user's own dangerous
//! patterns, the highest level of a pane, the isolation the entries and
//! their seals keep. One byte appended to the file `device`, or a
//! `chmod g+w` of the directory, by any process of the user's, switched
//! all of that off without a word.
//!
//! So the two are told apart, by a type and not by a convention:
//!
//! - [`DataPlace::NoPlace`]: the run was started without a place for its
//!   data (tests, an environment without a home). Nothing was ever kept,
//!   so nothing strict can be missing.
//! - [`DataPlace::Unusable`]: there is a place and it does not open. What
//!   it keeps cannot be read, and everything strict is in doubt: every
//!   command asks, every pane has the lowest level and counts as isolated,
//!   no rule and no switch gives a right, and the window says so for as
//!   long as it stands, with the reason and what mends it.
//! - [`DataPlace::Open`]: the store.
//!
//! The store of a run is opened in this module and nowhere else, and each
//! of the two programs that need a place has one door to it:
//!
//! - [`DataPlace::of_program`] for the program the user starts. It never
//!   answers `NoPlace`: an environment that names no data directory (no
//!   absolute `HOME`, no `XDG_DATA_HOME`) is an unusable place like any
//!   other (finding SO-3 of the review of 25 December 2026). Whoever
//!   controls the line that starts Mimir could else take every strict
//!   thing away by taking `HOME` away, while the tmux sessions of the real
//!   data are attached all the same.
//! - [`DataPlace::of_embedded`] for a core that is built directly, as
//!   tests and embedders do: without a directory it has no place.
//!
//! `NoPlace` cannot be made anywhere else: it holds a [`Nowhere`], which
//! only this module makes. A test below reads every production source and
//! holds each door to its one caller. No function here turns a place into
//! an `Option` of a store: whoever is handed a place says what it does
//! with each of the three.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::store::{Store, StoreError};

/// The place of the entries of a run. Cheap to copy: every part of the run
/// is handed the same one.
#[derive(Debug, Clone)]
pub enum DataPlace {
    /// The run has no place for its data: a core built directly, without a
    /// data directory ([`DataPlace::of_embedded`]). Never the program.
    NoPlace(Nowhere),
    /// It has one, or should have one, and it cannot be used.
    Unusable(Unusable),
    /// The store, open.
    Open(Arc<Store>),
}

/// What `NoPlace` holds: nothing, and nobody outside this module makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nowhere(());

/// A data directory that did not open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unusable {
    /// The directory that was to be opened, as the run was given it.
    pub directory: PathBuf,
    /// What stands in the way, as far as it can be told apart: the window
    /// says for each what mends it.
    pub damage: Damage,
    /// Why, in the words of the store: they name a path and never anything
    /// that is in a file.
    pub reason: String,
}

/// What kept a data directory from opening.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Damage {
    /// The directory itself is refused: others could write in it and it is
    /// not empty, it is another user's, a link, no directory, or it cannot
    /// be made or looked at.
    Directory,
    /// The file with the id of this device does not hold one, or cannot be
    /// read or made.
    Device,
    /// Anything else (the system gave no random bytes for a new id).
    Other,
    /// The environment of the program names no data directory at all.
    NoDirectory,
}

impl DataPlace {
    /// The place of the program the user starts, from the data directory
    /// its environment names. Open, or unusable with why; never `NoPlace`.
    pub fn of_program(directory: Option<&Path>) -> Self {
        match directory {
            Some(directory) => Self::at(directory),
            None => Self::Unusable(Unusable {
                directory: PathBuf::new(),
                damage: Damage::NoDirectory,
                reason: "the environment names no home (HOME or XDG_DATA_HOME as an absolute \
                         path), so there is no data directory"
                    .to_owned(),
            }),
        }
    }

    /// The place of a core that is built directly (tests, embedders): the
    /// store in `directory`, or no place where none is given. The only way
    /// to `NoPlace`, and the core's start is its only caller in production
    /// code.
    pub fn of_embedded(directory: Option<&Path>) -> Self {
        match directory {
            Some(directory) => Self::at(directory),
            None => Self::NoPlace(Nowhere(())),
        }
    }

    /// Opens the store in `directory`, or says why the place cannot be
    /// used. The one caller of [`Store::open`] in the program.
    fn at(directory: &Path) -> Self {
        match Store::open(directory) {
            Ok(store) => Self::Open(Arc::new(store)),
            Err(failure) => Self::Unusable(Unusable::of(directory, &failure)),
        }
    }

    /// Why the place cannot be used, if that is how it stands.
    pub fn unusable(&self) -> Option<&Unusable> {
        match self {
            Self::Unusable(unusable) => Some(unusable),
            Self::NoPlace(_) | Self::Open(_) => None,
        }
    }
}

impl Unusable {
    fn of(directory: &Path, failure: &StoreError) -> Self {
        // The store names its paths below the absolute directory.
        let own = std::path::absolute(directory).unwrap_or_else(|_| directory.to_owned());
        let device = Store::device_file(&own);
        let about = |path: &Path| {
            if path == device {
                Damage::Device
            } else {
                Damage::Directory
            }
        };
        let damage = match failure {
            StoreError::Io { path, .. } | StoreError::Damaged { path, .. } => about(path),
            StoreError::InvalidValue { .. }
            | StoreError::InvalidKind
            | StoreError::InvalidId
            | StoreError::Random => Damage::Other,
        };
        Self {
            directory: directory.to_owned(),
            damage,
            reason: failure.to_string(),
        }
    }

    /// The file with the id of the device in this directory.
    pub fn device_file(&self) -> PathBuf {
        Store::device_file(&self.directory)
    }

    /// One line for a log: the path and the reason, nothing of any file.
    pub fn log_line(&self) -> String {
        let named = match self.damage {
            Damage::NoDirectory => "Mimir has no data directory".to_owned(),
            Damage::Directory | Damage::Device | Damage::Other => format!(
                "the data directory {} cannot be used",
                self.directory.display()
            ),
        };
        format!(
            "{named} ({}): every command asks, every pane is at the lowest level and kept from AI \
             clients, no kept rule or switch counts",
            self.reason
        )
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// A directory with a store in it that opened once.
    fn used() -> tempfile::TempDir {
        let place = tempfile::tempdir().unwrap();
        let store = Store::open(place.path()).unwrap();
        assert_eq!(store.device().len(), 32);
        place
    }

    /// Finding SO-3: the program without a data directory was `NoPlace`,
    /// with nothing strict and no word. Fails where `of_program` answers
    /// anything but `Unusable` for `None`.
    #[test]
    fn the_program_without_a_data_directory_has_an_unusable_place() {
        let DataPlace::Unusable(unusable) = DataPlace::of_program(None) else {
            panic!("the program never has `no place`");
        };
        assert_eq!(unusable.damage, Damage::NoDirectory);
        assert!(unusable.log_line().starts_with("Mimir has no data directory"));
        // Only a core built directly has none.
        assert!(DataPlace::of_embedded(None).unusable().is_none());
    }

    #[test]
    fn no_directory_is_no_place_and_a_sound_one_opens() {
        assert!(matches!(DataPlace::of_embedded(None), DataPlace::NoPlace(_)));
        let place = used();
        assert!(matches!(
            DataPlace::of_program(Some(place.path())),
            DataPlace::Open(_)
        ));
        assert!(DataPlace::of_program(Some(place.path())).unusable().is_none());
    }

    /// SF-1, as it really happens: one byte appended to `device`. Fails
    /// where `DataPlace::at` maps a store that does not open to `NoPlace`
    /// (revert the `Err` arm of `at` to `Self::NoPlace`).
    #[test]
    fn a_device_file_with_one_byte_more_is_unusable_and_says_which_file() {
        let place = used();
        let device = place.path().join("device");
        let mut bytes = std::fs::read(&device).unwrap();
        bytes.push(b'\n');
        std::fs::write(&device, &bytes).unwrap();
        let DataPlace::Unusable(unusable) = DataPlace::of_program(Some(place.path())) else {
            panic!("a damaged device file is not `no place` and does not open");
        };
        assert_eq!(unusable.damage, Damage::Device);
        assert_eq!(unusable.directory, place.path());
        assert_eq!(unusable.device_file(), device);
        assert!(unusable.reason.contains("device"), "{}", unusable.reason);
        // Left as it was: the next start refuses it as well.
        assert_eq!(std::fs::read(&device).unwrap(), bytes);
        assert!(unusable.log_line().contains(&unusable.reason));
    }

    /// SF-1, the other way it really happens: `chmod g+w` of the data
    /// directory. Fails the same way as the test above.
    #[test]
    fn a_group_writable_directory_with_entries_is_unusable() {
        let place = used();
        std::fs::set_permissions(place.path(), std::fs::Permissions::from_mode(0o770)).unwrap();
        let DataPlace::Unusable(unusable) = DataPlace::of_program(Some(place.path())) else {
            panic!("a directory others can write in is not `no place` and does not open");
        };
        assert_eq!(unusable.damage, Damage::Directory);
        // Refused, not closed: what is in it may be somebody else's.
        let mode = std::fs::metadata(place.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o770);
        std::fs::set_permissions(place.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(matches!(
            DataPlace::of_program(Some(place.path())),
            DataPlace::Open(_)
        ));
    }

    /// The production code of every crate: each file below a `src/`, at any
    /// depth, with comments, the insides of string and character literals
    /// and everything that only a test build has made blank (lines keep
    /// their numbers). Returns the name of each file below `crates/` and
    /// that code.
    ///
    /// **At the merge with `w-tests-honest` this function goes**, and its
    /// callers read `mimir_testkit::sources::production_sources(
    /// &program_crates(), AtLeast { .. })` instead (`Source::name`,
    /// `Source::code`; there the text of literals stays, so the needles
    /// below are looked for in the same way). It follows the rules of that
    /// reader, so that neither sees less than the other (finding SO-4 of
    /// the review of 25 December 2026, TQ-5 there):
    ///
    /// - what stands under `#[cfg(test)]` or `#[cfg(all(test, ..))]` ends
    ///   by the structure of the code (its `;`, or the `}` that closes its
    ///   first `{`; for a field or an arm also a `,`), not at a cut;
    /// - a module declared `#[cfg(test)] mod name;` is found as Rust finds
    ///   it (`name.rs`, `name/mod.rs`, `#[path]` behind the attribute), and
    ///   its file and directory are left out; no file is left out for its
    ///   name;
    /// - it panics where it cannot decide: a comment or literal without an
    ///   end, an item without an end, a test module without a file, and
    ///   where it read fewer files or less code than the tree has had
    ///   since this was written.
    fn production_sources() -> Vec<(String, String)> {
        const ITEM_WORDS: [&str; 17] = [
            "pub",
            "fn",
            "mod",
            "impl",
            "struct",
            "enum",
            "union",
            "use",
            "const",
            "static",
            "type",
            "trait",
            "unsafe",
            "async",
            "extern",
            "macro_rules",
            "macro",
        ];
        fn is_name(byte: u8) -> bool {
            byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80
        }
        fn blank(code: &mut [u8]) {
            for byte in code {
                if *byte != b'\n' {
                    *byte = b' ';
                }
            }
        }
        // Behind the literal that begins with `quote` at `at`: its closing
        // quote, which no backslash stands before.
        fn closing(path: &Path, bytes: &[u8], at: usize, quote: u8) -> usize {
            let mut end = at + 1;
            loop {
                match bytes.get(end).copied() {
                    None => panic!("{}: a literal does not end", path.display()),
                    Some(b'\\') => end += 2,
                    Some(byte) if byte == quote => return end,
                    Some(_) => end += 1,
                }
            }
        }
        // The text with comments and the insides of literals as blanks.
        fn code_of(path: &Path, text: &str) -> Vec<u8> {
            let bytes = text.as_bytes();
            let mut code = bytes.to_vec();
            let mut at = 0;
            while at < bytes.len() {
                let rest = &bytes[at..];
                let begins_word = |at: usize| at == 0 || !is_name(bytes[at - 1]);
                if rest.starts_with(b"//") {
                    let end = rest
                        .iter()
                        .position(|byte| *byte == b'\n')
                        .map_or(bytes.len(), |length| at + length);
                    blank(&mut code[at..end]);
                    at = end;
                } else if rest.starts_with(b"/*") {
                    let (mut depth, mut end) = (0_usize, at);
                    loop {
                        assert!(end < bytes.len(), "{}: a comment does not end", path.display());
                        if bytes[end..].starts_with(b"/*") {
                            depth += 1;
                            end += 2;
                        } else if bytes[end..].starts_with(b"*/") {
                            depth -= 1;
                            end += 2;
                            if depth == 0 {
                                break;
                            }
                        } else {
                            end += 1;
                        }
                    }
                    blank(&mut code[at..end]);
                    at = end;
                } else if bytes[at] == b'r'
                    && (begins_word(at)
                        || (matches!(bytes[at - 1], b'b' | b'c') && begins_word(at - 1)))
                {
                    let hashes = rest[1..].iter().take_while(|byte| **byte == b'#').count();
                    if rest.get(1 + hashes) != Some(&b'"') {
                        // `r#name` is a name, and `r` may be one.
                        at += 1;
                        continue;
                    }
                    let open = at + 2 + hashes;
                    let mut end = open;
                    loop {
                        assert!(end < bytes.len(), "{}: a literal does not end", path.display());
                        let closes = bytes[end] == b'"'
                            && bytes[end + 1..]
                                .iter()
                                .take_while(|byte| **byte == b'#')
                                .count()
                                >= hashes;
                        if closes {
                            break;
                        }
                        end += 1;
                    }
                    blank(&mut code[open..end]);
                    at = end + 1 + hashes;
                } else if bytes[at] == b'"' {
                    let end = closing(path, bytes, at, b'"');
                    blank(&mut code[at + 1..end]);
                    at = end + 1;
                } else if bytes[at] == b'\'' && rest.get(1) == Some(&b'\\') {
                    let end = closing(path, bytes, at, b'\'');
                    blank(&mut code[at + 1..end]);
                    at = end + 1;
                } else if bytes[at] == b'\'' {
                    // One character and a quote: a literal. Else the mark
                    // of a lifetime or a label.
                    let width = text[at + 1..].chars().next().map_or(0, char::len_utf8);
                    let literal = width > 0
                        && bytes[at + 1] != b'\''
                        && bytes.get(at + 1 + width) == Some(&b'\'');
                    if literal {
                        blank(&mut code[at + 1..at + 1 + width]);
                        at += width + 2;
                    } else {
                        at += 1;
                    }
                } else {
                    at += 1;
                }
            }
            code
        }
        fn skip_blanks(code: &[u8], at: usize) -> usize {
            let blanks = code[at.min(code.len())..]
                .iter()
                .take_while(|byte| byte.is_ascii_whitespace())
                .count();
            at + blanks
        }
        // The attribute that begins with the `#` at `at`: its words without
        // blanks, whether it is an inner one, and where it ends.
        fn attribute(code: &[u8], at: usize) -> Option<(String, bool, usize)> {
            let mut open = skip_blanks(code, at + 1);
            let inner = code.get(open) == Some(&b'!');
            if inner {
                open = skip_blanks(code, open + 1);
            }
            if code.get(open) != Some(&b'[') {
                return None;
            }
            let mut depth = 0_usize;
            let mut words = Vec::new();
            for index in open..code.len() {
                match code[index] {
                    b'[' => depth += 1,
                    b']' => {
                        depth -= 1;
                        if depth == 0 {
                            let words = String::from_utf8_lossy(&words).into_owned();
                            return Some((words, inner, index + 1));
                        }
                    }
                    _ => {}
                }
                if index != open && !code[index].is_ascii_whitespace() {
                    words.push(code[index]);
                }
            }
            None
        }
        // Where the thing that begins at `start` ends.
        fn end_of(path: &Path, code: &[u8], start: usize) -> usize {
            let word = code[start..].iter().take_while(|byte| is_name(**byte)).count();
            let word = String::from_utf8_lossy(&code[start..start + word]).into_owned();
            let item = ITEM_WORDS.contains(&word.as_str());
            let mut depth = 0_usize;
            for at in start..code.len() {
                match code[at] {
                    b'(' | b'[' | b'{' => depth += 1,
                    b')' | b']' | b'}' => {
                        if depth == 0 {
                            // What it stands in ends here: it ended before.
                            return at;
                        }
                        depth -= 1;
                        if depth == 0 && code[at] == b'}' {
                            return at + 1;
                        }
                    }
                    b';' if depth == 0 => return at + 1,
                    b',' if depth == 0 && !item => return at + 1,
                    _ => {}
                }
            }
            panic!("{}: what stands under cfg(test) at byte {start} has no end", path.display());
        }
        fn walk(directory: &Path, found: &mut Vec<PathBuf>) {
            for entry in std::fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, found);
                } else if path.extension().is_some_and(|ending| ending == "rs") {
                    found.push(path);
                }
            }
        }

        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_owned();
        let mut files = Vec::new();
        for entry in std::fs::read_dir(&crates).unwrap() {
            let source = entry.unwrap().path().join("src");
            if source.is_dir() {
                walk(&source, &mut files);
            }
        }
        files.sort();
        let mut test_files: Vec<PathBuf> = Vec::new();
        let mut test_directories: Vec<PathBuf> = Vec::new();
        let mut read = Vec::new();
        for path in files {
            let text = std::fs::read_to_string(&path).unwrap();
            let mut code = code_of(&path, &text);
            let here = path.parent().unwrap();
            let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
            // Where the modules of this file are.
            let base = if matches!(stem.as_str(), "mod" | "lib" | "main") {
                here.to_owned()
            } else {
                here.join(&stem)
            };
            let mut at = 0;
            while let Some(found) = code[at..].iter().position(|byte| *byte == b'#') {
                let hash = at + found;
                let Some((words, inner, behind)) = attribute(&code, hash) else {
                    at = hash + 1;
                    continue;
                };
                let test_only = words == "cfg(test)"
                    || words == "cfg(all(test))"
                    || words.starts_with("cfg(all(test,");
                if !test_only {
                    at = hash + 1;
                    continue;
                }
                if inner {
                    test_files.push(path.clone());
                    break;
                }
                // The attributes behind it, a `#[path]` among them.
                let mut start = skip_blanks(&code, behind);
                let mut named = None;
                while code.get(start) == Some(&b'#') {
                    let (words, _, behind) = attribute(&code, start)
                        .unwrap_or_else(|| panic!("{}: an attribute does not end", path.display()));
                    if words.starts_with("path=") {
                        // Its text is blank in the code: read from the file.
                        let inside = text[start..behind].split('"').nth(1);
                        named = Some(inside.expect("a path in quotes").to_owned());
                    }
                    start = skip_blanks(&code, behind);
                }
                let end = end_of(&path, &code, start);
                // A module? `mod name;` has its code in a file of its own.
                let head: String = String::from_utf8_lossy(&code[start..end])
                    .split_whitespace()
                    .collect();
                let head = head.strip_prefix("pub").map_or(head.as_str(), |rest| {
                    match rest.strip_prefix('(').and_then(|inside| inside.split_once(')')) {
                        Some((_, rest)) => rest,
                        None => rest,
                    }
                });
                if let Some(rest) = head.strip_prefix("mod") {
                    let length = rest.bytes().take_while(|byte| is_name(*byte)).count();
                    let (name, rest) = rest.split_at(length);
                    if !name.is_empty() && rest.starts_with('{') {
                        test_directories.push(base.join(name));
                    } else if !name.is_empty() && rest.starts_with(';') {
                        let file = match &named {
                            Some(named) => here.join(named),
                            None if base.join(format!("{name}.rs")).is_file() => {
                                base.join(format!("{name}.rs"))
                            }
                            None => base.join(name).join("mod.rs"),
                        };
                        assert!(
                            file.is_file(),
                            "{}: the file of the test module {name} is not found",
                            path.display()
                        );
                        let directory = match &named {
                            Some(_) if file.file_stem().is_some_and(|stem| stem == "mod") => {
                                file.parent().unwrap().to_owned()
                            }
                            Some(_) => file.with_extension(""),
                            None => base.join(name),
                        };
                        test_files.push(file);
                        test_directories.push(directory);
                    }
                }
                blank(&mut code[hash..end]);
                at = end;
            }
            read.push((path, code));
        }
        let sources: Vec<(String, String)> = read
            .into_iter()
            .filter(|(path, _)| {
                !test_files.contains(path)
                    && !test_directories.iter().any(|below| path.starts_with(below))
            })
            .map(|(path, code)| {
                let name = path.strip_prefix(&crates).unwrap().to_string_lossy().into_owned();
                (name, String::from_utf8(code).expect("whole characters were made blanks"))
            })
            .collect();
        let bytes: usize = sources
            .iter()
            .map(|(_, code)| code.bytes().filter(|byte| !byte.is_ascii_whitespace()).count())
            .sum();
        // 223 files and 2.5 MB of code on 25 December 2026.
        assert!(
            sources.len() >= 200 && bytes >= 2_000_000,
            "the sources were not read whole: {} files, {bytes} bytes of code",
            sources.len()
        );
        sources
    }

    /// The places in the production code where `needle` stands, blanks
    /// aside: the name of the file and how often.
    fn places_of(sources: &[(String, String)], needle: &str) -> Vec<(String, usize)> {
        sources
            .iter()
            .filter_map(|(name, code)| {
                let squeezed: String = code.split_whitespace().collect();
                let count = squeezed.matches(needle).count();
                (count > 0).then(|| (name.clone(), count))
            })
            .collect()
    }

    /// The store of a run is opened in this module and nowhere else; each
    /// door to a place has its one caller; no checker is made from an
    /// `Option` of a store; and the level of the record is not read around
    /// its seal. Read from the production code of every crate
    /// ([`production_sources`]), blanks aside, so that a call over several
    /// lines, `.map(Store::open)` or a renamed `Store` is seen as well, and
    /// a comment or a string that names one of them is not.
    ///
    /// Fails where production code opens a store itself (as `core.rs`,
    /// `host_sessions.rs`, `pane_numbers.rs`, `profiles.rs` and the
    /// window's `main.rs` did, each with `.ok()` or `let Ok(..) else`), and
    /// where a second caller of a door appears.
    #[test]
    fn no_production_code_opens_the_store_but_here() {
        let sources = production_sources();
        let once = |name: &str| vec![(name.to_owned(), 1)];
        let own = "mimir-core/src/data_place.rs";
        let outside = |needle: &str, homes: &[&str]| -> Vec<(String, usize)> {
            places_of(&sources, needle)
                .into_iter()
                .filter(|(name, _)| !homes.contains(&name.as_str()))
                .collect()
        };
        // The store: opened here (and by itself, as `Self::open..`).
        for opener in ["Store::open", "Store>::open", "Storeas"] {
            let found = outside(opener, &[own]);
            assert!(found.is_empty(), "{opener} in {found:?}: take a `DataPlace`");
        }
        // The doors: the program's in the window, the embedded core's in
        // the start of the core, and the way to `NoPlace` nowhere else.
        let program = places_of(&sources, "DataPlace::of_program(");
        assert_eq!(program, once("mimir-ui/src/main.rs"));
        let embedded = places_of(&sources, "DataPlace::of_embedded(");
        assert_eq!(embedded, once("mimir-core/src/core.rs"));
        // The fail-open constructor of the checker (SO-7), and the level of
        // the record read without its seal (SO-5), each with its home.
        for (inner, home) in [
            ("DataPlace::at(", own),
            ("Nowhere(", own),
            ("Checker::new(", "mimir-core/src/hook_server.rs"),
            ("local_level_in(", "mimir-core/src/record.rs"),
        ] {
            let found = outside(inner, &[home]);
            assert!(found.is_empty(), "{inner} in {found:?}");
        }
    }

    /// The reader itself, on a made-up text: what it must not see and what
    /// it must. Fails where a test item is cut at the wrong place, or a
    /// comment or literal is read as code.
    #[test]
    fn the_reader_of_sources_reads_code_and_only_production_code() {
        // Through the same function: this very file has all of it. The
        // needles are split so that they are not found as literals here.
        let sources = production_sources();
        let own = &sources
            .iter()
            .find(|(name, _)| name == "mimir-core/src/data_place.rs")
            .expect("this file is read")
            .1;
        let squeezed: String = own.split_whitespace().collect();
        // Production code is there, with its lines in place.
        assert!(squeezed.contains(&["Store", "::open(directory)"].concat()));
        let line = own.lines().position(|line| line.contains("pub enum DataPlace"));
        let real = include_str!("data_place.rs")
            .lines()
            .position(|line| line.contains("pub enum DataPlace"));
        assert!(line.is_some() && line == real);
        // The tests of this file are not, nor a comment, nor a string.
        assert!(!squeezed.contains("fnused()"));
        assert!(!squeezed.contains("tempfile"));
        assert!(!squeezed.contains("Until25December"));
        assert!(!squeezed.contains("cannotbeused"));
        // A file declared under `#[cfg(test)] mod x;` is left out by that
        // declaration, and the code behind the declaration is still read.
        let names: Vec<&str> = sources.iter().map(|(name, _)| name.as_str()).collect();
        assert!(!names.contains(&"mimir-core/src/installer/installer_tests.rs"));
        assert!(!names.contains(&"mimir-core/src/installer/data_tests.rs"));
        let installer = &sources
            .iter()
            .find(|(name, _)| name == "mimir-core/src/installer/mod.rs")
            .expect("the installer is read")
            .1;
        assert!(installer.contains("pub fn layout"), "read behind `mod x_tests;`");
    }
}
