//! The look that is left for a command too long to be followed: is a key
//! file handed to `ssh`? The scripts of the checking hook on a host look the
//! same way (`si` and `rh`), and `tests/data/ssh_file_forms.json` holds
//! both to the same commands.

use std::borrow::Cow;

use super::{flatten, is_short_cluster, SSH_VALUE_OPTIONS};

/// Whether some `ssh` (or one of its kin) in this command is handed a
/// key file by `-i`, read from the words alone, in their order, without
/// following wrappers: the look that is left for a command too long to be
/// followed ([`judge`]). The scripts of the checking hook on a host look
/// the same way, at any length (`si`).
///
/// Only the options of that `ssh` itself count: those in front of the
/// host, and those behind it up to the first word that is none, where the
/// command for the host begins. Before, any later word with an `i` behind
/// a dash counted, and the scripts denied `ssh host 'grep -i x f'` and
/// `ssh host find . -print` (finding J19 of the review of 24 December
/// 2026).
pub(super) fn hands_ssh_a_key(command: &str) -> bool {
    let segments = flatten(&rsync_keeps_its_options(command));
    // Where the reading stands: not behind an `ssh`, among its options in
    // front of the host, or behind the host.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum At {
        Elsewhere,
        Options,
        BehindHost,
    }
    let mut place = At::Elsewhere;
    // The next word is the value of an option.
    let mut value = false;
    for word in segments.iter().flat_map(|segment| &segment.words) {
        if place != At::Elsewhere {
            if std::mem::take(&mut value) {
                continue;
            }
            if is_short_cluster(word) {
                for (at, option) in word[1..].char_indices() {
                    if option == 'i' {
                        return true;
                    }
                    if SSH_VALUE_OPTIONS.contains(option) {
                        value = word[1 + at + option.len_utf8()..].is_empty();
                        break;
                    }
                }
                continue;
            }
            if word.starts_with('-') {
                continue;
            }
            if place == At::Options {
                place = At::BehindHost;
                continue;
            }
        }
        let name = word.rsplit(['=', '/']).next().unwrap_or(word);
        place = if matches!(
            name,
            "ssh" | "slogin" | "scp" | "sftp" | "sshfs" | "autossh" | "mosh"
        ) {
            At::Options
        } else {
            At::Elsewhere
        };
    }
    false
}

/// The command with `rsh` for the `ssh` of `rsync -e ssh -avi` and
/// `rsync --rsh=ssh -avi`: what follows are the options of `rsync`, and its
/// `-i` names no key. Read before the quotes are dropped, so that
/// `rsync -e "ssh -i key"` stays what it is (finding L13 of the third
/// review of the judge, 24 December 2026).
fn rsync_keeps_its_options(command: &str) -> Cow<'_, str> {
    if !command.contains("rsync") {
        return Cow::Borrowed(command);
    }
    let mut written = String::with_capacity(command.len());
    for piece in command.split_inclusive([';', '|', '&', '(', ')', '`', '\n']) {
        match shell_of_rsync(piece) {
            Some(at) => {
                written.push_str(&piece[..at]);
                written.push_str("rsh");
                written.push_str(&piece[at + "ssh".len()..]);
            }
            None => written.push_str(piece),
        }
    }
    Cow::Owned(written)
}

/// Where in one command the word `ssh` stands that is the whole value of
/// `-e` or `--rsh` of an `rsync`, with an option behind it.
fn shell_of_rsync(piece: &str) -> Option<usize> {
    let blank = |character: char| character == ' ' || character == '\t';
    let of_a_word = |character: char| character.is_alphanumeric() || character == '_';
    let rsync = piece.match_indices("rsync").find(|(at, name)| {
        !piece[..*at].ends_with(of_a_word) && !piece[at + name.len()..].starts_with(of_a_word)
    });
    let behind = rsync?.0 + "rsync".len();
    piece[behind..].match_indices("ssh").find_map(|(at, name)| {
        let at = behind + at;
        let after = &piece[at + name.len()..];
        let option_follows =
            after.starts_with(blank) && after.trim_start_matches(blank).starts_with('-');
        let before = &piece[behind..at];
        let option = before.trim_end_matches(blank);
        let apart = option.len() < before.len();
        let named = match option.strip_suffix("--rsh=").filter(|_| !apart) {
            Some(rest) => Some(rest),
            None => ["-e", "--rsh"]
                .iter()
                .find_map(|name| option.strip_suffix(name))
                .filter(|_| apart),
        };
        (option_follows && named.is_some_and(|rest| rest.ends_with(char::is_whitespace)))
            .then_some(at)
    })
}
