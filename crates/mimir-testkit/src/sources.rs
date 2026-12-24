//! The production code of the workspace, for the tests that read source
//! text ("no file outside X does Y").
//!
//! Each of those tests had a reader of its own, and most cut a file at the
//! first `#[cfg(test)]\nmod tests` and read what stood before it, or named
//! single files, or did not go into subdirectories (finding TQ-5). A file
//! that declares its tests at the top was then not read at all, and code
//! that moved into a new module was not read any more: the rule still
//! passed and saw nothing.
//!
//! [`production_sources`] is the one reader:
//! - it takes crates, never files, and walks `src/` of each at any depth;
//! - it leaves out what only a test build has, by the structure of the
//!   code and not by a cut: every item under `#[cfg(test)]` up to its end,
//!   and the file (and directory) of a module that is declared under
//!   `#[cfg(test)]`, wherever in the file that stands;
//! - it fails when it read fewer files or less code than the floor the
//!   caller gives: a reader that suddenly sees little is a failure, not a
//!   pass.
//!
//! # How test code is told apart (and what this cannot see)
//!
//! The workspace has no Rust parser among its direct dependencies, and a
//! new one is the owner's decision. So this is a walk over the text that
//! knows comments, string and character literals and brackets, and nothing
//! else of Rust:
//!
//! - an attribute counts as "test only" when it is `#[cfg(test)]` or
//!   `#[cfg(all(test, …))]` (blanks do not matter). `#[cfg(any(test, …))]`
//!   is production code as well and stays;
//! - what such an attribute stands on ends at the first `;` outside all
//!   brackets, or with the `}` that closes its first `{`. For something
//!   that is no item (a field, a statement, an arm) it also ends at a `,`
//!   outside all brackets and before a bracket that closes its
//!   surroundings. A statement like `let a = if b { c } else { d };` under
//!   the attribute is cut after the first `}`: the rest stays and is read
//!   as production code, which errs to the loud side;
//! - a module declared as `#[cfg(test)] mod name;` is looked for as Rust
//!   does (`name.rs`, `name/mod.rs`, or what `#[path = "…"]` behind the
//!   attribute says). If its file is not found this panics, instead of
//!   reading test code as production code or the other way round;
//! - a file that begins with `#![cfg(test)]` is left out whole;
//! - `cfg_attr`, macros that produce `cfg(test)`, and a `#[path]` that
//!   stands before `#[cfg(test)]` are not understood. The first two are
//!   read as production code; the third panics as said above.
//!
//! The lines of what is returned are the lines of the file: what is left
//! out becomes blanks, so a test can name the line it found.

use std::collections::BTreeSet;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// One source file of the program.
#[derive(Debug, Clone)]
pub struct Source {
    /// Where the file is.
    pub path: PathBuf,
    /// Its place below `crates/`, with `/` between the parts:
    /// `mimir-core/src/ssh/chain.rs`.
    pub name: String,
    /// The file as it is.
    pub text: String,
    /// The file without comments and without what only a test build has;
    /// both are blanks here, so every line keeps its number. Text in
    /// string literals is still there.
    pub code: String,
}

impl Source {
    /// Whether this is the file `name` below `crates/`
    /// (`mimir-core/src/store.rs`).
    pub fn is(&self, name: &str) -> bool {
        self.name == name
    }

    /// The name of the file alone: `chain.rs`.
    pub fn file_name(&self) -> &str {
        self.name.rsplit('/').next().unwrap_or(&self.name)
    }

    /// The lines of [`Source::code`] that are not empty, trimmed, each
    /// with its number in the file (from 1).
    pub fn lines(&self) -> impl Iterator<Item = (usize, &str)> {
        self.code
            .lines()
            .enumerate()
            .map(|(index, line)| (index + 1, line.trim()))
            .filter(|(_, line)| !line.is_empty())
    }
}

/// The least a reader must have seen.
#[derive(Debug, Clone, Copy)]
pub struct AtLeast {
    /// This many files.
    pub files: usize,
    /// This many bytes of code that are no blanks, in all of them.
    pub bytes: usize,
}

/// The directory `crates/` of the workspace.
pub fn crates_directory() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("this crate lies in crates/")
        .to_owned()
}

/// Every crate of the workspace that is part of a program: every
/// directory of `crates/` with a `src/`, without this crate, which only
/// tests use.
///
/// # Panics
///
/// When `crates/` cannot be read.
pub fn program_crates() -> Vec<String> {
    let mut crates: Vec<String> = std::fs::read_dir(crates_directory())
        .expect("crates/ is read")
        .map(|entry| entry.expect("an entry of crates/").path())
        .filter(|path| path.join("src").is_dir())
        .map(|path| {
            path.file_name()
                .expect("a name")
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name != env!("CARGO_PKG_NAME"))
        .collect();
    crates.sort();
    crates
}

/// The production code of these crates (`"mimir-core"`), every file below
/// their `src/` at any depth, sorted by name.
///
/// # Panics
///
/// When a crate has no `src/`, when a file cannot be read, when the file
/// of a module declared under `#[cfg(test)]` is not found, and when fewer
/// files or less code were read than `floor` says.
pub fn production_sources(crates: &[&str], floor: AtLeast) -> Vec<Source> {
    let root = crates_directory();
    let mut files = Vec::new();
    for name in crates {
        let source = root.join(name).join("src");
        assert!(source.is_dir(), "{} is no directory", source.display());
        let before = files.len();
        walk(&source, &mut files);
        assert!(files.len() > before, "{} holds no file", source.display());
    }
    files.sort();

    // First what every file says about tests, then what is left.
    let mut read = Vec::new();
    let mut test_files = BTreeSet::new();
    let mut test_directories = Vec::new();
    for path in files {
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let parted = part(&text);
        if parted.whole_file {
            test_files.insert(path.clone());
        }
        for module in &parted.modules {
            let (file, directory) = module_place(&path, module);
            if let Some(file) = file {
                test_files.insert(file);
            }
            test_directories.push(directory);
        }
        read.push((path, text, parted.code));
    }
    let sources: Vec<Source> = read
        .into_iter()
        .filter(|(path, _, _)| {
            !test_files.contains(path)
                && !test_directories
                    .iter()
                    .any(|directory| path.starts_with(directory))
        })
        .map(|(path, text, code)| Source {
            name: path
                .strip_prefix(&root)
                .expect("below crates/")
                .to_string_lossy()
                .into_owned(),
            path,
            text,
            code,
        })
        .collect();

    let bytes: usize = sources
        .iter()
        .map(|source| {
            source
                .code
                .bytes()
                .filter(|byte| !byte.is_ascii_whitespace())
                .count()
        })
        .sum();
    assert!(
        sources.len() >= floor.files && bytes >= floor.bytes,
        "the sources of {crates:?} were not read whole: {} files (at least {}), {bytes} bytes of \
         code (at least {})",
        sources.len(),
        floor.files,
        floor.bytes
    );
    sources
}

/// The production code of one module of a crate, whatever files it is in:
/// its own file (`src/<module>.rs`) and every file below the directory of
/// its name (`src/<module>/`), one after the other. A test that reads "the
/// code of the page" this way still reads all of it when the page is split
/// into parts.
///
/// # Panics
///
/// As [`production_sources`], and when the crate has no such module.
pub fn module_code(crate_name: &str, module: &str) -> String {
    let own = format!("{crate_name}/src/{module}.rs");
    let below = format!("{crate_name}/src/{module}/");
    let code: String = production_sources(&[crate_name], AtLeast { files: 1, bytes: 1 })
        .iter()
        .filter(|source| source.name == own || source.name.starts_with(&below))
        .map(|source| format!("{}\n", source.code))
        .collect();
    assert!(
        !code.trim().is_empty(),
        "{crate_name} has no code in a module {module}"
    );
    code
}

/// The production code of one source text: comments and what stands under
/// `#[cfg(test)]` are blanks, every line keeps its number. For a text that
/// begins with `#![cfg(test)]` everything is blank.
pub fn production_code(text: &str) -> String {
    let parted = part(text);
    if parted.whole_file {
        return blanked(text, &[0..text.len()]);
    }
    parted.code
}

/// Every `.rs` file below a directory.
fn walk(directory: &Path, found: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
    for entry in entries {
        let path = entry.expect("an entry of a source directory").path();
        if path.is_dir() {
            walk(&path, found);
        } else if path.extension().is_some_and(|ending| ending == "rs") {
            found.push(path);
        }
    }
}

/// A module that only a test build has.
#[derive(Debug, PartialEq, Eq)]
struct TestModule {
    name: String,
    /// What `#[path = "…"]` says, if it is there.
    path: Option<String>,
    /// Whether it is declared with `;`: its code is in a file of its own.
    declared: bool,
}

/// What [`part`] finds in one file.
struct Parted {
    code: String,
    modules: Vec<TestModule>,
    /// The file begins with `#![cfg(test)]`.
    whole_file: bool,
}

/// The file and the directory of a test module declared in `file`: the
/// file is left out, and so is everything below the directory (the
/// modules of that module).
fn module_place(file: &Path, module: &TestModule) -> (Option<PathBuf>, PathBuf) {
    let here = file.parent().expect("a source file lies in a directory");
    let stem = file
        .file_stem()
        .expect("a source file has a name")
        .to_string_lossy();
    // Where the modules of this file are: beside `mod.rs`, `lib.rs` and
    // `main.rs`, below a directory of its own name for any other file.
    let base = if matches!(&*stem, "mod" | "lib" | "main") {
        here.to_owned()
    } else {
        here.join(&*stem)
    };
    if !module.declared {
        return (None, base.join(&module.name));
    }
    if let Some(path) = &module.path {
        let named = here.join(path);
        assert!(
            named.is_file(),
            "{}: the test module {} names {}, which is no file",
            file.display(),
            module.name,
            named.display()
        );
        let directory = if named.file_stem().is_some_and(|stem| stem == "mod") {
            named.parent().expect("a directory").to_owned()
        } else {
            named.with_extension("")
        };
        return (Some(named), directory);
    }
    let flat = base.join(format!("{}.rs", module.name));
    let nested = base.join(&module.name).join("mod.rs");
    let found = if flat.is_file() {
        flat
    } else if nested.is_file() {
        nested
    } else {
        panic!(
            "{}: the file of the test module {} is neither {} nor {}",
            file.display(),
            module.name,
            flat.display(),
            nested.display()
        );
    };
    (Some(found), base.join(&module.name))
}

/// What a byte of a source text belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Code,
    Comment,
    /// A string or character literal, with its quotes.
    Literal,
}

fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80
}

/// The class of every byte of a text.
fn classes(text: &str) -> Vec<Class> {
    let bytes = text.as_bytes();
    let mut class = vec![Class::Code; bytes.len()];
    let mut at = 0;
    while at < bytes.len() {
        let rest = &bytes[at..];
        let (end, kind) = if rest.starts_with(b"//") {
            let end = rest
                .iter()
                .position(|byte| *byte == b'\n')
                .map_or(bytes.len(), |length| at + length);
            (end, Class::Comment)
        } else if rest.starts_with(b"/*") {
            (block_comment_end(bytes, at), Class::Comment)
        } else if let Some(end) = raw_string_end(bytes, at) {
            (end, Class::Literal)
        } else if bytes[at] == b'"' {
            (quoted_end(bytes, at, b'"'), Class::Literal)
        } else if let Some(end) = character_end(text, at) {
            (end, Class::Literal)
        } else {
            at += 1;
            continue;
        };
        class[at..end].fill(kind);
        at = end;
    }
    class
}

/// The end of the block comment that begins at `at`; they nest.
fn block_comment_end(bytes: &[u8], at: usize) -> usize {
    let mut depth = 0_usize;
    let mut at = at;
    while at < bytes.len() {
        if bytes[at..].starts_with(b"/*") {
            depth += 1;
            at += 2;
        } else if bytes[at..].starts_with(b"*/") {
            depth -= 1;
            at += 2;
            if depth == 0 {
                return at;
            }
        } else {
            at += 1;
        }
    }
    bytes.len()
}

/// The end of the literal that begins with `quote` at `at`: behind the
/// next `quote` that no backslash stands before.
fn quoted_end(bytes: &[u8], at: usize, quote: u8) -> usize {
    let mut at = at + 1;
    while at < bytes.len() {
        if bytes[at] == b'\\' {
            at += 2;
        } else if bytes[at] == quote {
            return at + 1;
        } else {
            at += 1;
        }
    }
    bytes.len()
}

/// The end of a raw string (`r"…"`, `r#"…"#`, also behind `b` or `c`) if
/// one begins with the `r` at `at`.
fn raw_string_end(bytes: &[u8], at: usize) -> Option<usize> {
    if bytes[at] != b'r' {
        return None;
    }
    // The `r` begins a word, or stands behind a `b` or `c` that does.
    let begins = |at: usize| at == 0 || !is_name_byte(bytes[at - 1]);
    let prefixed = at > 0 && matches!(bytes[at - 1], b'b' | b'c') && begins(at - 1);
    if !begins(at) && !prefixed {
        return None;
    }
    let hashes = bytes[at + 1..]
        .iter()
        .take_while(|byte| **byte == b'#')
        .count();
    let open = at + 1 + hashes;
    if bytes.get(open) != Some(&b'"') {
        // `r#name` is a name, not a string.
        return None;
    }
    let mut at = open + 1;
    while at < bytes.len() {
        if bytes[at] == b'"'
            && bytes[at + 1..]
                .iter()
                .take_while(|byte| **byte == b'#')
                .count()
                >= hashes
        {
            return Some(at + 1 + hashes);
        }
        at += 1;
    }
    Some(bytes.len())
}

/// The end of a character literal if one begins with the `'` at `at`;
/// `None` for the `'` of a lifetime or a label.
fn character_end(text: &str, at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    if bytes[at] != b'\'' {
        return None;
    }
    if bytes.get(at + 1) == Some(&b'\\') {
        return Some(quoted_end(bytes, at, b'\''));
    }
    let letter = text[at + 1..].chars().next()?;
    let behind = at + 1 + letter.len_utf8();
    (letter != '\'' && bytes.get(behind) == Some(&b'\'')).then_some(behind + 1)
}

/// The text with these ranges and all comments as blanks; line breaks
/// stay.
fn blanked(text: &str, ranges: &[Range<usize>]) -> String {
    let class = classes(text);
    let mut out = text.as_bytes().to_vec();
    for (at, byte) in out.iter_mut().enumerate() {
        let gone = class[at] == Class::Comment || ranges.iter().any(|range| range.contains(&at));
        if gone && *byte != b'\n' {
            *byte = b' ';
        }
    }
    String::from_utf8(out).expect("whole characters were made blanks")
}

/// An attribute: `#[…]` or `#![…]`.
struct Attribute {
    /// Its words without blanks, comments and the text of literals:
    /// `cfg(test)`, `path=`.
    words: String,
    inner: bool,
    /// Behind its `]`.
    end: usize,
}

/// The first place at or behind `at` that is code and no blank.
fn next_code(bytes: &[u8], class: &[Class], at: usize) -> usize {
    let mut at = at;
    while at < bytes.len() && (class[at] != Class::Code || bytes[at].is_ascii_whitespace()) {
        at += 1;
    }
    at
}

/// The attribute that begins with the `#` at `at`, if one does.
fn attribute(bytes: &[u8], class: &[Class], at: usize) -> Option<Attribute> {
    let mut open = next_code(bytes, class, at + 1);
    let inner = bytes.get(open) == Some(&b'!');
    if inner {
        open = next_code(bytes, class, open + 1);
    }
    if bytes.get(open) != Some(&b'[') {
        return None;
    }
    let mut depth = 0_usize;
    let mut words = String::new();
    for index in open..bytes.len() {
        if class[index] != Class::Code {
            continue;
        }
        match bytes[index] {
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(Attribute {
                        words,
                        inner,
                        end: index + 1,
                    });
                }
            }
            _ => {}
        }
        // Without the outer bracket itself.
        if index != open && !bytes[index].is_ascii_whitespace() {
            words.push(char::from(bytes[index]));
        }
    }
    None
}

/// Whether an attribute with these words means "only in a test build".
fn is_test_only(words: &str) -> bool {
    words == "cfg(test)" || words == "cfg(all(test))" || words.starts_with("cfg(all(test,")
}

/// The words that begin an item; anything else under an attribute is a
/// field, a statement, an arm or an expression.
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

/// The names and single signs of the code in a range, without blanks,
/// comments and literals.
fn words_of<'a>(text: &'a str, class: &[Class], range: Range<usize>) -> Vec<&'a str> {
    let bytes = text.as_bytes();
    let mut words = Vec::new();
    let mut at = range.start;
    while at < range.end {
        if class[at] != Class::Code || bytes[at].is_ascii_whitespace() {
            at += 1;
        } else if is_name_byte(bytes[at]) {
            let start = at;
            while at < range.end && class[at] == Class::Code && is_name_byte(bytes[at]) {
                at += 1;
            }
            words.push(&text[start..at]);
        } else {
            words.push(&text[at..=at]);
            at += 1;
        }
    }
    words
}

/// Where the thing that begins at `start` ends (see the head of this
/// file).
fn end_of(text: &str, class: &[Class], start: usize) -> usize {
    let bytes = text.as_bytes();
    let word_end = bytes[start..]
        .iter()
        .position(|byte| !is_name_byte(*byte))
        .map_or(bytes.len(), |length| start + length);
    let item = ITEM_WORDS.contains(&&text[start..word_end]);
    let mut depth = 0_usize;
    for at in start..bytes.len() {
        if class[at] != Class::Code {
            continue;
        }
        match bytes[at] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                if depth == 0 {
                    // What it stands in ends here: it ended before.
                    return at;
                }
                depth -= 1;
                if depth == 0 && bytes[at] == b'}' {
                    return at + 1;
                }
            }
            b';' if depth == 0 => return at + 1,
            b',' if depth == 0 && !item => return at + 1,
            _ => {}
        }
    }
    bytes.len()
}

/// The module a test-only item declares or holds, if it is a module:
/// `mod name;` or `mod name {`, also behind `pub` or `pub(…)`.
fn module_of(words: &[&str], path: Option<String>) -> Option<TestModule> {
    let mut words = words;
    if words.first() == Some(&"pub") {
        words = &words[1..];
        if words.first() == Some(&"(") {
            let close = words.iter().position(|word| *word == ")")?;
            words = &words[close + 1..];
        }
    }
    let [mod_word, name, then, ..] = words else {
        return None;
    };
    if *mod_word != "mod" || !matches!(*then, ";" | "{") {
        return None;
    }
    Some(TestModule {
        name: (*name).to_owned(),
        path,
        declared: *then == ";",
    })
}

/// The text between the first pair of `"` in a range: what
/// `#[path = "…"]` names.
fn quoted_in(text: &str, range: Range<usize>) -> Option<String> {
    let inside = &text[range];
    let start = inside.find('"')? + 1;
    let length = inside[start..].find('"')?;
    Some(inside[start..start + length].to_owned())
}

/// Parts a file into production code and what only a test build has.
fn part(text: &str) -> Parted {
    let bytes = text.as_bytes();
    let class = classes(text);
    let mut ranges = Vec::new();
    let mut modules = Vec::new();
    let mut whole_file = false;
    let mut at = 0;
    while at < bytes.len() {
        if class[at] != Class::Code || bytes[at] != b'#' {
            at += 1;
            continue;
        }
        let Some(found) = attribute(bytes, &class, at) else {
            at += 1;
            continue;
        };
        if !is_test_only(&found.words) {
            at = found.end;
            continue;
        }
        if found.inner {
            whole_file = true;
            break;
        }
        // More attributes may stand between this one and its item.
        let mut path = None;
        let mut start = next_code(bytes, &class, found.end);
        while bytes.get(start) == Some(&b'#') {
            let Some(more) = attribute(bytes, &class, start) else {
                break;
            };
            if more.words.starts_with("path=") {
                path = quoted_in(text, start..more.end);
            }
            start = next_code(bytes, &class, more.end);
        }
        let end = end_of(text, &class, start);
        if let Some(module) = module_of(&words_of(text, &class, start..end), path) {
            modules.push(module);
        }
        ranges.push(at..end);
        // At least one step, whatever was found.
        at = end.max(at + 1);
    }
    Parted {
        code: blanked(text, &ranges),
        modules,
        whole_file,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What stands under `#[cfg(test)]` is gone up to its end and nothing
    /// behind it, wherever in the file it stands; the lines keep their
    /// numbers.
    ///
    /// Fails with the old cut (`text.split("#[cfg(test)]\nmod ")`, first
    /// part): the code behind a test module declared at the top is then
    /// not read, which is how `installer/mod.rs` went unseen.
    #[test]
    fn test_items_are_left_out_and_the_code_behind_them_is_read() {
        let text = "\
#[cfg(test)]
mod declared_tests;

pub fn first() -> &'static str { \"mimir-one\" }

#[cfg(test)]
mod tests {
    fn helper() { let _ = \"only-in-tests\"; }
}

#[cfg(all(test, unix))]
fn also_a_test() { let _ = '}'; }

pub fn second() -> u8 { b'{' }
";
        let code = production_code(text);
        assert_eq!(code.lines().count(), text.lines().count());
        assert!(code.contains("pub fn first() -> &'static str { \"mimir-one\" }"));
        assert!(code.contains("pub fn second() -> u8 { b'{' }"), "{code}");
        assert!(!code.contains("declared_tests"));
        assert!(!code.contains("only-in-tests"));
        assert!(!code.contains("also_a_test"));
        let line = |needle: &str, of: &str| of.lines().position(|line| line.contains(needle));
        assert_eq!(line("second", &code), line("second", text));
    }

    /// Comments are no code; text in a string is, and a `#[cfg(test)]`
    /// written in a string or a comment hides nothing.
    ///
    /// Fails if `part` looks at bytes that are no code: the function
    /// behind the string is then left out.
    #[test]
    fn comments_go_and_strings_stay_and_neither_hides_code() {
        let text = "\
// Command::new(\"ssh\") in a comment
/* and /* nested */ here: #[cfg(test)] */
const SCRIPT: &str = r#\"#[cfg(test)] \"quoted\" \"#;
const OTHER: &str = \"#[cfg(test)]\";
fn kept<'a>(word: &'a str) -> char { let _ = word; '\\'' }
";
        let code = production_code(text);
        assert!(!code.contains("Command::new"));
        assert!(!code.contains("nested"));
        assert!(code.contains("const SCRIPT: &str = r#\"#[cfg(test)] \"quoted\" \"#;"));
        assert!(code.contains("const OTHER"));
        assert!(
            code.contains("fn kept<'a>(word: &'a str) -> char"),
            "{code}"
        );
    }

    /// A field, a statement and an arm under the attribute end where they
    /// end, and an attribute that also holds outside of tests hides
    /// nothing.
    ///
    /// Fails if `end_of` treats them as items: the field would take the
    /// rest of the struct with it.
    #[test]
    fn what_is_no_item_ends_at_its_comma_or_semicolon() {
        let text = "\
struct Kept {
    #[cfg(test)]
    seen: Vec<(u8, u8)>,
    stays: u8,
    #[cfg(test)]
    last: u8
}
fn run() {
    #[cfg(test)]
    let gone = [1; 2];
    let here = 1;
}
#[cfg(any(test, feature = \"x\"))]
fn in_both() {}
#[cfg(not(test))]
fn only_real() {}
";
        let code = production_code(text);
        assert!(!code.contains("seen"));
        assert!(!code.contains("last"));
        assert!(!code.contains("gone"));
        for kept in [
            "stays: u8",
            "let here = 1;",
            "fn in_both",
            "fn only_real",
            "fn run",
        ] {
            assert!(code.contains(kept), "{kept}: {code}");
        }
        // The brackets still pair: nothing took a closing one with it.
        assert_eq!(code.matches('{').count(), code.matches('}').count());
    }

    /// The modules that only tests have are named, with what `#[path]`
    /// says and whether their code is in a file of its own.
    ///
    /// Fails if a module declared behind `pub(crate)` or with a `#[path]`
    /// is not seen: its file would be read as production code.
    #[test]
    fn test_modules_are_found_with_their_files() {
        let parted = part(
            "#[cfg(test)]\n#[path = \"store_checks.rs\"]\nmod checks;\n\
             #[cfg(test)] pub(crate) mod testing { }\n\
             mod real;\n#[cfg(test)]\nuse real::Thing;\n",
        );
        assert_eq!(
            parted.modules,
            [
                TestModule {
                    name: "checks".to_owned(),
                    path: Some("store_checks.rs".to_owned()),
                    declared: true,
                },
                TestModule {
                    name: "testing".to_owned(),
                    path: None,
                    declared: false,
                },
            ]
        );
        assert!(parted.code.contains("mod real;"));
        assert!(!parted.whole_file);
        assert!(part("//! Tests.\n#![cfg(test)]\nfn a() {}\n").whole_file);
        assert_eq!(production_code("#![cfg(test)]\nfn a() {}\n").trim(), "");
    }

    /// The reader walks every crate at any depth, leaves the files of
    /// tests out, and its floor fails a reader that saw too little.
    ///
    /// Fails if `walk` stops at the first level (`src/ssh/chain.rs` is
    /// then missing), and if a module declared under `#[cfg(test)]` is not
    /// left out (`installer_tests.rs` is then there).
    #[test]
    fn the_workspace_is_read_at_any_depth_without_the_files_of_tests() {
        let crates = program_crates();
        assert!(crates.iter().any(|name| name == "mimir-core"), "{crates:?}");
        assert!(!crates.iter().any(|name| name == "mimir-testkit"));
        let names: Vec<&str> = crates.iter().map(String::as_str).collect();
        let sources = production_sources(
            &names,
            AtLeast {
                files: 100,
                bytes: 2_000_000,
            },
        );
        let has = |name: &str| sources.iter().any(|source| source.is(name));
        assert!(has("mimir-core/src/lib.rs"));
        assert!(has("mimir-core/src/installer/mod.rs"));
        assert!(
            sources
                .iter()
                .any(|source| source.name.matches('/').count() >= 3),
            "no file below a subdirectory of a src/ was read"
        );
        for source in &sources {
            assert!(
                !source.file_name().ends_with("_tests.rs"),
                "{} is a file of tests",
                source.name
            );
        }

        // A module is its file and what lies below the directory of its
        // name.
        let installer = module_code("mimir-core", "installer");
        assert!(installer.contains("mod way;"), "installer/mod.rs is read");
        assert!(!installer.contains("#[test]"));
        let none = std::panic::catch_unwind(|| module_code("mimir-core", "no_such_module"));
        assert!(none.is_err());

        let too_much = std::panic::catch_unwind(|| {
            production_sources(
                &["mimir-judge"],
                AtLeast {
                    files: 10_000,
                    bytes: 0,
                },
            )
        });
        assert!(too_much.is_err(), "the floor let a small read pass");
    }
}
