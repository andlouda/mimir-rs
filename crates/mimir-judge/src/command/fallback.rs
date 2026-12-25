//! The runtime directory of a login without one (`docs/SPEC.md`, "Start ohne
//! Laufzeitverzeichnis"): `/tmp/mimir-rs-<uid>`, with the sockets of every
//! instance of that user below it (finding M4 of the review of 25 December
//! 2026).
//!
//! `/tmp` is no directory of the user's data: everything lies there, and a
//! question at every `find /tmp` would teach the user to confirm without
//! looking. So this is a rule of its own, for that name alone: directly below
//! a `tmp` at the root, or below `$TMPDIR`, the name of production with a
//! number behind it, itself and everything in it. A glob counts where it names
//! enough of the name and can end in a number, and a shorter one where one of
//! Mimir's directories stands behind it. The scripts of the checking hook on a
//! host read it the same way (`fd`, with `fb` and `tp`).

use super::named::stands_for;
use super::{first_names, is_glob_of_own, Glob, Piece};
use crate::names;

/// Whether a piece of a glob, or a character of a name, can be a digit.
fn can_be_digit(piece: &Piece) -> bool {
    match piece {
        Piece::Plain(character) => character.is_ascii_digit(),
        _ => true,
    }
}

/// Whether a name is that of such a directory, or a glob that is taken for it.
fn is_fallback(name: &str) -> bool {
    let behind = name
        .strip_prefix(names::DIRECTORY)
        .and_then(|rest| rest.strip_prefix('-'));
    if let Some(user) = behind {
        return match Glob::of(user) {
            Some(glob) => glob.0.iter().all(can_be_digit),
            None => !user.is_empty() && user.bytes().all(|byte| byte.is_ascii_digit()),
        };
    }
    Glob::of(name).is_some_and(|glob| glob.0.last().is_some_and(can_be_digit))
        && is_glob_of_own(name, names::DIRECTORY)
}

/// Whether a name is a glob that can stand for such a directory, however
/// little of it the glob names (`*`, `m*`).
fn can_be_fallback(name: &str) -> bool {
    Glob::of(name)
        .and_then(|glob| glob.names_of_start(&format!("{}-", names::DIRECTORY)))
        .is_some()
}

/// Whether the part of a path at this place is the directory for temporary
/// files: `tmp` at the root, or the variable that names it.
fn is_temporary(components: &[&str], at: usize) -> bool {
    let name = components[at].trim_matches(['$', '{', '}', '"', '\'']);
    name == "TMPDIR"
        || (stands_for(name, "tmp")
            && at
                .checked_sub(1)
                .and_then(|above| components.get(above))
                .is_some_and(|above| {
                    above.is_empty() || above.ends_with(['=', ':', ',']) || above.ends_with(":-")
                }))
}

/// Whether the parts of a path name the runtime directory of such a login, or
/// something in it.
pub(super) fn names_fallback(components: &[&str]) -> bool {
    (1..components.len()).any(|at| {
        if !is_temporary(components, at - 1) {
            return false;
        }
        let given = first_names(components[at]);
        given.into_iter().any(is_fallback)
            || (given.into_iter().any(can_be_fallback)
                && components.get(at + 1).is_some_and(|below| {
                    first_names(below).into_iter().any(|name| {
                        names::is_a_directory(name) || is_glob_of_own(name, names::DIRECTORY)
                    })
                }))
    })
}
