//! Braces and wildcards: what a word can stand for.

use super::*;

/// The most words the braces of one word are written out to. One with more
/// is looked at in its pieces and asked about ([`word_named`]).
const MAX_BRACE_WORDS: usize = Limit::BraceWords.bound();

/// A word as a shell writes out its braces with commas (`a{b,c}d` gives
/// `abd` and `acd`), nested ones too. A word without such braces comes back
/// alone; `None` for one that would give more than [`MAX_BRACE_WORDS`].
pub(super) fn expand_braces(word: &str) -> Option<Vec<String>> {
    let mut done = Vec::new();
    let mut open = vec![word.to_owned()];
    while let Some(next) = open.pop() {
        match first_braces(&next) {
            Some((before, choices, after)) => {
                // The last first, so that they come off in their order.
                for choice in choices.into_iter().rev() {
                    open.push(format!("{before}{choice}{after}"));
                }
            }
            None => done.push(next),
        }
        if open.len() + done.len() > MAX_BRACE_WORDS {
            return None;
        }
    }
    Some(done)
}

/// The first braces of a word that hold a comma at their own depth: what
/// stands before them, their choices, and what stands after. One pass, so
/// that a long run of `{` costs no more than its length.
fn first_braces(word: &str) -> Option<(&str, Vec<&str>, &str)> {
    // The braces that are open, each with its commas, and the closed ones
    // with a comma that begin first.
    let mut opened: Vec<(usize, Vec<usize>)> = Vec::new();
    let mut first: Option<(usize, Vec<usize>, usize)> = None;
    for (at, byte) in word.bytes().enumerate() {
        match byte {
            b'{' => opened.push((at, Vec::new())),
            b',' => {
                if let Some((_, cuts)) = opened.last_mut() {
                    cuts.push(at);
                }
            }
            b'}' => {
                if let Some((open, cuts)) = opened.pop() {
                    if !cuts.is_empty() && first.as_ref().is_none_or(|(known, _, _)| open < *known)
                    {
                        first = Some((open, cuts, at));
                    }
                }
            }
            _ => {}
        }
        if opened.is_empty() && first.is_some() {
            break;
        }
    }
    let (open, cuts, close) = first?;
    let mut choices = Vec::with_capacity(cuts.len() + 1);
    let mut begin = open + 1;
    for cut in cuts {
        choices.push(&word[begin..cut]);
        begin = cut + 1;
    }
    choices.push(&word[begin..close]);
    Some((&word[..open], choices, &word[close + 1..]))
}

/// One piece of a glob.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Piece {
    /// This character.
    Plain(char),
    /// Any one character: `?`.
    One,
    /// A class `[…]`, with the characters it lists, one bit for each of
    /// ASCII; none for an inverted one (`[!x]`). It is read generously: it
    /// can stand for any character, but it names only those it lists.
    Class(u128),
    /// Any run of characters: `*`.
    Many,
}

impl Piece {
    /// Whether this piece names the wanted character: itself, or in a class
    /// that lists it. `None` if it cannot stand for that one character.
    pub(super) fn names(self, wanted: char) -> Option<bool> {
        match self {
            Piece::Plain(own) => (own == wanted).then_some(true),
            Piece::One => Some(false),
            Piece::Class(listed) => Some(listed & bit(wanted) != 0),
            Piece::Many => None,
        }
    }
}

/// The bit of a character in [`Piece::Class`]; none beyond ASCII.
fn bit(character: char) -> u128 {
    if character.is_ascii() {
        1 << u32::from(character)
    } else {
        0
    }
}

/// A name with `*`, `?` or `[…]` in it, as a shell matches it against the
/// names of files. Every reading of it takes one pass over its pieces, so
/// that no pattern costs more than its length. The scripts of the checking
/// hook on a host read globs the same way (`remote_hooks`, `gp`, `nm`,
/// `bg`).
pub(super) struct Glob(pub(super) Vec<Piece>);

impl Glob {
    /// The glob of a name, if the name holds one of `*`, `?` and `[`.
    pub(super) fn of(name: &str) -> Option<Self> {
        if !name.contains(['*', '?', '[']) {
            return None;
        }
        let characters: Vec<char> = name.chars().collect();
        let closes = next_closing(&characters);
        let mut pieces = Vec::new();
        let mut wild = false;
        // Once a `[` has no end, no later one has, but for one that begins a
        // symbol (`[:a:]`, a class by itself): the end was looked for in all
        // that follows.
        let mut endless = false;
        let mut at = 0;
        while let Some(&character) = characters.get(at) {
            if character == '[' && (!endless || symbol(&characters, &closes, at).is_some()) {
                if let Some((listed, next)) = class(&characters, &closes, at + 1) {
                    wild = true;
                    pieces.push(Piece::Class(listed));
                    at = next;
                    continue;
                }
                endless = true;
            }
            at += 1;
            match character {
                '*' => {
                    wild = true;
                    if pieces.last() != Some(&Piece::Many) {
                        pieces.push(Piece::Many);
                    }
                }
                '?' => {
                    wild = true;
                    pieces.push(Piece::One);
                }
                other => pieces.push(Piece::Plain(other)),
            }
        }
        wild.then_some(Self(pieces))
    }

    /// How many plain characters it has.
    pub(super) fn plain(&self) -> usize {
        self.0
            .iter()
            .filter(|piece| matches!(piece, Piece::Plain(_)))
            .count()
    }

    /// How many characters of this name it names itself ([`Piece::names`]),
    /// at most, where it can stand for exactly this name: `.??h` names two
    /// of `.ssh`, `.[s][s][h]` all four, `.*` and `.???` only the dot.
    /// `None` if it cannot stand for it.
    pub(super) fn names_of(&self, name: &str) -> Option<usize> {
        self.fit(name).0
    }

    /// The same for a name that begins so, wherever its `*` stand
    /// (`*rs-dev` names three of `mimir-rs-`).
    pub(super) fn names_of_start(&self, start: &str) -> Option<usize> {
        self.fit(start).1
    }

    /// [`Self::names_of`] and [`Self::names_of_start`].
    fn fit(&self, name: &str) -> (Option<usize>, Option<usize>) {
        let name: Vec<char> = name.chars().collect();
        // For each place in the name where the pieces so far can end: how
        // many characters they name at most.
        let mut reached: Vec<Option<usize>> = vec![None; name.len() + 1];
        reached[0] = Some(0);
        let mut start = None;
        for piece in &self.0 {
            if *piece == Piece::Many {
                for at in 1..reached.len() {
                    reached[at] = reached[at].max(reached[at - 1]);
                }
            } else {
                for at in (1..reached.len()).rev() {
                    reached[at] = reached[at - 1].and_then(|before| {
                        piece
                            .names(name[at - 1])
                            .map(|named| before + usize::from(named))
                    });
                }
                reached[0] = None;
            }
            start = start.max(reached[name.len()]);
        }
        (reached[name.len()], start)
    }

    /// How many characters it names of the beginning of a name that begins
    /// so ([`begins`]).
    pub(super) fn begins_like(&self, start: &str) -> Option<usize> {
        begins(self.0.iter().copied(), start.chars())
    }

    /// The same for the end of a name that ends so.
    pub(super) fn ends_like(&self, end: &str) -> Option<usize> {
        begins(self.0.iter().rev().copied(), end.chars().rev())
    }
}

/// For each place in these characters, where the next `]` stands, there or
/// later.
fn next_closing(characters: &[char]) -> Vec<Option<usize>> {
    let mut closes = vec![None; characters.len()];
    let mut next = None;
    for (at, character) in characters.iter().enumerate().rev() {
        if *character == ']' {
            next = Some(at);
        }
        closes[at] = next;
    }
    closes
}

/// Reads the class whose members begin at `from`, behind its `[`, as a
/// shell does: after an optional `!` or `^`, a `]` is a member, not the end
/// (`[]s]`, `[!]x]`), and a symbol inside ([`symbol`]) is one member.
/// Returns what it lists ([`Piece::Class`]) and where what follows its `]`
/// begins; `None` without an end (the `[` is a plain one then).
fn class(characters: &[char], closes: &[Option<usize>], from: usize) -> Option<(u128, usize)> {
    let inverted = matches!(characters.get(from), Some('!' | '^'));
    let first = from + usize::from(inverted);
    let mut at = first;
    let mut listed = 0;
    loop {
        if *characters.get(at)? == ']' && at > first {
            return Some((if inverted { 0 } else { listed }, at + 1));
        }
        let (own, low, next) = member(characters, closes, at);
        listed |= own;
        at = next;
        // A range `a-z`; a `-` in front of the end is a member.
        let is_range = characters.get(at) == Some(&'-')
            && characters.get(at + 1).is_some_and(|after| *after != ']');
        if let (Some(low), true) = (low, is_range) {
            if let (_, Some(high), next) = member(characters, closes, at + 1) {
                listed |= (0..128_u8)
                    .map(char::from)
                    .filter(|one| (low..=high).contains(one))
                    .fold(0, |bits, one| bits | bit(one));
                at = next;
            }
        }
    }
}

/// One member of a class at this place: what it lists, the one character it
/// is (which can begin or end a range), and where the next member begins.
fn member(characters: &[char], closes: &[Option<usize>], at: usize) -> (u128, Option<char>, usize) {
    match symbol(characters, closes, at) {
        Some((':', kind, next)) => (kind_of_characters(kind), None, next),
        Some((_, [only], next)) => (bit(*only), Some(*only), next),
        Some((_, _, next)) => (0, None, next),
        None => (bit(characters[at]), Some(characters[at]), at + 1),
    }
}

/// A character class `[:alpha:]`, an equivalence class `[=a=]` or a
/// collating symbol `[.a.]` that begins at this place: its kind, what
/// stands inside, and where what follows it begins. It ends at its own
/// `:]`, `=]` or `.]` before any other `]`.
fn symbol<'a>(
    characters: &'a [char],
    closes: &[Option<usize>],
    at: usize,
) -> Option<(char, &'a [char], usize)> {
    if characters.get(at) != Some(&'[') {
        return None;
    }
    let kind = *characters.get(at + 1)?;
    if !matches!(kind, ':' | '=' | '.') {
        return None;
    }
    let close = (*closes.get(at + 2)?)?;
    (close > at + 2 && characters[close - 1] == kind)
        .then(|| (kind, &characters[at + 2..close - 1], close + 1))
}

/// The characters of ASCII a character class (`alpha` of `[:alpha:]`)
/// lists; none for one no shell knows.
fn kind_of_characters(kind: &[char]) -> u128 {
    let kind: String = kind.iter().collect();
    let is_in = |byte: u8| match kind.as_str() {
        "alpha" => byte.is_ascii_alphabetic(),
        "lower" => byte.is_ascii_lowercase(),
        "upper" => byte.is_ascii_uppercase(),
        "digit" => byte.is_ascii_digit(),
        "xdigit" => byte.is_ascii_hexdigit(),
        "alnum" => byte.is_ascii_alphanumeric(),
        "word" => byte.is_ascii_alphanumeric() || byte == b'_',
        "punct" => byte.is_ascii_punctuation(),
        "graph" | "print" | "ascii" => byte.is_ascii_graphic(),
        _ => false,
    };
    (0..128_u8)
        .filter(|byte| is_in(*byte))
        .fold(0, |bits, byte| bits | bit(char::from(byte)))
}
