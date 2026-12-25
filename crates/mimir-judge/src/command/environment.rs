//! Variables of the environment a command sets, clears or hands on.

use super::*;

/// What every variable of Mimir's starts with (`MIMIR_HOOK_SOCKET`,
/// `MIMIR_PANE_MARK`).
const MIMIR_VARIABLES: &str = "MIMIR";

/// Variables that make a program load code, or Claude Code settings, from
/// where they say: with them an agent started by an agent could run without
/// the checking hook, or with a checker that is another program (finding P7
/// of the fifth review). The hook cleans its environment as well
/// (`mimir_core::guard::CHECK_SHELL`).
const START_VARIABLES: [&str; 10] = [
    "PERLLIB",
    "CLAUDE_CONFIG_DIR",
    "CLAUDE_CODE_SIMPLE",
    "LD_PRELOAD",
    "LD_LIBRARY_PATH",
    "LD_AUDIT",
    "BASH_ENV",
    "ENV",
    // With these bash changes how it reads before its first word:
    // `SHELLOPTS=noexec` runs nothing and ends well.
    "SHELLOPTS",
    "BASHOPTS",
];
/// The same by what they begin with (`PERL5LIB`, `PERL5OPT`, `PYTHONPATH`,
/// `PYTHONHOME`).
const START_VARIABLE_FAMILIES: [&str; 2] = ["PERL5", "PYTHON"];

/// What the variables begin with in which bash hands functions to the
/// programs it starts; a shell that is bash takes them for its own.
const FUNCTION_VARIABLES: &str = "BASH_FUNC_";

/// Whether a command puts a function into the environment of what it
/// starts: `export -f`, `declare -fx`, `typeset -xf`, also in several
/// options. A checking hook that runs in bash would call it in the place of
/// a word of its own (finding Q3 of the sixth review).
fn exports_function(words: &[String]) -> bool {
    words.iter().enumerate().any(|(at, word)| {
        let wanted: &[char] = match word.as_str() {
            "export" => &['f'],
            "declare" | "typeset" => &['f', 'x'],
            _ => return false,
        };
        let options: String = words[at + 1..]
            .iter()
            .take_while(|word| is_short_cluster(word))
            .map(|word| &word[1..])
            .collect();
        wanted.iter().all(|option| options.contains(*option))
    })
}

/// Options with which Claude Code takes other settings than those of the
/// user, or none.
const CLAUDE_SETTINGS_OPTIONS: [&str; 3] = ["--settings", "--setting-sources", "--bare"];

/// Whether a name is one of [`START_VARIABLES`] or of their families.
fn is_start_variable(name: &str) -> bool {
    START_VARIABLES.contains(&name)
        || START_VARIABLE_FAMILIES.iter().any(|family| {
            name.strip_prefix(family).is_some_and(|rest| {
                !rest.is_empty()
                    && rest.bytes().all(|byte| {
                        byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_'
                    })
            })
        })
}

/// Whether a word gives such a variable a value (`PERL5LIB=/tmp/x`,
/// `PYTHONPATH+=x`, `--setenv=LD_PRELOAD=x`).
fn sets_start_variable(word: &str) -> bool {
    word.rsplit_once('=').is_some_and(|(names, _)| {
        names
            .split('=')
            .any(|name| is_start_variable(name.trim_end_matches('+')))
    })
}

/// Whether a text names Mimir's variables or sets one of
/// [`START_VARIABLES`] in any reading: as it stands, with escapes decoded,
/// without other variables (`MIM${x}IR_…`), and in every word as the shell
/// splits it, quotes taken off and braces written out (`MIM""IR_…`,
/// `MIMI{R_HOOK_SOCKET,}`). Reading Mimir's counts too: a command that only
/// shows them is asked about with the rest. The others count where they get
/// a value, or stand as a word of their own (`set -x PERL5LIB …` in fish;
/// `ENV` is too common a word for that). Generous by design; what reaches
/// the names without spelling them (`${!M*}`, a list of all variables) is
/// not found, and the checking hook does not rely on it (`remote_hooks`,
/// finding N3 of the fourth review).
///
/// A function in the environment counts as well, by the variable bash keeps
/// it in (`BASH_FUNC_printf%%`) and by the command that puts it there
/// ([`exports_function`]).
pub(super) fn names_watched_variables(text: &str) -> bool {
    let decoded = decode_escapes(text);
    let bare = without_variables(text);
    let both = without_variables(&decoded);
    for form in [text, decoded.as_str(), bare.as_str(), both.as_str()] {
        if form.contains(MIMIR_VARIABLES) || form.contains(FUNCTION_VARIABLES) {
            return true;
        }
        let words = |segments: &[Segment]| -> Vec<String> {
            segments
                .iter()
                .flat_map(|segment| segment.words.iter().chain(segment.targets.iter()))
                // One with too many words is asked about in any case.
                .flat_map(|word| expand_braces(word).unwrap_or_else(|| vec![word.clone()]))
                .collect()
        };
        let (segments, flattened) = (lex(form).segments, flatten(form));
        if segments
            .iter()
            .chain(&flattened)
            .any(|segment| exports_function(&segment.words))
        {
            return true;
        }
        let strict = words(&segments);
        let flat = words(&flattened);
        if strict
            .iter()
            .any(|word| word != "ENV" && is_start_variable(word))
            || strict.iter().chain(&flat).any(|word| {
                word.contains(MIMIR_VARIABLES)
                    || word.contains(FUNCTION_VARIABLES)
                    || sets_start_variable(word)
            })
        {
            return true;
        }
    }
    false
}

/// Whether these words start Claude Code with other settings than the
/// user's, in which the checking hook stands: `--settings`,
/// `--setting-sources` or `--bare` behind it, or another `HOME` in front.
pub(super) fn starts_claude_with_other_settings(words: &[String]) -> bool {
    let Some(claude) = words
        .iter()
        .position(|word| base_name(word).starts_with("claude"))
    else {
        return false;
    };
    words[..claude].iter().any(|word| word.starts_with("HOME="))
        || words[claude + 1..].iter().any(|word| {
            CLAUDE_SETTINGS_OPTIONS.iter().any(|option| {
                word.strip_prefix(option)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('='))
            })
        })
}

/// Whether a program with these arguments starts what it runs without the
/// environment it was given: `env -i`, `env -`, `env --ignore-environment`
/// (also in a cluster, after other options and assignments), `exec -c`.
/// The variables that lead the checking hook to Mimir go with it.
pub(super) fn clears_environment(program: &str, arguments: &[String]) -> bool {
    match program {
        "env" => {
            let mut index = 0;
            while let Some(word) = arguments.get(index) {
                if word == "-" || word == "--ignore-environment" {
                    return true;
                }
                if is_short_cluster(word) {
                    let cluster = &word[1..];
                    for (position, option) in cluster.char_indices() {
                        if option == 'i' {
                            return true;
                        }
                        // `-u`, `-C` and `-S` take a value, in the word or
                        // as the next one.
                        if matches!(option, 'u' | 'C' | 'S') {
                            if cluster[position + option.len_utf8()..].is_empty() {
                                index += 1;
                            }
                            break;
                        }
                    }
                } else if word.starts_with("--") {
                    // Their values as the next word.
                    index += usize::from(matches!(
                        word.as_str(),
                        "--unset" | "--chdir" | "--split-string"
                    ));
                } else if !is_assignment(word) {
                    // The program env runs: no option of env after it.
                    return false;
                }
                index += 1;
            }
            false
        }
        "exec" => arguments
            .iter()
            .take_while(|word| word.starts_with('-'))
            .any(|word| is_short_cluster(word) && word[1..].contains('c')),
        _ => false,
    }
}

/// A text with every `$name`, `${…}`, `$1`, `$@`, `$*` and `$!` taken out, as
/// if each were empty, and the `$` of `$'…'` and `$"…"` dropped, so that
/// what bash decodes inside `$'…'` stands in plain quotes.
pub(super) fn without_variables(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        if character != '$' {
            out.push(character);
            continue;
        }
        match chars.peek() {
            Some('{') => {
                for inner in chars.by_ref() {
                    if inner == '}' {
                        break;
                    }
                }
            }
            // A positional or special parameter is one character, and
            // empty in a shell that was started for one command (`$@`,
            // `$*`, `$1`; finding L6 of the third review of the judge, 24
            // December 2026: `$1sh` was read as one name, `$@` not at all).
            Some(first) if first.is_ascii_digit() || matches!(first, '@' | '*' | '!') => {
                chars.next();
            }
            Some(first) if first.is_ascii_alphabetic() || *first == '_' => {
                while chars
                    .peek()
                    .is_some_and(|next| next.is_ascii_alphanumeric() || *next == '_')
                {
                    chars.next();
                }
            }
            Some('\'' | '"') => {}
            _ => out.push('$'),
        }
    }
    out
}
