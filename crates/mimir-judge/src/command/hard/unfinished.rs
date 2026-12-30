//! A line that is not at its end: the shell waits for more, and what comes
//! next belongs to it. Judged alone, neither half says what runs, so in auto
//! mode the first half is asked about.

use super::super::flatten;

/// Whether a command line leaves something open: a quote, a backslash at its
/// end, a bracket, an operator with nothing behind it, a here-document, or a
/// word that opens a block without the one that closes it. Read generously:
/// `echo do` counts as open.
pub(super) fn is_unfinished(text: &str) -> bool {
    leaves_a_quote_or_bracket(text)
        || ends_in_an_operator(text)
        || text.replace("<<<", "").contains("<<")
        || leaves_a_block(text)
}

pub(super) fn leaves_a_quote_or_bracket(text: &str) -> bool {
    let mut quote: Option<char> = None;
    let mut open = 0_i64;
    let mut chars = text.chars();
    while let Some(character) = chars.next() {
        match (quote, character) {
            (Some('\''), '\'') => quote = None,
            (Some('\''), _) => {}
            (_, '\\') => {
                // Nothing behind it, or the end of the line.
                if chars.next().is_none_or(|next| next == '\n') {
                    return true;
                }
            }
            (Some(open_quote), _) if character == open_quote => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"' | '`') => quote = Some(character),
            (None, '(') => open += 1,
            (None, ')') => open -= 1,
            _ => {}
        }
    }
    quote.is_some() || open > 0
}

fn ends_in_an_operator(text: &str) -> bool {
    let end = text.trim_end();
    end.ends_with('|') || end.ends_with("&&")
}

/// The words that open a block of a shell, each with the one that closes it.
const BLOCKS: [(&[&str], &str); 4] = [
    (&["if"], "fi"),
    (&["do"], "done"),
    (&["case"], "esac"),
    (&["for", "while", "until", "select"], "do"),
];

fn leaves_a_block(text: &str) -> bool {
    let segments = flatten(text);
    // Only where a command begins; what is said to `echo` is no word of the
    // shell, and a word behind another keyword begins one too.
    let count = |wanted: &[&str]| {
        segments
            .iter()
            .filter(|segment| {
                segment
                    .words
                    .iter()
                    .take(2)
                    .any(|word| wanted.contains(&word.as_str()))
            })
            .count()
    };
    let braces = text.split_whitespace().filter(|word| *word == "{").count();
    let closed = text
        .split(|character: char| character.is_whitespace() || character == ';')
        .filter(|word| *word == "}")
        .count();
    braces > closed
        || BLOCKS
            .iter()
            .any(|(opens, closes)| count(opens) > count(&[closes]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The production change this fails for: a line that waits for more
    /// being taken for a whole one.
    #[test]
    fn a_line_that_waits_for_more_is_unfinished() {
        for open in [
            "echo 'a",
            "echo \"a",
            "cp -r \\",
            "ls |",
            "ls &&",
            "ls ||",
            "cat <<EOF",
            "(cd x; ls",
            "echo $(ls",
            "if true; then ls",
            "for x in a b",
            "for x in a b; do ls",
            "case x in",
            "f() { ls",
        ] {
            assert!(is_unfinished(open), "{open}");
        }
        for whole in [
            "ls",
            "echo 'a b' \"c\"",
            "echo it\\'s",
            "make && make test",
            "cat <<<word",
            "for f in *.rs; do wc -l \"$f\"; done",
            "if test -f x; then ls; fi",
            "echo $(ls)",
            "sleep 5 &",
        ] {
            assert!(!is_unfinished(whole), "{whole}");
        }
    }
}
