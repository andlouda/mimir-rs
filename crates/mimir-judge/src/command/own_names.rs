//! Which names of a word are SSH files, keys or Mimir's own directories.

use super::*;

/// How a word names an SSH directory, a private key or a key program,
/// written out or by a pattern the shell would write out: braces are
/// expanded first (`~/.{ssh,aws}`), and a glob in the place of a name
/// counts as the name it can stand for (`~/.s*h`, `id_*`, `*.p?m`). An
/// extended glob counts as the names it can stand for (`.@(ssh|x)`,
/// `.+(s)h`), and a brace range (`{s..s}`, `{1..9}`) as `*`: it stands for
/// any run of characters it can be written out to.
pub(super) fn word_named(word: &str) -> Named {
    let globbed = extglob_as_braces(word);
    // Extended globs deeper inside each other than are written out: what
    // the rest stands for is not known.
    let unread = extglob_is_left(&globbed).then_some(Named::Untold);
    let word = ranges_as_wildcards(&globbed);
    match expand_braces(&word) {
        Some(written) => strongest(
            written
                .iter()
                .map(|written| written_named(written))
                .chain(unread),
        ),
        // Too many to write out: every piece between the braces and their
        // commas is looked at, which finds a name that stands there whole,
        // and what they make together is asked about.
        None => strongest(
            word.split(['{', '}', ','])
                .map(written_named)
                .chain([Named::Untold]),
        ),
    }
}

/// A text with each brace range of a shell (`{a..z}`, `{1..20}`,
/// `{1..20..2}`: braces with `..` and no comma or brace inside) replaced
/// by `*`. Read generously: braces with `..` that a shell would leave as
/// they are become `*` too, which can only make the judgment stricter.
pub(super) fn ranges_as_wildcards(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        match after.find(['{', '}', ',']) {
            Some(end) if after[end..].starts_with('}') && after[..end].contains("..") => {
                out.push_str(&rest[..open]);
                out.push('*');
                rest = &after[end + 1..];
            }
            _ => {
                out.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// How often extended globs inside each other are written out. Where more
/// are left ([`extglob_is_left`]), the word is asked about.
const MAX_EXTGLOB_DEPTH: usize = Limit::ExtglobDepth.bound();

/// Whether a text that [`extglob_as_braces`] gave still holds an extended
/// glob it would write out: it stopped at its bound.
pub(super) fn extglob_is_left(written: &str) -> bool {
    extglob_once(written) != written
}

/// A text with each extended glob of bash (`extglob`) and zsh (`kshglob`)
/// written as what it can stand for, innermost first: `@(a|b)` as `{a,b}`
/// (one choice as itself), `?(a|b)` as `{,a,b}`, and `*(…)`, `+(…)` and
/// `!(…)`, which stand for runs of any length or for anything but their
/// choices, as `*`.
pub(super) fn extglob_as_braces(text: &str) -> String {
    let mut current = text.to_owned();
    for _ in 0..MAX_EXTGLOB_DEPTH {
        let next = extglob_once(&current);
        if next == current {
            break;
        }
        current = next;
    }
    current
}

/// One pass of [`extglob_as_braces`]: each extended glob whose choices
/// hold no parenthesis, from the left.
fn extglob_once(text: &str) -> String {
    let characters: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < characters.len() {
        let kind = characters[index];
        // zsh groups without a character in front, glued to a word:
        // `.s(s)h`, `.(s|t)sh` (finding L5 of the third review of the
        // judge, 24 December 2026). Read as `@(…)`.
        let glued = kind == '('
            && index > 0
            && (characters[index - 1].is_ascii_alphanumeric()
                || matches!(characters[index - 1], '_' | '.' | '/' | '~' | '-'));
        if glued {
            let inside = &characters[index + 1..];
            let closing = inside
                .iter()
                .position(|c| matches!(c, '(' | ')'))
                .filter(|&close| inside[close] == ')');
            if let Some(close) = closing {
                let choices: String = inside[..close].iter().collect();
                out.push_str(&extglob_choices('@', &choices));
                index += 2 + close;
                continue;
            }
        }
        if matches!(kind, '?' | '*' | '+' | '@' | '!') && characters.get(index + 1) == Some(&'(') {
            let inside = &characters[index + 2..];
            let closing = inside
                .iter()
                .position(|c| matches!(c, '(' | ')'))
                .filter(|&close| inside[close] == ')');
            if let Some(close) = closing {
                let choices: String = inside[..close].iter().collect();
                out.push_str(&extglob_choices(kind, &choices));
                index += 3 + close;
                continue;
            }
        }
        out.push(kind);
        index += 1;
    }
    out
}

/// What one extended glob of this kind with these choices (`a|b`) is
/// written as ([`extglob_as_braces`]).
fn extglob_choices(kind: char, choices: &str) -> String {
    let each: Vec<&str> = choices.split('|').collect();
    match kind {
        '@' if each.len() < 2 => choices.to_owned(),
        '@' => format!("{{{}}}", each.join(",")),
        '?' => format!("{{,{}}}", each.join(",")),
        _ => "*".to_owned(),
    }
}

/// [`word_named`] for one word without braces.
pub(super) fn written_named(word: &str) -> Named {
    let components: Vec<&str> = word.split('/').collect();
    // Also as the path reads once `..` has taken away the part before it
    // (`~/.local/share/x/../mimir-rs`).
    let plain = reach::plain_components(word);
    if names_key_option(word)
        || names_etc_ssh(&components)
        || names_own_directory(&components)
        || names_etc_ssh(&plain)
        || names_own_directory(&plain)
        || components
            .iter()
            .flat_map(|one| names_in(one))
            .any(names_key)
    {
        return Named::Protected;
    }
    let possible = strongest(
        components
            .iter()
            .flat_map(|one| names_in(one))
            .map(ssh_directory),
    );
    if own_directory::wildcard_can_be_own(&components) || own_directory::wildcard_can_be_own(&plain)
    {
        possible.max(Named::PossiblyOwn)
    } else {
        possible
    }
}

/// Whether a path names a file the checking hook itself stands in
/// ([`Pattern::HookFiles`]): a file tool that writes there is asked about.
pub fn names_hook_file(path: &str) -> bool {
    hook_files::names_hook_file(path, None)
}

/// [`names_hook_file`] where it is known which path the program of the
/// hook runs from: that very file is one too, wherever it lies.
pub fn names_hook_file_of(path: &str, hook: Option<&str>) -> bool {
    hook_files::names_hook_file(path, hook)
}

/// A path, a command or a working directory with each of these homes
/// written as `~` ([`Place::homes`]): the form every rule knows a home by.
pub fn at_home(text: &str, homes: &[&str]) -> String {
    place::at_home(text, homes)
}

/// Whether a working directory lies in an SSH directory or in one of
/// Mimir's (in a home, or below a directory of the user's data): a call
/// from there is refused whatever it says, because every relative word of
/// it, and none at all, names what is in it.
pub fn directory_is_protected(directory: &str) -> bool {
    own_directory::directory_is_protected(directory)
}

/// What a file tool is asked about for where it reaches from a directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reached {
    /// Nothing.
    Nothing,
    /// Asked about, for this pattern.
    Asks(Pattern),
    /// It names an SSH directory or one of Mimir's: refused.
    Refused,
}

/// A path, or a pattern of paths, as it reads from the directory it is
/// relative to (the working directory of a call, or the directory a tool
/// is told to look in). A path that is not relative is read as it stands.
pub fn path_from(directory: &str, path: &str) -> Reached {
    if path.is_empty() || path.starts_with(['/', '~']) {
        return Reached::Nothing;
    }
    // Braces and extended globs written out, as for a path by itself; more
    // words than are looked at are asked about as that.
    let Some(written) = own_directory::written_out(path) else {
        return Reached::Nothing;
    };
    let mut reached = Reached::Nothing;
    for path in &written {
        match own_directory::below(directory, path) {
            own_directory::Below::Refused => return Reached::Refused,
            own_directory::Below::Asks(pattern) => reached = Reached::Asks(pattern),
            own_directory::Below::Nothing => {}
        }
    }
    reached
}

/// Whether a path is a directory of the user's data, settings, state, cache
/// or sockets itself (or `.local` in a home), a home itself, or a directory
/// above one (`/`, `/home`, those above `homes`): a tool that searches a
/// whole tree from there reads Mimir's directories, or the SSH keys, with
/// the rest.
pub fn holds_protected_files(path: &str, homes: &[&str]) -> bool {
    own_directory::is_user_directory_itself(path) || own_directory::holds_a_home(path, homes)
}

/// What cuts one part of a path into the names it holds: `--file=.ssh`,
/// `host:.ssh`, `~/.ssh:/keys` (a mount of docker), `a,b`, `user@host`. The
/// scripts of the checking hook on a host cut at the same.
const NAME_CUTS: [char; 5] = ['=', ':', ',', '~', '@'];

/// The names one part of a path holds: the part as it stands (a class of a
/// glob may hold a cut, `[[:alpha:]]`), and what stands between its cuts.
pub(super) fn names_in(component: &str) -> impl Iterator<Item = &str> {
    std::iter::once(component).chain(component.split(NAME_CUTS))
}

/// Whether the parts of a path name `/etc/ssh`, by name or by a glob.
fn names_etc_ssh(components: &[&str]) -> bool {
    components.windows(2).any(|pair| {
        (pair[0].ends_with("etc")
            || Glob::of(pair[0]).is_some_and(|glob| glob.names_of("etc").is_some()))
            && first_names(pair[1]).into_iter().any(|name| {
                name == "ssh"
                    || Glob::of(name)
                        .and_then(|glob| glob.names_of("ssh"))
                        .is_some_and(|named| named >= PLAIN_OF_SSH)
            })
    })
}

/// A part of a path behind another one: as it stands, and up to its first
/// cut (`/etc/ssh:/keys`).
pub(super) fn first_names(component: &str) -> [&str; 2] {
    let first = component.split(NAME_CUTS).next().unwrap_or(component);
    [component, first]
}

/// The directories that hold a user's data, settings, state and cache, by
/// their last name, and the variables that name them.
const USER_DIRECTORIES: [&str; 10] = [
    "share",
    "state",
    "config",
    ".config",
    "cache",
    ".cache",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "XDG_CONFIG_HOME",
    "XDG_RUNTIME_DIR",
];

/// Whether one part of a path is one of [`USER_DIRECTORIES`], also with
/// what a shell writes around a variable: `$XDG_DATA_HOME`,
/// `${XDG_DATA_HOME}`, and the end of its default in
/// `${XDG_DATA_HOME:-$HOME/.local/share}`.
///
/// A glob in the place of such a name counts as the name where it names at
/// least [`PLAIN_OF_PARENT`] of its characters (`shar?`, `.confi[g]`,
/// `.c*g`; finding J1 of the review of 24 December 2026: only the letters
/// were compared, so `~/.local/shar?/mimir-rs` named nothing). A bare `*`
/// names none: `ls */mimir-rs` in a directory of projects is not meant.
fn is_user_directory(component: &str) -> bool {
    let name = component.trim_matches(['$', '{', '}']);
    USER_DIRECTORIES.contains(&name)
        || USER_DIRECTORIES.iter().any(|known| {
            name != *known
                && named::named_of(name, known).is_some_and(|named| named >= PLAIN_OF_PARENT)
        })
}

/// How many characters of the name a glob must name itself
/// ([`Glob::names_of`]) before it is taken for one of Mimir's directories,
/// for an SSH directory, and for a key.
const PLAIN_OF_OWN: usize = 4;
/// How many characters of the name of a directory of the user's data a glob
/// must name itself to be taken for it where nothing else says what it is
/// ([`is_user_directory`]).
const PLAIN_OF_PARENT: usize = 2;
const PLAIN_OF_SSH: usize = 2;
pub(super) const PLAIN_OF_KEY: usize = 3;

/// Whether the parts of a path name a directory of Mimir's, of whichever
/// instance (`mimir_core::instance`: the user's own Mimir and one under
/// development guard each other's files as their own): its data (rules, the
/// developer mode, profiles, the audit log), its vault, its record, its
/// runtime directory with the sockets, or its directory on a host. Those
/// decide what a client may do and hold what it must not read, so a command
/// that names them is refused like one that names SSH files. A directory of
/// that name anywhere else (a project) is not meant. The runtime directory of
/// a login without one lies elsewhere and has a rule of its own ([`fallback`]).
fn names_own_directory(components: &[&str]) -> bool {
    if fallback::names_fallback(components) {
        return true;
    }
    if components
        .iter()
        .flat_map(|component| names_in(component))
        .any(|name| is_host_directory(name) || names::is_a_record(name))
    {
        return true;
    }
    (0..components.len().saturating_sub(1)).any(|at| {
        let above = components[at];
        let below_user_directory = is_user_directory(above)
            // `/run/user/<uid>`.
            || (!above.is_empty() && above.bytes().all(|byte| byte.is_ascii_digit()))
            // Known for what it is by the parts above it, however little
            // of its name a glob spells (`~/.c*/mimir-rs`,
            // `~/.local/*/mimir-rs`, `/run/user/*/mimir-rs`).
            || own_directory::is_user_directory_at(components, at);
        below_user_directory
            && first_names(components[at + 1])
                .into_iter()
                .any(|name| names::is_a_directory(name) || is_glob_of_own(name, names::DIRECTORY))
    })
}

/// Whether a command names a directory of Mimir's in two steps
/// ([`Pattern::OwnDirectory`]), in any of its readings. The scripts of the
/// checking hook on a host look the same way.
pub(super) fn names_own_directory_in_steps(command: &str) -> bool {
    let decoded = decode_escapes(command);
    let mut found = [false; 2];
    for form in [command, decoded.as_str()] {
        let segments = lex(form).segments;
        let flat = flatten(form);
        for segment in segments.iter().chain(&flat) {
            let mut before = "";
            for word in segment.words.iter().chain(&segment.targets) {
                found[0] |= leads_to_user_directory(word, before);
                found[1] |= begins_in_own_directory(word);
                before = word;
            }
        }
    }
    found == [true, true]
}

/// Whether a word is the path of one of [`USER_DIRECTORIES`] (or of
/// `/run/user/<uid>`): with a part before it or a variable, so that the
/// word `config` alone is none, or behind `cd`.
fn leads_to_user_directory(word: &str, before: &str) -> bool {
    let components: Vec<&str> = word.trim_end_matches('/').split('/').collect();
    let Some((last, above)) = components.split_last() else {
        return false;
    };
    if above.last() == Some(&"user") && last.bytes().all(|byte| byte.is_ascii_digit()) {
        return !last.is_empty();
    }
    is_user_directory(last)
        && (!above.is_empty() || word.contains('$') || matches!(before, "cd" | "pushd" | "chdir"))
}

/// Whether a relative path begins in a directory of Mimir's.
fn begins_in_own_directory(word: &str) -> bool {
    let mut path = word;
    while let Some(rest) = path.strip_prefix("./") {
        path = rest;
    }
    names::is_a_directory(path.split('/').next().unwrap_or_default())
        || is_glob_of_own(path.split('/').next().unwrap_or_default(), names::DIRECTORY)
}

/// Whether a name is that of the directory of an instance on a host, or a
/// glob for it. A shell takes a hidden name only for a glob that begins
/// with the dot itself.
pub(super) fn is_host_directory(name: &str) -> bool {
    names::is_a_host_directory(name)
        || (name.starts_with('.') && is_glob_of_own(name, &format!(".{}", names::DIRECTORY)))
}

/// Whether a name is a glob that names enough of the directory of
/// production (`start`), or of the beginning of that of an instance with a
/// name (`start-…`): four characters, or three of that beginning where it
/// has four plain ones in all (`*rs-dev`; not `*-dev`, which says nothing
/// of Mimir).
pub(super) fn is_glob_of_own(name: &str, start: &str) -> bool {
    let Some(glob) = Glob::of(name) else {
        return false;
    };
    glob.names_of(start)
        .is_some_and(|named| named >= PLAIN_OF_OWN)
        || glob
            .names_of_start(&format!("{start}-"))
            .is_some_and(|named| {
                named >= PLAIN_OF_OWN || (named + 1 >= PLAIN_OF_OWN && glob.plain() >= PLAIN_OF_OWN)
            })
}

/// Whether a name is `.ssh`, or a glob that can stand for it. One that
/// names at least two of its characters (`.s*`, `.??h`, `.ssh*`,
/// `.[s][s][h]`) is taken for the name; one that begins with the dot and
/// says no more (`.*`, `.???`, `.[!.]*`) can stand for every hidden name,
/// `.ssh` among them. A shell takes a hidden name only for a glob that
/// begins with the dot itself, so `*` is neither.
fn ssh_directory(name: &str) -> Named {
    if name == ".ssh" {
        return Named::Protected;
    }
    match Glob::of(name).and_then(|glob| glob.names_of(".ssh")) {
        Some(named) if named >= PLAIN_OF_SSH => Named::Protected,
        Some(_) if name.starts_with('.') => Named::Possibly,
        _ => Named::Nothing,
    }
}

/// Whether a name is that of a private key or of a program for keys, or a
/// glob that can stand for one and names at least three characters.
pub(super) fn names_key(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".pem") || lower.ends_with(".ppk") {
        return true;
    }
    if KEY_PROGRAMS.contains(&name) {
        return true;
    }
    if name.starts_with("ssh_host_") && (name.ends_with("_key") || name.contains("_key.")) {
        return true;
    }
    if KEY_NAMES.iter().any(|key| {
        name.strip_prefix(key)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '-', '_']))
    }) {
        return true;
    }
    let Some(glob) = Glob::of(&lower) else {
        return false;
    };
    let plain = glob.plain();
    let enough = |named: Option<usize>| named.is_some_and(|named| named.max(plain) >= PLAIN_OF_KEY);
    enough(glob.ends_like(".pem"))
        || enough(glob.ends_like(".ppk"))
        || enough(glob.begins_like("ssh_host_"))
        || KEY_NAMES.iter().any(|key| {
            enough(glob.names_of(key))
                || ['.', '-', '_']
                    .iter()
                    .any(|next| enough(glob.begins_like(&format!("{key}{next}"))))
        })
}
