//! What a shell runs that does not stand on the line (finding H1 of the
//! second review of auto mode, 30 December 2026; `docs/SPEC.md`, "Automodus
//! eines Panes", "Was nicht auf der Zeile steht"): a line of its history
//! (`!!`, `!rm`, `^a^b`, `fc -s`, the `r` of zsh), a file (`source x`), text
//! it builds first and reads as a command afterwards (`eval "$x"`).
//!
//! The judge reads words. Of such a command it has none of those that run,
//! so it can say nothing of it: it is never simple, and in a pane in auto
//! mode it is asked about.
//!
//! Aliases and functions the shell has already are of the same kind, and
//! nothing on the line tells them: they cannot be found here.

/// What one pass over a line finds that the readings of the judge do not.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Unseen {
    /// It recalls something from the history of the shell.
    pub(super) recalls: bool,
    /// A bracket stands where one shell reads another thing than the next:
    /// a qualifier of zsh behind a wildcard runs code (`*(e:'…':)`), and
    /// `=(…)` is a substitution there.
    pub(super) odd_bracket: bool,
    /// It has a comment. bash drops it; zsh at its prompt takes `#` for a
    /// word like any other, and runs what stands behind a `;` in it.
    pub(super) comment: bool,
    /// Such a comment holds something a shell would act on.
    pub(super) live_comment: bool,
}

impl Unseen {
    /// Whether anything of the line runs, or can, that was not read.
    pub(super) fn is_unread(self) -> bool {
        self.recalls || self.odd_bracket || self.live_comment
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Quote {
    None,
    Single,
    /// `$'…'`: a backslash takes the next character with it.
    Dollar,
    Double,
}

/// Whether a `!` in front of this character stands for itself. bash and zsh
/// agree on a blank, a line break, the end and `=`; on every other one some
/// shell looks into its history.
fn leaves_the_mark_alone(next: Option<char>) -> bool {
    next.is_none_or(|next| next.is_whitespace() || next == '=')
}

/// Whether a line of a text begins with `^`: the last command with one text
/// put in the place of another.
fn begins_a_quick_substitution(text: &str) -> bool {
    text.lines().any(|line| line.trim_start().starts_with('^'))
}

/// Looks at a line as the shell reads it before it splits it into words:
/// quotes one after the other, not inside each other. Only single quotes
/// keep a `!` from the history.
pub(super) fn look(text: &str) -> Unseen {
    let mut found = Unseen {
        recalls: begins_a_quick_substitution(text),
        ..Unseen::default()
    };
    let chars: Vec<char> = text.chars().collect();
    let mut quote = Quote::None;
    // A substitution inside double quotes has quotes of its own, and shells
    // do not agree on them here: then no quote hides anything.
    let mut nested = false;
    let mut in_comment = false;
    let mut at = 0;
    while at < chars.len() {
        let one = chars[at];
        let next = chars.get(at + 1).copied();
        let before = at.checked_sub(1).map(|place| chars[place]);
        // The history is looked into before a comment is one.
        if one == '!' && !matches!(quote, Quote::Single | Quote::Dollar) {
            found.recalls |= !leaves_the_mark_alone(next);
        }
        if in_comment {
            found.live_comment |= matches!(one, ';' | '|' | '&' | '$' | '`' | '(' | '<' | '>');
            in_comment = one != '\n';
            at += 1;
            continue;
        }
        match (quote, one) {
            (Quote::Single, '\'') | (Quote::Dollar, '\'') | (Quote::Double, '"') => {
                quote = Quote::None;
            }
            (Quote::Single, _) => {}
            (_, '\\') => at += 1,
            (Quote::Double, '`') => nested = true,
            (Quote::Double, '$') => nested |= next == Some('('),
            (Quote::None, '\'') => {
                quote = if before == Some('$') {
                    Quote::Dollar
                } else {
                    Quote::Single
                };
            }
            (Quote::None, '"') => quote = Quote::Double,
            (Quote::None, '#')
                if before.is_none_or(|before| {
                    before.is_whitespace() || matches!(before, ';' | '&' | '|' | '(' | ')')
                }) =>
            {
                found.comment = true;
                in_comment = true;
            }
            (Quote::None, '(') => {
                let is_usual = before.is_none_or(|before| {
                    before.is_whitespace()
                        || matches!(
                            before,
                            ';' | '&' | '|' | '(' | '$' | '<' | '>' | '=' | '{' | '`'
                        )
                });
                // `a=(…)` is a list, `=(…)` alone runs what it holds.
                let is_substitution = before == Some('=')
                    && at.checked_sub(2).is_none_or(|place| {
                        chars[place].is_whitespace() || matches!(chars[place], ';' | '&' | '|')
                    });
                found.odd_bracket |= !is_usual || is_substitution;
            }
            _ => {}
        }
        at += 1;
    }
    // Flags of zsh and an operator of bash that read a value as a command.
    found.odd_bracket |= text.contains("${(") || text.contains("@P}");
    if nested {
        found.recalls |= recalls_in_data(text);
    }
    found
}

/// Whether text that is data to the command it belongs to (the body of a
/// here-document) recalls something all the same: a shell at its prompt
/// looks into its history for every line it is given, before it knows what
/// the line is for. No quote protects anything here.
pub(super) fn recalls_in_data(text: &str) -> bool {
    begins_a_quick_substitution(text)
        || text
            .match_indices('!')
            .any(|(at, _)| !leaves_the_mark_alone(text[at + 1..].chars().next()))
}

/// Whether a word is filled in by the shell before the program gets it:
/// there is a variable or a substitution in it that no single quote holds.
/// What such a word hands to `eval`, `sh -c` or `ssh` is read as a command
/// once more, with whatever was filled in.
pub(super) fn is_filled_in(raw: &str) -> bool {
    let mut quote = Quote::None;
    let mut chars = raw.chars().peekable();
    while let Some(one) = chars.next() {
        match (quote, one) {
            (Quote::Single, '\'') | (Quote::Dollar, '\'') | (Quote::Double, '"') => {
                quote = Quote::None;
            }
            (Quote::Single, _) => {}
            (_, '\\') => {
                chars.next();
            }
            (Quote::Dollar, _) => {}
            (Quote::None, '\'') => quote = Quote::Single,
            (Quote::None, '"') => quote = Quote::Double,
            (_, '`') => return true,
            (_, '$') => match chars.peek() {
                Some('\'') if quote == Quote::None => {
                    chars.next();
                    quote = Quote::Dollar;
                }
                Some(next)
                    if next.is_alphanumeric()
                        || matches!(next, '_' | '{' | '(' | '@' | '*' | '!' | '?' | '#') =>
                {
                    return true;
                }
                _ => {}
            },
            _ => {}
        }
    }
    false
}

/// Whether a program runs text that is not among its words: a line of the
/// history, a file read into the shell of the pane itself, a line handed on
/// to the shell once more, a program that was stopped before.
pub(super) fn runs_what_is_not_there<W: AsRef<str>>(program: &str, arguments: &[W]) -> bool {
    let has = |letters: &[char]| {
        arguments
            .iter()
            .map(AsRef::as_ref)
            .any(|word: &str| super::is_short_cluster(word) && word.contains(letters))
    };
    match program {
        // `fc -l` tells; everything else runs or edits a line and runs it.
        "fc" => !has(&['l']) || has(&['s', 'e']),
        "history" => has(&['s', 'p']),
        "mapfile" | "readarray" => has(&['C']),
        "compgen" => has(&['C', 'F']),
        "r" | "source" | "." | "eval" | "fg" => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The production change this fails for: a form of the history that is
    /// taken for a plain word, or a plain `!` taken for the history.
    #[test]
    fn what_a_shell_takes_from_its_history_is_found() {
        for line in [
            "!!",
            "!sudo",
            "!-3",
            "!3",
            "!?foo?",
            "!$",
            "!*",
            "!#",
            "^a^b",
            "  ^a^b^",
            "ls !$",
            "ls; !!",
            "echo \"!!\"",
            "echo \"a!b\"",
            "echo $(!!)",
            "ls\n!!",
            "ls\n^a^b",
            "ls # !!",
            "echo \"$(echo \"it's\")\"; !rm; echo \"it's\"",
            "!(ls)",
            "sudo!!",
        ] {
            assert!(look(line).recalls, "{line}");
        }
        for line in [
            "ls",
            "! grep -q x y",
            "test a != b",
            "[ ! -f x ]",
            "echo 'wow!!'",
            "echo \\!x",
            "echo a!",
            "echo a^b",
            "kill $!",
            "awk '!seen[$0]++' f",
        ] {
            assert!(!look(line).recalls, "{line}");
        }
        assert!(recalls_in_data("#!/bin/sh\n"));
        assert!(recalls_in_data("it's '!x'"));
        assert!(!recalls_in_data("a != b, wow!\n! x\n"));
    }

    /// The production change this fails for: a bracket or a comment that one
    /// shell acts on being passed over because another one does not.
    #[test]
    fn brackets_and_comments_shells_do_not_agree_on_are_found() {
        for line in [
            "ls *(e:reboot:)",
            "cat =(ls)",
            "ls ${(e)x}",
            "echo ${x@P}",
            "f(ls)",
        ] {
            assert!(look(line).odd_bracket, "{line}");
        }
        for line in [
            "(ls)",
            "a=(1 2)",
            "echo $((1 + 2))",
            "echo '*(x)'",
            "cat <(ls)",
            "((1))",
        ] {
            assert!(!look(line).odd_bracket, "{line}");
        }
        assert!(look("ls # ; reboot").live_comment);
        assert!(look("ls # $(x)").live_comment);
        let plain = look("ls # list it");
        assert!(plain.comment && !plain.live_comment);
        for line in ["ls a#b", "echo '# x'", "echo \"# x\"", "ls"] {
            assert!(!look(line).comment, "{line}");
        }
        assert!(!look("ls # x\nls").is_unread());
        assert!(look("ls # x\nls *(x)").is_unread());
    }

    /// The production change this fails for: a word that is filled in first
    /// and read as a command afterwards being taken as it stands.
    #[test]
    fn a_word_the_shell_fills_in_is_known() {
        for raw in [
            "$x",
            "\"$x\"",
            "\"a $x\"",
            "`ls`",
            "\"$(ls)\"",
            "'a'$x",
            "${x}",
            "$1",
        ] {
            assert!(is_filled_in(raw), "{raw}");
        }
        for raw in [
            "'$x'", "\\$x", "a", "\"a\"", "$'a $x'", "$", "\"5$\"", "'`ls`'",
        ] {
            assert!(!is_filled_in(raw), "{raw}");
        }
    }
}
