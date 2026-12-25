//! A guard for whoever adds a message: a secret goes from the window to the
//! core and never back (`docs/SPEC.md`, "Secrets"). No answer, event or
//! answer of the window (the test interface) carries a type that holds a
//! typed secret, however deep it sits.
//!
//! The types are read from the sources of this crate: a type holds a
//! secret if its definition names `SecretText` or a type that holds one.
//! Every file of the crate is read, at any depth, and every type of any
//! visibility, with the aliases (finding TQ-5: three of the eight files
//! were, by name, and only `pub` types). To see the test fail: add
//! `pub struct Carried { pub text: SecretText }` to `src/copies.rs` and a
//! field `carried: crate::copies::Carried` to a variant of `Response`.

use std::collections::BTreeSet;

/// The messages that go from the core or the window to a client: the
/// window, a test, or an AI client of the control interface.
const OUTGOING: [&str; 5] = [
    "Response",
    "Event",
    "UiResponse",
    "ControlResponse",
    "ServerMessage",
];

/// Every struct, enum, union and type alias of the crate with its body:
/// from its name to the end of its braces (or to its `;`, for one
/// without). Comments are no part of a type: the reader has taken them
/// out, with everything only a test build has.
fn definitions() -> Vec<(String, String)> {
    let sources = mimir_testkit::sources::production_sources(
        &["mimir-proto"],
        mimir_testkit::sources::AtLeast {
            files: 6,
            bytes: 70_000,
        },
    );
    let part = |character: char| character.is_alphanumeric() || character == '_';
    let mut found = Vec::new();
    for source in &sources {
        let code = source.code.as_str();
        for keyword in ["struct ", "enum ", "union ", "type "] {
            for (at, _) in code.match_indices(keyword) {
                let after = &code[at + keyword.len()..];
                let name: String = after
                    .chars()
                    .take_while(|character| part(*character))
                    .collect();
                // The keyword as a word of its own, with a name behind it.
                if name.is_empty() || code[..at].chars().next_back().is_some_and(part) {
                    continue;
                }
                let body_end = match (after.find('{'), after.find(';')) {
                    (Some(open), semicolon) if semicolon.is_none_or(|end| open < end) => {
                        let mut depth = 0;
                        let mut end = after.len();
                        for (index, character) in after[open..].char_indices() {
                            match character {
                                '{' => depth += 1,
                                '}' => {
                                    depth -= 1;
                                    if depth == 0 {
                                        end = open + index + 1;
                                        break;
                                    }
                                }
                                _ => {}
                            }
                        }
                        end
                    }
                    (_, Some(end)) => end,
                    _ => after.len(),
                };
                found.push((name, after[..body_end].to_owned()));
            }
        }
    }
    // 159 when this was written.
    assert!(found.len() > 120, "the types are found: {}", found.len());
    found
}

/// Whether `text` names `word` as a whole word.
fn names(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        let part = |character: Option<char>| {
            character.is_some_and(|character| character.is_alphanumeric() || character == '_')
        };
        !part(before) && !part(after)
    })
}

#[test]
fn no_message_back_from_the_core_or_the_window_can_hold_a_secret() {
    let definitions = definitions();
    for outgoing in OUTGOING {
        assert!(
            definitions.iter().any(|(name, _)| name == outgoing),
            "{outgoing} is not found: the guard would see nothing"
        );
    }
    // The types that hold a secret, to the end.
    let mut holding: BTreeSet<String> = ["SecretText".to_owned()].into();
    loop {
        let more: Vec<String> = definitions
            .iter()
            .filter(|(name, body)| {
                !holding.contains(name) && holding.iter().any(|held| names(body, held))
            })
            .map(|(name, _)| name.clone())
            .collect();
        if more.is_empty() {
            break;
        }
        holding.extend(more);
    }
    // What a secret travels in, and nothing that goes back.
    assert!(holding.contains("Request") && holding.contains("VaultProof"));
    for outgoing in OUTGOING {
        assert!(
            !holding.contains(outgoing),
            "{outgoing} can hold a secret: {holding:?}"
        );
    }
}
