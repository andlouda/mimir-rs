//! A command line is taken apart into segments and words.

use super::*;

/// What one judgment collects on its way.
#[derive(Default)]
pub(super) struct Found<'a> {
    pub(super) refused: bool,
    pub(super) dangers: Vec<Danger>,
    pub(super) too_deep: bool,
    /// A program is handed code in its arguments, runs another program
    /// for it, or does more than its name says: never simple.
    pub(super) inline_code: bool,
    /// How many commands were looked at; beyond [`MAX_STEPS`] the rest is
    /// taken for too deep.
    pub(super) steps: usize,
    /// The bar list the commands are held against ([`is_barred`]); empty for
    /// every other judgment.
    pub(super) bar: &'a [Vec<String>],
    pub(super) barred: bool,
    /// The command that is being looked at comes from the reading that
    /// drops every quote ([`flatten`]): its first word may be a word of
    /// prose (finding J17 of the review of 24 December 2026).
    pub(super) flat: bool,
}

impl Found<'_> {
    /// Takes what a reading of names came to: refused, or a question.
    pub(super) fn take(&mut self, named: Named) {
        match named {
            Named::Nothing => {}
            Named::Untold => self.dangers.push(Danger::Pattern(Pattern::ManyBraces)),
            Named::PossiblyOwn => self.dangers.push(Danger::Pattern(Pattern::OwnDirectory)),
            Named::Possibly => self.dangers.push(Danger::Pattern(Pattern::HiddenGlob)),
            Named::Protected => self.refused = true,
        }
    }
}

/// A simple command as it was cut out of a line.
#[derive(Debug, Default, Clone)]
pub(super) struct Segment {
    pub(super) words: Vec<String>,
    /// What stands after `>` or `<`.
    pub(super) targets: Vec<String>,
    /// Those of [`Self::targets`] that stand after `>` (also `>>`, `<>`,
    /// `>|`, `>&`): what the command writes. Only [`lex`] fills it.
    pub(super) outputs: Vec<String>,
    /// The redirection that is being read began with `>`.
    writes_next: bool,
    /// It reads what a pipe hands it.
    pub(super) piped: bool,
    /// Its program holds a variable or a glob: what runs cannot be told.
    pub(super) loose_program: bool,
    /// It comes from the second reading ([`flatten`]), which drops every
    /// quote: where a command begins and what it only reads cannot be told
    /// from it.
    pub(super) flat: bool,
}

/// What the shell-like reading gives.
#[derive(Debug, Default)]
pub(super) struct Lexed {
    pub(super) segments: Vec<Segment>,
    pub(super) compound: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Quote {
    None,
    Single,
    Double,
}

/// Reads a line the way a shell splits it into words and commands. Every
/// operator, substitution, line break and open quote makes it compound.
pub(super) fn lex(text: &str) -> Lexed {
    let mut lexed = Lexed::default();
    let mut segment = Segment::default();
    let mut word = String::new();
    let mut has_word = false;
    let mut loose = false;
    let mut to_target = false;
    let mut quote = Quote::None;
    let mut chars = text.chars().peekable();

    // Ends the word that is being read.
    let end_word = |segment: &mut Segment,
                    word: &mut String,
                    has_word: &mut bool,
                    loose: &mut bool,
                    to_target: &mut bool| {
        if *has_word {
            if *to_target {
                if segment.writes_next {
                    segment.outputs.push(word.clone());
                }
                segment.targets.push(std::mem::take(word));
                *to_target = false;
            } else {
                if segment.words.is_empty() && *loose {
                    segment.loose_program = true;
                }
                segment.words.push(std::mem::take(word));
            }
        }
        word.clear();
        *has_word = false;
        *loose = false;
    };

    while let Some(character) = chars.next() {
        match quote {
            Quote::Single => {
                if character == '\'' {
                    quote = Quote::None;
                } else {
                    word.push(character);
                }
            }
            Quote::Double => match character {
                '"' => quote = Quote::None,
                '\\' => match chars.peek() {
                    Some(&next @ ('$' | '`' | '"' | '\\')) => {
                        // A shell may read a backslash another way than
                        // this does (fish decodes `\x72`).
                        lexed.compound = true;
                        word.push(next);
                        chars.next();
                    }
                    Some('\n') => {
                        lexed.compound = true;
                        chars.next();
                    }
                    _ => {
                        lexed.compound = true;
                        word.push('\\');
                    }
                },
                '`' => lexed.compound = true,
                '$' => {
                    // What it stands for is not on the line.
                    lexed.compound = true;
                    loose = true;
                    word.push('$');
                }
                other => {
                    if other.is_control() && other != '\t' {
                        lexed.compound = true;
                    }
                    word.push(other);
                }
            },
            Quote::None => match character {
                ' ' | '\t' => {
                    end_word(
                        &mut segment,
                        &mut word,
                        &mut has_word,
                        &mut loose,
                        &mut to_target,
                    );
                }
                '\\' => {
                    // Shells do not agree on what a backslash makes of the
                    // next characters: never simple.
                    lexed.compound = true;
                    match chars.next() {
                        Some('\n') | None => {}
                        Some(next) => {
                            word.push(next);
                            has_word = true;
                        }
                    }
                }
                '\'' => {
                    quote = Quote::Single;
                    has_word = true;
                }
                '"' => {
                    quote = Quote::Double;
                    has_word = true;
                }
                '$' => {
                    // A variable or a substitution: what runs is not on
                    // the line.
                    lexed.compound = true;
                    loose = true;
                    word.push('$');
                    has_word = true;
                }
                '{' | '}' => {
                    // Braces are written out into words of their own.
                    lexed.compound = true;
                    word.push(character);
                    has_word = true;
                }
                '=' if !has_word => {
                    // zsh reads `=name` as the path of the program `name`.
                    lexed.compound = true;
                    word.push(character);
                    has_word = true;
                }
                '*' | '?' | '[' => {
                    loose = true;
                    word.push(character);
                    has_word = true;
                }
                '!' | '`' => {
                    // History expansion and command substitution.
                    lexed.compound = true;
                    word.push(character);
                    has_word = true;
                }
                '^' if segment.words.is_empty() && !has_word => {
                    // Quick substitution of the last command.
                    lexed.compound = true;
                    word.push(character);
                    has_word = true;
                }
                '>' | '<' => {
                    lexed.compound = true;
                    // The number of a descriptor (`2>`), or a name for one
                    // (`{fd}>`), belongs to the redirection: it is no word
                    // of the command, and never its program (finding L1 of
                    // the third review of the judge, 24 December 2026).
                    if has_word && program::is_descriptor(&word) {
                        word.clear();
                        has_word = false;
                        loose = false;
                    }
                    end_word(
                        &mut segment,
                        &mut word,
                        &mut has_word,
                        &mut loose,
                        &mut to_target,
                    );
                    to_target = true;
                    // `<` reads; `>`, and `<>` with it, writes. `>|` and
                    // `>&` are one operator: what follows is still the
                    // target, not the program of a new command (finding K3
                    // of the review of the second pass, 24 December 2026).
                    segment.writes_next = character == '>';
                    // `<&` is one as well (`<&3`).
                    if (character == '>' && matches!(chars.peek(), Some('|' | '&')))
                        || (character == '<' && chars.peek() == Some(&'&'))
                    {
                        chars.next();
                    }
                }
                ';' | '&' | '|' | '(' | ')' | '\n' | '\r' => {
                    lexed.compound = true;
                    end_word(
                        &mut segment,
                        &mut word,
                        &mut has_word,
                        &mut loose,
                        &mut to_target,
                    );
                    to_target = false;
                    let piped = character == '|' && chars.peek() != Some(&'|');
                    if character == '|' && chars.peek() == Some(&'|') {
                        chars.next();
                    }
                    // A pipe into a subshell is a pipe into its first
                    // command (`curl x | (sh)`; finding L10 of the third
                    // review of the judge, 24 December 2026).
                    let into_group = character == '(' && segment.piped;
                    if !segment.words.is_empty() || !segment.targets.is_empty() {
                        lexed.segments.push(std::mem::take(&mut segment));
                        segment.piped = piped;
                    } else {
                        segment.piped = piped || into_group;
                    }
                }
                other => {
                    if other.is_control() {
                        lexed.compound = true;
                    }
                    word.push(other);
                    has_word = true;
                }
            },
        }
    }
    if quote != Quote::None {
        lexed.compound = true;
    }
    end_word(
        &mut segment,
        &mut word,
        &mut has_word,
        &mut loose,
        &mut to_target,
    );
    if !segment.words.is_empty() || !segment.targets.is_empty() {
        lexed.segments.push(segment);
    }
    lexed
}

/// The second reading: every quote and backslash dropped, every operator,
/// `$`, bracket and line break a cut. What stood inside quotes,
/// substitutions and backticks becomes commands of their own.
pub(super) fn flatten(text: &str) -> Vec<Segment> {
    let mut segments = Vec::new();
    let mut segment = Segment::default();
    let mut word = String::new();
    let mut to_target = false;
    let push_word = |segment: &mut Segment, word: &mut String, to_target: &mut bool| {
        if !word.is_empty() {
            if *to_target {
                segment.targets.push(std::mem::take(word));
                *to_target = false;
            } else {
                segment.words.push(std::mem::take(word));
            }
        }
    };
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '\'' | '"' | '\\' => {}
            '>' | '<' => {
                // As in `lex`: a descriptor in front belongs to the
                // redirection, and `>&`, `>|` and `<&` are one operator.
                if program::is_descriptor(&word) {
                    word.clear();
                }
                push_word(&mut segment, &mut word, &mut to_target);
                to_target = true;
                if (character == '>' && matches!(chars.peek(), Some('|' | '&')))
                    || (character == '<' && chars.peek() == Some(&'&'))
                {
                    chars.next();
                }
            }
            ';' | '&' | '|' | '(' | ')' | '`' | '$' | '{' | '}' | '!' | '\n' | '\r' => {
                push_word(&mut segment, &mut word, &mut to_target);
                to_target = false;
                let piped = character == '|' && chars.peek() != Some(&'|');
                if character == '|' && chars.peek() == Some(&'|') {
                    chars.next();
                }
                // As in `lex`: a pipe into a subshell or a group.
                let into_group = matches!(character, '(' | '{') && segment.piped;
                if !segment.words.is_empty() || !segment.targets.is_empty() {
                    segments.push(std::mem::take(&mut segment));
                    segment.piped = piped;
                } else {
                    segment.piped = piped || into_group;
                }
            }
            other if other.is_whitespace() => {
                push_word(&mut segment, &mut word, &mut to_target);
            }
            other => word.push(other),
        }
    }
    push_word(&mut segment, &mut word, &mut to_target);
    if !segment.words.is_empty() || !segment.targets.is_empty() {
        segments.push(segment);
    }
    for segment in &mut segments {
        segment.flat = true;
    }
    segments
}
