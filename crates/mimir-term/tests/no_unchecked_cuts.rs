//! No text of a pane or of a session file is cut with `text[a..b]`
//! (`docs/SPEC.md`, "Isolation: was über ein Terminal hinaus gilt", finding
//! I2 of the audit of the isolation): such a cut panics inside a character,
//! and the message of the panic quotes the text. The cuts go through
//! `mimir_proto::cut::part`. This test reads the sources and fails for
//! every index with a range in them that is not one of the cuts of plain
//! bytes named here, whose panic names positions and no content.
//!
//! Fails if one of the cuts in the files below is written with an index
//! again (for example `part(text, ..start)` back to `text[..start]`).

use std::path::Path;

/// The files that cut what a pane showed or an agent wrote, each with the
/// names of the byte slices (`&[u8]`, never `str`) it may index by a range.
const FILES: [(&str, &[&str]); 4] = [
    ("links.rs", &[]),
    ("references.rs", &[]),
    ("terminal.rs", &["bytes", "joined", "rest"]),
    // `marks` are characters, and the one without a name is an empty list.
    ("terminal/cells.rs", &["marks", ""]),
];

/// The indexes with a range in one line: for each the name in front of the
/// bracket. An index is `name[..]` with `..` between the brackets and
/// neither `,` nor `;` there (those are patterns and types).
fn range_indexes(line: &str) -> Vec<String> {
    let characters: Vec<char> = line.chars().collect();
    let mut found = Vec::new();
    for (at, character) in characters.iter().enumerate() {
        if *character != '[' {
            continue;
        }
        let inside: String = characters[at + 1..]
            .iter()
            .take_while(|inner| !matches!(**inner, ']' | ',' | ';'))
            .collect();
        let closed = characters.get(at + 1 + inside.chars().count()) == Some(&']');
        if !closed || !inside.contains("..") {
            continue;
        }
        let mut name: Vec<char> = characters[..at]
            .iter()
            .rev()
            .take_while(|before| before.is_alphanumeric() || **before == '_')
            .copied()
            .collect();
        name.reverse();
        found.push(name.into_iter().collect());
    }
    found
}

#[test]
fn no_text_is_cut_by_an_index_with_a_range() {
    let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut unchecked = Vec::new();
    for (file, bytes) in FILES {
        let text = std::fs::read_to_string(sources.join(file)).expect("the source is there");
        for (number, line) in text.lines().enumerate() {
            let code = line.trim_start();
            // The tests of a file may cut their own fixed texts.
            if code == "#[cfg(test)]" {
                break;
            }
            if code.starts_with("//") {
                continue;
            }
            for name in range_indexes(line) {
                if !bytes.contains(&name.as_str()) {
                    unchecked.push(format!("{file}:{}: {name}[..]", number + 1));
                }
            }
        }
    }
    assert!(
        unchecked.is_empty(),
        "cut with mimir_proto::cut::part instead: {unchecked:#?}"
    );
}

#[test]
fn the_look_at_a_line_finds_an_index_and_no_pattern() {
    assert_eq!(range_indexes("let rest = &text[start..];"), ["text"]);
    assert_eq!(
        range_indexes("x(&rest[..length], run[a..b])"),
        ["rest", "run"]
    );
    assert!(range_indexes("let [first, ..] = parts;").is_empty());
    assert!(range_indexes("let empty = [0u8; 4]; a..b").is_empty());
    assert!(range_indexes("part(text, ..start)").is_empty());
}
