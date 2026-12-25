//! The first words of a command, as an approval rule holds them.

use super::*;

/// How many words of a simple command the question offers for "commands
/// that begin so": the program, and the next word if it is a plain
/// subcommand (`git status`, `cargo test`), not an option or a path.
pub fn suggested_words(words: &[String]) -> usize {
    match words {
        [] => 0,
        [_] => 1,
        [_, second, ..] if is_subcommand(second) => 2,
        _ => 1,
    }
}

/// Whether these words can be a rule: 1 to [`MAX_RULE_WORDS`] plain words
/// that make a simple command with no danger, nothing refused.
pub fn is_rule_words(words: &[String]) -> bool {
    if words.is_empty() || words.len() > MAX_RULE_WORDS {
        return false;
    }
    if !words.iter().all(|word| is_plain_word(word)) {
        return false;
    }
    let judgment = judge(&words.join(" "), &[]);
    judgment.may_be_ruled() && judgment.words == words
}

/// Whether these words can be one of the user's own dangerous patterns: 1
/// to [`MAX_RULE_WORDS`] plain words.
pub fn is_pattern_words(words: &[String]) -> bool {
    (1..=MAX_RULE_WORDS).contains(&words.len()) && words.iter().all(|word| is_plain_word(word))
}

/// Whether a rule (its words) covers the words of a simple command: the
/// same first words, compared as whole words.
pub fn covers(rule: &[String], words: &[String]) -> bool {
    !rule.is_empty() && words.len() >= rule.len() && words[..rule.len()] == *rule
}
