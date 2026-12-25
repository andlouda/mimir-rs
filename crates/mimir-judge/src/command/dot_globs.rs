//! Switches that let a wildcard stand for names that begin with a dot
//! ([`super::Pattern::DotGlobs`]; finding Q12 of the sixth review, finding
//! R32 of the seventh): from then on a plain `*` can be `.ssh`, and no
//! other rule reads it so. bash has an option and a variable for it, zsh an
//! option in several spellings, a letter for it and a qualifier for one
//! pattern.

use super::{base_name, decode_escapes, expand_braces, flatten, lex, without_variables};

/// Whether a command tells a shell that a wildcard also stands for names
/// that begin with a dot ([`super::Pattern::DotGlobs`]), in any of its readings.
/// The scripts of the checking hook on a host look the same way. Switching
/// it off again is not told apart: that asks too, and does no harm.
pub(super) fn lets_globs_take_dots(command: &str) -> bool {
    let decoded = decode_escapes(command);
    let bare = without_variables(command);
    let both = without_variables(&decoded);
    for form in [command, decoded.as_str(), bare.as_str(), both.as_str()] {
        let segments = lex(form).segments;
        let flat = flatten(form);
        let mut words = segments
            .iter()
            .chain(&flat)
            .flat_map(|segment| segment.words.iter().chain(&segment.targets));
        let switches = words.any(|word| match expand_braces(word) {
            Some(written) => written.iter().any(|word| is_dot_glob_switch(word)),
            None => is_dot_glob_switch(word),
        });
        if switches
            || has_dot_qualifier(form)
            || segments
                .iter()
                .chain(&flat)
                .any(|segment| sets_glob_dots_by_letter(&segment.words))
        {
            return true;
        }
    }
    false
}

/// Whether a text holds a glob qualifier of zsh that lets this one pattern
/// take dotted names: parentheses at the end of a word with a `D` among
/// their letters (`~/*/config(D)`, `*(ND.)`, `*(#qD)`), behind a wildcard
/// in that word. A qualifier changes nothing for a word without one, and
/// without that condition every `name(…D…)` in a text asked: `git commit
/// -m "Refuse verdict(Deny) early"`, `grep 'Some(Deny) =>'` (finding J10 of
/// the review of 24 December 2026). Not for a substitution (`$(D)`).
fn has_dot_qualifier(text: &str) -> bool {
    let ends_word = |character: Option<char>| {
        character.is_none_or(|character| {
            character.is_whitespace() || matches!(character, ';' | '|' | '&' | ')' | '<' | '>')
        })
    };
    let characters: Vec<char> = text.chars().collect();
    let mut open = None;
    // A wildcard stands in the word so far.
    let mut wild = false;
    for (at, character) in characters.iter().enumerate() {
        match *character {
            '(' => {
                // Behind a word, not behind a blank, an operator or `$`.
                let attached = at > 0 && {
                    let before = characters[at - 1];
                    !before.is_whitespace()
                        && !matches!(before, '$' | ';' | '|' | '&' | '<' | '>' | '(')
                };
                open = (attached && wild).then_some(at);
                wild = false;
            }
            ')' => {
                wild = false;
                if let Some(from) = open.take() {
                    if characters[from + 1..at].contains(&'D')
                        && ends_word(characters.get(at + 1).copied())
                    {
                        return true;
                    }
                }
            }
            '*' | '?' | '[' => wild = true,
            ';' | '|' | '&' | '<' | '>' => wild = false,
            other if other.is_whitespace() => {
                open = None;
                wild = false;
            }
            _ => {}
        }
    }
    false
}

/// Whether these words switch `GLOB_DOTS` on or off by its letter: zsh
/// knows the option as `-4` too (`zsh -4 -c …`, `setopt -4`, `set +4`).
/// Elsewhere the letter means other things (`curl -4`), so it counts only
/// behind the name of zsh or of the builtins that set options.
fn sets_glob_dots_by_letter(words: &[String]) -> bool {
    let mut sets_options = false;
    for word in words {
        if sets_options
            && word.starts_with(['-', '+'])
            && word[1..].contains('4')
            && word[1..].bytes().all(|byte| byte.is_ascii_alphanumeric())
        {
            return true;
        }
        sets_options |= matches!(base_name(word), "zsh" | "set" | "setopt" | "unsetopt");
    }
    false
}

/// Whether a word is the option by which `*` stands for dotted names too:
/// `dotglob` (bash, and zsh knows it as well), `globdots` (zsh, which reads
/// `GLOB_DOTS` and `noglobdots` as the same option), alone or in one word
/// with its flag (`-oglobdots`), or in the long form zsh takes when it is
/// started (`--globdots`, `--no-glob-dots`, `+-globdots`: dashes in the
/// name count for nothing there; finding R32 of the seventh review). Or the
/// variable that switches it on in bash (`GLOBIGNORE=x`,
/// `--setenv=GLOBIGNORE=x`).
fn is_dot_glob_switch(word: &str) -> bool {
    if word
        .split('=')
        .any(|name| name.trim_end_matches('+') == "GLOBIGNORE")
    {
        return true;
    }
    let name = word.replace('_', "").to_ascii_lowercase();
    let long = name
        .strip_prefix("--")
        .or_else(|| name.strip_prefix("+-"))
        .map(|rest| rest.replace('-', ""));
    if let Some(long) = &long {
        if matches!(
            long.strip_prefix("no").unwrap_or(long),
            "dotglob" | "globdots"
        ) {
            return true;
        }
    }
    ["dotglob", "globdots"].iter().any(|option| {
        name.strip_suffix(option)
            .is_some_and(|before| match before.strip_prefix(['-', '+']) {
                Some(flags) => flags.bytes().all(|byte| byte.is_ascii_alphabetic()),
                None => matches!(before, "" | "no"),
            })
    })
}
