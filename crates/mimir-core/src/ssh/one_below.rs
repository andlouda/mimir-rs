//! The files one directory below a directory of a host
//! ([`crate::host::Host::list_files_one_below`]): for the list of the
//! earlier sessions of an agent, which lie in one directory per project
//! (`docs/SPEC.md`, "Seite Sitzungen: frühere Sitzungen fortsetzen"). And
//! how the listing of a directory is read, for this and for
//! [`crate::host::Host::list_files`].
//!
//! One fixed script over the connection that stands. It writes nothing on
//! the host, and what it prints is data: read line by line, strictly, and
//! limited.

use super::{host_lacks, Most, SshHost};
use crate::host::{
    listing, plain_name, FileBelow, FileInfo, HomePath, HostError, MAX_LISTED_FILES,
    MAX_LISTING_BYTES,
};

/// Lists the regular files in the directories directly below a directory
/// below the home. The words are the names of the path, looked at one by
/// one as in `LIST_FILES`: a name that is a link, or no directory, leads
/// nowhere, and then nothing is printed.
///
/// A line for each file: its time of change in seconds, its size, and its
/// place between `./` and `/`: the name of its directory, a slash, its
/// name. `find` enters no directory that is a link (it is told neither
/// `-L` nor `-H`) and lists no file that is one (`-type f`). A name cannot
/// have a slash in it, so a name with a line break in it makes no line
/// that reads like a whole one with exactly one slash inside.
///
/// The host puts the lines in order before anything is cut, the file
/// changed last first (`sort -rn` on the time each line starts with), and
/// hands on the first [`MAX_LISTED_FILES`] of them (`head`; the number in
/// the script is that constant, which a test holds): however large the
/// tree, the newest files are never the ones lost (finding RS-7 of the
/// review of the earlier sessions). `sort` and `head` read and write
/// their pipes; nothing is written on the host.
///
/// A file that goes away while it is listed is left out; a host without
/// `stat -c`, `find`, `sort` or `head` says that it lacks them (45). One
/// line and no exclamation mark, like the other scripts.
pub(super) const LIST_ONE_BELOW: &str = r##"cd -- "$HOME" || exit 125; for name in "$@"; do [ -L "./$name" ] && exit 0; [ -d "./$name" ] && cd -- "./$name" || exit 0; done; stat -c '%Y %s %n/' -- . >/dev/null 2>&1 || exit 45; for tool in find sort head; do command -v "$tool" >/dev/null 2>&1 || exit 45; done; find . -mindepth 2 -maxdepth 2 -type f -exec stat -c '%Y %s %n/' -- {} + 2>/dev/null | LC_ALL=C sort -rn | head -n 10000; exit 0"##;

impl SshHost {
    /// Answers [`crate::host::Host::list_files_one_below`].
    pub(super) async fn files_one_below(
        &self,
        directory: &HomePath,
    ) -> Result<Vec<FileBelow>, HostError> {
        // The names are words of their own for the script: none of them
        // is part of what a shell reads.
        let names: Vec<&str> = directory.names().iter().map(String::as_str).collect();
        let most = Most::Start(MAX_LISTING_BYTES + 1);
        match self.side_within(LIST_ONE_BELOW, &names, None, most).await {
            Ok(listed) => Ok(listed_below(&listed)),
            Err(HostError::Failed(code)) if host_lacks(code) => {
                Err(HostError::NotSupported("list files"))
            }
            Err(other) => Err(other),
        }
    }
}

/// The files of a directory as [`super::LIST_FILES`] printed them on a host. The
/// listing is data from a host: a line that is not of the form of the
/// script is left out, and so is a name that is not plain. At most
/// [`MAX_LISTED_FILES`], and of a listing that is too long only the lines
/// that arrived whole.
pub(super) fn listed_files(listed: &[u8]) -> Vec<FileInfo> {
    let text = listing(listed);
    // Not `lines`: that takes a carriage return at the end of a line away,
    // and with it a part of a name.
    text.split('\n')
        .filter_map(listed_file)
        .take(MAX_LISTED_FILES)
        .collect()
}

/// One line of such a listing: the time of change in seconds, the size,
/// and the name between `./` and `/`.
fn listed_file(line: &str) -> Option<FileInfo> {
    let digits = |word: &str| !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_digit());
    let mut parts = line.splitn(3, ' ');
    let (changed, size, name) = (parts.next()?, parts.next()?, parts.next()?);
    let seconds: u64 = match changed.strip_prefix('-') {
        // Before the epoch: as on this machine, the epoch.
        Some(before) if digits(before) => 0,
        _ if digits(changed) => changed.parse().ok()?,
        _ => return None,
    };
    if !digits(size) {
        return None;
    }
    let size: u64 = size.parse().ok()?;
    let name = name.strip_prefix("./")?.strip_suffix('/')?;
    plain_name(name).then(|| FileInfo {
        name: name.to_owned(),
        modified_ms: seconds.saturating_mul(1000),
        size,
    })
}

/// The files as [`LIST_ONE_BELOW`] printed them on a host. The listing is
/// data from a host: a line that is not of the form of the script is left
/// out, and so is one whose directory or file has no plain name. At most
/// [`MAX_LISTED_FILES`], and of a listing that is too long only the lines
/// that arrived whole.
pub(super) fn listed_below(listed: &[u8]) -> Vec<FileBelow> {
    let text = listing(listed);
    // Not `lines`: that takes a carriage return at the end of a line away,
    // and with it a part of a name.
    text.split('\n')
        .filter_map(listed_file_below)
        .take(MAX_LISTED_FILES)
        .collect()
}

/// One line of such a listing: the time of change in seconds, the size,
/// and between `./` and `/` the directory, one slash and the name.
fn listed_file_below(line: &str) -> Option<FileBelow> {
    let mut parts = line.splitn(3, ' ');
    let (changed, size, place) = (parts.next()?, parts.next()?, parts.next()?);
    let (directory, name) = place
        .strip_prefix("./")?
        .strip_suffix('/')?
        .split_once('/')?;
    if !plain_name(directory) {
        return None;
    }
    // The time, the size and the name are read by the one rule for a line
    // of a listing; a name with a second slash in it is not plain there.
    let file = listed_file(&format!("{changed} {size} ./{name}/"))?;
    Some(FileBelow {
        directory: directory.to_owned(),
        file,
    })
}

#[cfg(test)]
#[path = "one_below_tests.rs"]
mod tests;
