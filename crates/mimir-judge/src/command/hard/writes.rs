//! What a command of a pane in auto mode writes or takes away, and whether
//! that is asked about.

use super::ground::{is_scratch, is_system, targets, Target};
use super::HardLimit;

/// What a path below `/dev` may be written to without a question: nothing,
/// and the command's own channels.
const OWN_DEVICES: [&str; 5] = [
    "/dev/null",
    "/dev/stdout",
    "/dev/stderr",
    "/dev/tty",
    "/dev/zero",
];

/// The files in a home that every later shell or login runs, and the
/// directories whose files are started.
const STARTUP: [&str; 16] = [
    ".bashrc",
    ".bash_profile",
    ".bash_login",
    ".bash_logout",
    ".bash_aliases",
    ".profile",
    ".zshrc",
    ".zshenv",
    ".zprofile",
    ".zlogin",
    ".cshrc",
    ".tcshrc",
    ".kshrc",
    ".config/fish",
    ".config/autostart",
    ".config/systemd",
];

/// Whether a path is one of [`STARTUP`] in a home, or lies in one.
fn is_startup(path: &str) -> bool {
    let Some(below) = path.strip_prefix("~/") else {
        return false;
    };
    STARTUP.iter().any(|name| {
        below
            .strip_prefix(name)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

/// Why writing to this word is asked about; `None` where it is not.
///
/// - A path of the system, a device, a file every later shell runs: always.
/// - One that is not written out, or relative without a floor: always, for
///   nobody can say what it overwrites.
/// - Any other: not while the floor is known. Without it only the two
///   directories everybody writes into are known places.
pub(super) fn writing(word: &str, floor: Option<&str>, homes: &[&str]) -> Option<HardLimit> {
    // A descriptor (`2>&1`, `>&-`), not a file.
    if word == "-" || (!word.is_empty() && word.bytes().all(|byte| byte.is_ascii_digit())) {
        return None;
    }
    targets(word, floor, homes)
        .into_iter()
        .find_map(|target| match target {
            Target::Floor => None,
            Target::Below(below) => {
                is_startup(&format!("{}/{below}", floor.unwrap_or_default()))
                    .then_some(HardLimit::StartupFile)
            }
            Target::Loose | Target::Unwritten => Some(HardLimit::Overwrites),
            Target::Elsewhere(path) => {
                if OWN_DEVICES.contains(&path.as_str()) || path.starts_with("/dev/fd/") {
                    None
                } else if path == "/dev" || path.starts_with("/dev/") {
                    Some(HardLimit::Disk)
                } else if is_system(&path) {
                    Some(HardLimit::SystemPath)
                } else if is_startup(&path) {
                    Some(HardLimit::StartupFile)
                } else if floor.is_none() && !is_scratch(&path) {
                    Some(HardLimit::Overwrites)
                } else {
                    None
                }
            }
        })
}

/// Why taking this word away from where it is, or changing everything in it,
/// is asked about: it has to lie below the floor or below one of the two
/// directories everybody writes into. `whole`: the floor itself will do as
/// well (`chmod -R u+w .`).
pub(super) fn taking(
    word: &str,
    whole: bool,
    floor: Option<&str>,
    homes: &[&str],
) -> Option<HardLimit> {
    targets(word, floor, homes)
        .into_iter()
        .find_map(|target| match target {
            Target::Below(_) => None,
            Target::Floor if whole => None,
            Target::Elsewhere(path) if is_scratch(&path) => None,
            Target::Elsewhere(path) if is_system(&path) => Some(HardLimit::SystemPath),
            Target::Floor | Target::Loose | Target::Unwritten | Target::Elsewhere(_) => {
                Some(HardLimit::Overwrites)
            }
        })
}

/// The words of a program sorted into its options and the rest, by the
/// options that take the next word as their value.
pub(super) struct Sorted<'a> {
    /// Every option with a value, each with that value.
    pub(super) values: Vec<(&'a str, &'a str)>,
    /// Every option without one: a long one whole, a short one as its
    /// letter.
    pub(super) flags: Vec<&'a str>,
    pub(super) plain: Vec<&'a str>,
}

impl<'a> Sorted<'a> {
    /// `short` are the letters of the short options with a value, `long` the
    /// long ones whose value may be the next word.
    pub(super) fn of(words: &[&'a str], short: &str, long: &[&str]) -> Self {
        let mut sorted = Self {
            values: Vec::new(),
            flags: Vec::new(),
            plain: Vec::new(),
        };
        let mut at = 0;
        while let Some(word) = words.get(at).copied() {
            at += 1;
            if word == "--" {
                sorted.plain.extend(words[at..].iter().copied());
                break;
            }
            if let Some(name) = word.strip_prefix("--") {
                if let Some((_, value)) = name.split_once('=') {
                    let end = word.len() - value.len() - 1;
                    sorted.values.push((&word[..end], value));
                } else if long.contains(&word) {
                    if let Some(value) = words.get(at).copied() {
                        sorted.values.push((word, value));
                    }
                    at += 1;
                } else {
                    sorted.flags.push(word);
                }
            } else if word.len() > 1 && word.starts_with('-') {
                for (offset, letter) in word.char_indices().skip(1) {
                    let end = offset + letter.len_utf8();
                    if !short.contains(letter) {
                        sorted.flags.push(&word[offset..end]);
                        continue;
                    }
                    let glued = &word[end..];
                    if !glued.is_empty() {
                        sorted.values.push((&word[offset..end], glued));
                    } else if let Some(value) = words.get(at).copied() {
                        sorted.values.push((&word[offset..end], value));
                        at += 1;
                    }
                    break;
                }
            } else {
                sorted.plain.push(word);
            }
        }
        sorted
    }

    /// The values of these options, in their order.
    pub(super) fn values_of(&self, names: &[&str]) -> Vec<&'a str> {
        self.values
            .iter()
            .filter(|(name, _)| names.contains(name))
            .map(|(_, value)| *value)
            .collect()
    }

    pub(super) fn has(&self, names: &[&str]) -> bool {
        self.flags.iter().any(|flag| names.contains(flag))
            || self.values.iter().any(|(name, _)| names.contains(name))
    }
}
