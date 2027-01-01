//! Where the sockets of every Mimir of this user lie, and which of them
//! listen beside the one the variable of the pane names.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use mimir_judge::call::Verdict;
use mimir_judge::names;

use super::{Seams, SOCKET};

/// How many directories of Mimir's name are looked into at most. Where
/// more lie in the place of the sockets than that, the call is asked
/// about: what was not asked is never "nothing".
const MAX_MIMIRS: usize = 16;

/// The places in which the runtime directories of every Mimir of this user
/// lie: the one the system gives this user, and the one a Mimir makes itself
/// in a login without that (finding M5 of the review of 25 December 2026: only
/// the first was looked at, so the user's own patterns and the list a sealed
/// entry names did not reach an agent outside a pane). No variable moves
/// either: the shell around this program hands it no `XDG_RUNTIME_DIR`, an
/// agent could set that as well.
///
/// With what is to be asked about because one of them could not be looked at:
/// the other one counts all the same (finding M5.1 of the review of the fixes
/// of that day: a directory in `/tmp` with a wrong mode kept a healthy Mimir
/// from denying). A Mimir whose login has its runtime directory elsewhere is
/// not found from outside a pane; `docs/SPEC.md` says so.
pub(super) fn places(seams: &Seams) -> (Vec<PathBuf>, Option<Verdict>) {
    let user = rustix::process::getuid().as_raw();
    let system = PathBuf::from("/run/user").join(user.to_string());
    let base = match (&seams.runtime, &seams.fallback) {
        (_, Some(base)) => Some(base.clone()),
        (Some(_), None) => None,
        (None, None) => Some(PathBuf::from(names::FALLBACK_BASE)),
    };
    let mut places = vec![seams.runtime.clone().unwrap_or(system)];
    let mut not_asked = None;
    match base.map(|base| fallback_place(&base, user)) {
        Some(Ok(place)) => places.extend(place),
        Some(Err(verdict)) => not_asked = Some(verdict),
        None => {}
    }
    (places, not_asked)
}

/// The runtime directory below `base` that a Mimir of this user made: a real
/// directory, this user's, with exactly its mode, as the program checks it
/// (`mimir-ui`, `checked_fallback`). Everybody may write in `/tmp`, so a link
/// there, a file, or a directory of somebody else is none, and nobody in it is
/// asked. One of this user's own that others may enter is not asked either,
/// and a Mimir may be listening in it: that is a question.
fn fallback_place(base: &Path, user: u32) -> Result<Option<PathBuf>, Verdict> {
    let place = base.join(names::fallback_directory(user));
    let found = match std::fs::symlink_metadata(&place) {
        Ok(found) => found,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(Verdict::ask("check_failed")),
    };
    if !found.is_dir() || found.uid() != user {
        return Ok(None);
    }
    if found.mode() & 0o7777 != names::FALLBACK_MODE {
        return Err(Verdict::ask("check_failed"));
    }
    Ok(Some(place))
}

/// The sockets of every Mimir of this user that may listen beside the one
/// the variable of the pane names, in these places ([`places`]), with one
/// bound for all of them. A place that is not there has none. A place that
/// cannot be read, an entry that cannot, and more directories of Mimir's name
/// than [`MAX_MIMIRS`] are a question: what was not asked is never "nothing"
/// (finding J16). Those that were found are asked beside it.
pub(super) fn other_sockets(
    named: Option<&Path>,
    places: &[PathBuf],
) -> (Vec<PathBuf>, Option<Verdict>) {
    let mut not_asked = None;
    let failed = || Some(Verdict::ask("check_failed"));
    let mut found = Vec::new();
    for place in places {
        match std::fs::read_dir(place) {
            Ok(entries) => found.push(entries),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => not_asked = failed(),
        }
    }
    // The same file by another spelling is the same socket.
    let same = |one: &Path, other: &Path| {
        one == other
            || match (std::fs::canonicalize(one), std::fs::canonicalize(other)) {
                (Ok(one), Ok(other)) => one == other,
                _ => false,
            }
    };
    let mut sockets = Vec::new();
    for entry in found.into_iter().flatten() {
        let Ok(entry) = entry else {
            not_asked = failed();
            continue;
        };
        if !entry
            .file_name()
            .to_str()
            .is_some_and(names::is_a_directory)
        {
            continue;
        }
        let socket = entry.path().join(SOCKET);
        if named.is_some_and(|named| same(named, &socket)) {
            continue;
        }
        if sockets.len() >= MAX_MIMIRS {
            not_asked = failed();
            break;
        }
        sockets.push(socket);
    }
    sockets.sort();
    (sockets, not_asked)
}
