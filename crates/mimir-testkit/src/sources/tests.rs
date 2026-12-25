//! The tests of the reader of the sources (`../sources.rs`): what it
//! leaves out, what it keeps, and where it refuses to guess.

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

/// A field under `#[cfg(test)]` that is `pub` ends at its comma like
/// any other field (finding TH-2 of the review): `pub` alone does not
/// make an item.
///
/// Fails if `pub` counts as the first word of an item: the walk then
/// runs to the `}` of the struct, the field with the secret bytes is
/// blank, and a rule about such fields passes without having seen it.
#[test]
fn a_public_field_for_tests_does_not_take_the_fields_behind_it() {
    let text = "\
#[derive(Debug)]
pub struct Held {
    #[cfg(test)]
    pub seen: Vec<(u8, u8)>,
    key: Zeroizing<[u8; 32]>,
    #[cfg(test)]
    pub(crate) asked: usize,
    pub name: String,
}
#[cfg(test)]
pub(crate) fn only_for_tests() {}
#[cfg(test)]
pub struct OnlyForTests { pub a: u8, pub b: u8 }
fn real() {}
";
    let code = production_code(text);
    for kept in [
        "key: Zeroizing<[u8; 32]>,",
        "pub name: String,",
        "fn real() {}",
    ] {
        assert!(code.contains(kept), "{kept}: {code}");
    }
    for gone in ["seen", "asked", "only_for_tests", "OnlyForTests", "pub b"] {
        assert!(!code.contains(gone), "{gone}: {code}");
    }
    assert_eq!(code.matches('{').count(), code.matches('}').count());
}

/// `#![cfg(test)]` leaves out what it stands in: the whole file only
/// where it stands at its top, and the one module where it is the
/// inner attribute of an inline module (finding TH-2 of the review).
///
/// Fails if any `#![cfg(test)]` drops the file: `real` and
/// `also_real` are then not read.
#[test]
fn an_inner_attribute_leaves_out_its_own_module_and_no_more() {
    let text = "\
//! A file of the program.
#![allow(dead_code)]
fn real() {}
mod checks {
    #![cfg(test)]
    fn only_checked() { let _ = \"}\"; }
}
fn also_real() {}
";
    let parted = part(text);
    assert!(!parted.whole_file);
    assert!(parted.code.contains("fn real() {}"));
    assert!(parted.code.contains("fn also_real() {}"), "{}", parted.code);
    assert!(!parted.code.contains("only_checked"));
    assert_eq!(parted.code.lines().count(), text.lines().count());

    // At the top, behind comments and other inner attributes: the file.
    let top = "//! Tests.\n\n#![allow(dead_code)]\n// why\n#![cfg(test)]\nfn a() {}\n";
    assert!(part(top).whole_file);
}

/// Brackets and quotes that are no code change nothing: in strings,
/// raw strings with hashes, characters, bytes and comments, inside
/// what is left out and behind it.
///
/// Fails if `classes` takes one of them for code: the item under the
/// attribute then ends early or late, and `after` is cut or `inside`
/// stays.
#[test]
fn brackets_in_strings_characters_and_comments_do_not_count() {
    let text = "\
#[cfg(test)]
fn inside() {
    let _ = (\"}{\", '}', b'{', '\\\\', r\"}\", r##\"\"#}\"##, br#\"{\"#);
    // } and a quote \" in a comment
    /* { /* } */ ' */
    let _: &'static str = \"\\\"}\";
}
const AFTER: [&str; 3] = [\"{\", r#\"}\"#, \"#[cfg(test)]\"]; // {
fn after<'a>(x: &'a u8) -> char { let _ = x; '\"' }
";
    let code = production_code(text);
    assert!(!code.contains("inside"), "{code}");
    assert!(code.contains("const AFTER: [&str; 3] = [\"{\", r#\"}\"#, \"#[cfg(test)]\"];"));
    assert!(code.contains("fn after<'a>(x: &'a u8) -> char { let _ = x; '\"' }"));
}

/// Where the reader cannot tell what belongs to a test, it fails; it
/// never guesses and reads on (finding TH-2 of the review).
///
/// Fails if `end_of` gives the end of the file for an item whose
/// brackets do not pair, or `part` passes over an inner attribute it
/// finds no braces around.
#[test]
fn what_cannot_be_decided_fails_loudly() {
    for undecided in [
        // The brackets of the item do not pair.
        "fn real() {}\n#[cfg(test)]\nfn broken() { (\n",
        // An attribute that does not end.
        "fn real() {}\n#[cfg(test\nfn broken() {}\n",
        // An inner attribute behind code, with no braces around it.
        "fn real() {}\n#![cfg(test)]\nfn more() {}\n",
    ] {
        let read = std::panic::catch_unwind(|| production_code(undecided));
        assert!(read.is_err(), "read without a word: {undecided}");
    }
}
