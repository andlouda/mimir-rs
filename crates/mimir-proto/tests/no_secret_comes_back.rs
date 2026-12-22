//! A guard for whoever adds a message: a secret goes from the window to the
//! core and never back (`docs/SPEC.md`, "Secrets"). No answer, event or
//! answer of the window (the test interface) carries a type that holds a
//! typed secret, however deep it sits.
//!
//! The types are read from the sources of this crate: a type holds a
//! secret if its definition names `SecretText` or a type that holds one.

use std::collections::BTreeSet;

const SOURCES: [&str; 3] = [
    include_str!("../src/lib.rs"),
    include_str!("../src/control.rs"),
    include_str!("../src/ssh.rs"),
];

/// The messages that go from the core or the window to a client: the
/// window, a test, or an AI client of the control interface.
const OUTGOING: [&str; 5] = [
    "Response",
    "Event",
    "UiResponse",
    "ControlResponse",
    "ServerMessage",
];

/// Every `pub struct` and `pub enum` of the sources with its body: from
/// its name to the end of its braces (or of its line, for one without).
fn definitions() -> Vec<(String, String)> {
    let mut found = Vec::new();
    for source in SOURCES {
        let mut rest = source;
        while let Some(at) = ["pub struct ", "pub enum "]
            .iter()
            .filter_map(|start| rest.find(start).map(|at| (at, start.len())))
            .min()
        {
            let after = &rest[at.0 + at.1..];
            let name: String = after
                .chars()
                .take_while(|character| character.is_alphanumeric() || *character == '_')
                .collect();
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
            // What the comments say is no part of the type.
            let code: String = after[..body_end]
                .lines()
                .map(|line| line.split("//").next().unwrap_or(""))
                .collect::<Vec<_>>()
                .join("\n");
            found.push((name, code));
            rest = &after[body_end..];
        }
    }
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
