//! Small questions about the shape of a word.

use super::*;

/// How many characters pieces, read from one end, name of a name that has
/// these characters at that end; `None` if they cannot stand for one. A `*`
/// stands for the rest of them only after [`PLAIN_OF_KEY`] have been named:
/// `id_*` begins like `id_rsa`, `*.rs` does not begin like anything in
/// particular.
pub(super) fn begins(
    pieces: impl Iterator<Item = Piece>,
    mut start: impl Iterator<Item = char>,
) -> Option<usize> {
    let mut named = 0;
    for piece in pieces {
        let Some(wanted) = start.next() else {
            return Some(named);
        };
        if piece == Piece::Many {
            return (named >= PLAIN_OF_KEY).then_some(named);
        }
        named += usize::from(piece.names(wanted)?);
    }
    start.next().is_none().then_some(named)
}

/// Whether a word is `/`, `~` or the home, in one of their forms.
pub(super) fn is_root_or_home(word: &str) -> bool {
    matches!(
        word,
        "/" | "/*" | "/." | "//" | "~" | "~/" | "~/*" | "~/." | "$HOME" | "$HOME/" | "$HOME/*"
    ) || word == "${HOME}"
        || word == "${HOME}/"
}

/// Whether a path is a disk device (not `/dev/null` and its like).
pub(super) fn is_disk_device(path: &str) -> bool {
    let Some(name) = path.strip_prefix("/dev/") else {
        return false;
    };
    [
        "sd", "hd", "vd", "xvd", "nvme", "mmcblk", "md", "dm-", "loop", "disk/", "mapper/",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

/// Whether a function calls itself twice, once in the background: the
/// fork bomb in its usual forms (`:(){ :|:& };:`).
pub(super) fn has_fork_bomb(text: &str) -> bool {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let mut rest = compact.as_str();
    while let Some(at) = rest.find("(){") {
        let name: String = rest[..at]
            .chars()
            .rev()
            .take_while(|c| !matches!(c, ';' | '&' | '|' | '(' | ')' | '{' | '}'))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let body = &rest[at + 3..];
        let body = body.split('}').next().unwrap_or("");
        if !name.is_empty() && body.contains(&format!("{name}|{name}")) && body.contains('&') {
            return true;
        }
        rest = &rest[at + 3..];
    }
    false
}

/// Whether a word gives a variable its value (`NAME=value`, `NAME+=value`,
/// `name[0]=value`).
pub(super) fn is_assignment(word: &str) -> bool {
    program::is_assignment(word)
}

/// The name of a program without its directory.
pub(super) fn base_name(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

pub(super) fn is_short_cluster(word: &str) -> bool {
    word.len() > 1 && word.starts_with('-') && !word.starts_with("--")
}

/// Whether a word looks like a subcommand: lower-case letters, digits and
/// `-`, `_`, beginning with a letter.
pub(super) fn is_subcommand(word: &str) -> bool {
    word.chars()
        .next()
        .is_some_and(|first| first.is_ascii_lowercase())
        && word
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// Whether a word can stand in a rule as it is: printable ASCII without a
/// blank and without anything a shell gives a meaning to.
pub(super) fn is_plain_word(word: &str) -> bool {
    (1..=MAX_RULE_WORD).contains(&word.len())
        && word.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '-' | '_' | '.' | '/' | ':' | '@' | '%' | '+' | ',' | '=')
        })
}
