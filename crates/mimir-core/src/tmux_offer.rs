//! What Mimir offers for a host that keeps no session: tmux is missing
//! there or older than 3.2.
//!
//! The host is asked with one fixed script ([`PROBE`]) that carries no
//! data of Mimir's and none of the host's. What the host prints is data:
//! it is only matched against closed lists, and the command Mimir offers
//! comes from the table in this module, never from the host. A host can
//! lie about itself, but it cannot change a single letter of the command.
//!
//! The command runs only after the user said yes, typed into the pane
//! while its shell waits at its prompt, so that `sudo` asks for its
//! password there, where the user sees and answers it. Mimir never gives a
//! password for it.

use mimir_proto::{PackageManager, TmuxLack, TmuxOffer};

use crate::host::{Host, HostError};
use crate::ssh::tmux_keeps_sessions;

/// Asks the host, in one line for its login shell and without an
/// exclamation mark (as the other scripts of Mimir), four things, each on
/// a line of its own with a fixed name before it:
///
/// - `tmux:` what `tmux -V` says (its first line), or `none`;
/// - `uid:` what `id -u` says, or `unknown`;
/// - `sudo:` `yes` if there is a `sudo`, else `no`;
/// - `manager:` the first of `apt-get`, `dnf`, `pacman`, `apk` there is,
///   or `none`.
///
/// It changes nothing on the host and installs nothing.
pub const PROBE: &str = r#"if command -v tmux >/dev/null 2>&1; then tmux -V 2>/dev/null | { read -r v; printf 'tmux:%s\n' "${v:-unreadable}"; }; else echo tmux:none; fi; u=$(id -u 2>/dev/null); printf 'uid:%s\n' "${u:-unknown}"; if command -v sudo >/dev/null 2>&1; then echo sudo:yes; else echo sudo:no; fi; for m in apt-get dnf pacman apk; do if command -v "$m" >/dev/null 2>&1; then printf 'manager:%s\n' "$m"; exit 0; fi; done; echo manager:none"#;

/// The most a host may print for [`PROBE`]: four short lines. More is not
/// an answer to it.
pub const MAX_PROBE_ANSWER: usize = 512;

/// The words that run [`PROBE`] on a host, through [`Host::run`].
pub fn probe_command() -> Vec<String> {
    vec!["/bin/sh".to_owned(), "-c".to_owned(), PROBE.to_owned()]
}

/// The name a package manager has on a host, as the probe prints it.
fn manager_named(name: &str) -> Option<PackageManager> {
    match name {
        "apt-get" => Some(PackageManager::Apt),
        "dnf" => Some(PackageManager::Dnf),
        "pacman" => Some(PackageManager::Pacman),
        "apk" => Some(PackageManager::Apk),
        _ => None,
    }
}

/// The command that installs tmux with a package manager, as root. The
/// one table of these commands.
pub fn install_command(manager: PackageManager) -> &'static str {
    match manager {
        PackageManager::Apt => "apt-get install tmux",
        PackageManager::Dnf => "dnf install tmux",
        PackageManager::Pacman => "pacman -S tmux",
        PackageManager::Apk => "apk add tmux",
    }
}

/// What the host said, read line by line. Every name has to come exactly
/// once; anything else makes the answer unreadable.
struct Said<'a> {
    tmux: &'a str,
    uid: &'a str,
    sudo: &'a str,
    manager: &'a str,
}

fn read_said(answer: &str) -> Option<Said<'_>> {
    let (mut tmux, mut uid, mut sudo, mut manager) = (None, None, None, None);
    for line in answer.lines() {
        let (name, value) = line.split_once(':')?;
        let slot = match name {
            "tmux" => &mut tmux,
            "uid" => &mut uid,
            "sudo" => &mut sudo,
            "manager" => &mut manager,
            _ => return None,
        };
        if slot.replace(value).is_some() {
            return None;
        }
    }
    Some(Said {
        tmux: tmux?,
        uid: uid?,
        sudo: sudo?,
        manager: manager?,
    })
}

/// Maps what the host printed for [`PROBE`] to what Mimir offers.
///
/// `None` if there is nothing to offer: the host's tmux keeps sessions, or
/// the answer cannot be read (too long, not text, a name missing, twice or
/// unknown). A tmux that is too old gets an offer without a command: the
/// package manager of a host with an old tmux would install the same old
/// one again.
pub fn offer_from(answer: &[u8]) -> Option<TmuxOffer> {
    if answer.len() > MAX_PROBE_ANSWER {
        return None;
    }
    let answer = std::str::from_utf8(answer).ok()?;
    let said = read_said(answer)?;
    let kind = match said.tmux {
        "none" => TmuxLack::Missing,
        version if tmux_keeps_sessions(version) => return None,
        _ => TmuxLack::TooOld,
    };
    let manager = manager_named(said.manager);
    // Root only if the host says the number 0 and nothing else.
    let root = said.uid == "0";
    let sudo = said.sudo == "yes";
    let command = match (kind, manager) {
        (TmuxLack::Missing, Some(manager)) if root => Some(install_command(manager).to_owned()),
        (TmuxLack::Missing, Some(manager)) if sudo => {
            Some(format!("sudo {}", install_command(manager)))
        }
        _ => None,
    };
    Some(TmuxOffer {
        kind,
        manager,
        command,
    })
}

/// Asks the host what Mimir can offer for it, beside the sessions over the
/// connection that stands; never with a new one.
pub async fn ask(host: &dyn Host) -> Result<Option<TmuxOffer>, HostError> {
    let answer = host.run(&probe_command()).await?;
    Ok(offer_from(&answer))
}

/// What is typed into the pane for an offer the user said yes to: the
/// command and Enter. `None` if the offer has no command.
pub fn typed(offer: &TmuxOffer) -> Option<Vec<u8>> {
    let command = offer.command.as_deref()?;
    // Only a command of the table, with or without `sudo `, is ever typed.
    let known = [
        PackageManager::Apt,
        PackageManager::Dnf,
        PackageManager::Pacman,
        PackageManager::Apk,
    ]
    .into_iter()
    .map(install_command)
    .any(|table| command == table || command.strip_prefix("sudo ") == Some(table));
    if !known {
        return None;
    }
    let mut bytes = command.as_bytes().to_vec();
    bytes.push(b'\r');
    Some(bytes)
}
