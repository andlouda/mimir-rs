//! A here-document that is nothing but the text of a file (`cat > notes.md
//! <<'EOF'`; `docs/SPEC.md`, "Automodus eines Panes", "Here-Dokumente").
//!
//! Its body is data: `cat` and `tee` write it down and run none of it. So it
//! is taken out before the line is judged, and what is left is judged like
//! any other line. That holds only where all of this is so, and every other
//! here-document leaves the line unfinished, which asks:
//!
//! - the command it belongs to is `cat` or `tee` itself, not in brackets,
//!   not in a pipe on either side;
//! - every file it writes lies below the floor or below one of the two
//!   directories everybody writes into (that such a file runs later is
//!   asked about where every writing is, `writes`);
//! - the shell fills nothing in: the word that ends it is in quotes, or
//!   there is no `$`, no backtick and no backslash in the body;
//! - the end is there, and one line opens no second one.
//!
//! What names SSH files or Mimir's directories is refused before this is
//! asked, in a body as anywhere.

use super::super::program::{read, CommandWord, End};
use super::super::{lex, recalled};
use super::ground::{is_scratch, targets, Target};
use super::steps::climbs;
use super::unfinished::leaves_a_quote_or_bracket;
use super::writes::Sorted;

/// A line without the bodies of its here-documents.
pub(super) struct Taken {
    pub(super) line: String,
    pub(super) bodies: Vec<String>,
}

/// The first line of a here-document.
struct Opening<'a> {
    /// What stands in front of it, and the whole line without it.
    before: &'a str,
    line: String,
    /// The word that ends it.
    end: &'a str,
    quoted: bool,
}

impl<'a> Opening<'a> {
    /// `None` where it is not one of the plain form.
    fn of(line: &'a str) -> Option<Self> {
        let (before, behind) = line.split_once("<<")?;
        if behind.starts_with(['<', '-']) || behind.contains("<<") {
            return None;
        }
        // A digit in front would be the number of a descriptor.
        if !before.ends_with([' ', '\t']) || leaves_a_quote_or_bracket(before) {
            return None;
        }
        let behind = behind.trim_start_matches([' ', '\t']);
        let quote = behind
            .chars()
            .next()
            .filter(|first| matches!(first, '\'' | '"'));
        let (end, rest) = match quote {
            Some(quote) => behind[1..].split_once(quote)?,
            None => {
                let length = behind
                    .find(|one: char| !(one.is_ascii_alphanumeric() || one == '_'))
                    .unwrap_or(behind.len());
                behind.split_at(length)
            }
        };
        let is_a_word = !end.is_empty()
            && end
                .chars()
                .all(|one| one.is_ascii_alphanumeric() || matches!(one, '_' | '-' | '.'));
        let is_its_end = rest.is_empty() || rest.starts_with([' ', '\t', ';', '&', '|', '>']);
        if !is_a_word || !is_its_end || rest.ends_with('\\') {
            return None;
        }
        Some(Self {
            before,
            line: format!("{before} {rest}"),
            end,
            quoted: quote.is_some(),
        })
    }

    /// Whether the command it belongs to writes files, all of them where a
    /// file may be written without a question, and does nothing else.
    fn is_of_a_writer(&self, floor: Option<&str>, homes: &[&str]) -> bool {
        if recalled::look(&self.line).comment {
            return false;
        }
        let ends_a_command = self
            .before
            .trim_end()
            .ends_with([';', '&', '|', '(', ')', '{', '}']);
        let Some(at) = read(self.before).0.len().checked_sub(1) else {
            return false;
        };
        let (commands, _) = read(&self.line);
        let Some(owner) = commands.get(at).filter(|_| !ends_a_command) else {
            return false;
        };
        if owner.depth > 0 || owner.piped || owner.end == End::Pipe {
            return false;
        }
        let is_free = |word: &str| {
            !climbs(word)
                && targets(word, floor, homes)
                    .iter()
                    .all(|target| match target {
                        Target::Below(_) => true,
                        Target::Elsewhere(path) => is_scratch(path),
                        _ => false,
                    })
        };
        let words: Vec<&str> = owner.words.iter().map(CommandWord::text).collect();
        match words.split_first() {
            // With a file to read it is no writer of this body.
            Some((&"cat", [])) => {
                let segments = lex(&self.line).segments;
                let mut cats = segments
                    .iter()
                    .filter(|segment| segment.words == ["cat"])
                    .peekable();
                cats.peek().is_some()
                    && cats.all(|cat| {
                        !cat.outputs.is_empty() && cat.outputs.iter().all(|file| is_free(file))
                    })
            }
            Some((&"tee", arguments)) => {
                let sorted = Sorted::of(arguments, "", &[]);
                sorted.values.is_empty()
                    && sorted
                        .flags
                        .iter()
                        .all(|flag| matches!(*flag, "a" | "--append"))
                    && !sorted.plain.is_empty()
                    && sorted.plain.iter().all(|file| is_free(file))
            }
            _ => false,
        }
    }
}

/// Takes the here-documents out of a text; `None` where there is none, or
/// one that is not of the plain form.
pub(super) fn taken_out(text: &str, floor: Option<&str>, homes: &[&str]) -> Option<Taken> {
    if !text.contains("<<") || text.contains('\r') {
        return None;
    }
    let mut kept: Vec<String> = Vec::new();
    let mut bodies = Vec::new();
    let mut lines = text.split('\n');
    while let Some(line) = lines.next() {
        if !line.contains("<<") {
            kept.push(line.to_owned());
            continue;
        }
        // Inside a quote of an earlier line it would be no here-document.
        if leaves_a_quote_or_bracket(&kept.join("\n")) {
            return None;
        }
        let opening = Opening::of(line)?;
        if !opening.is_of_a_writer(floor, homes) {
            return None;
        }
        let mut body = String::new();
        loop {
            // Without its end the shell waits for more.
            let next = lines.next()?;
            if next == opening.end {
                break;
            }
            body.push_str(next);
            body.push('\n');
        }
        if !opening.quoted && body.contains(['$', '`', '\\']) {
            return None;
        }
        kept.push(opening.line);
        bodies.push(body);
    }
    (!bodies.is_empty()).then(|| Taken {
        line: kept.join("\n"),
        bodies,
    })
}
