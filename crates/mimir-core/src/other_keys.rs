//! What a login with a chosen key does where the user's own SSH settings
//! would offer other keys too (`docs/SPEC.md`, "Nur der gewählte
//! Schlüssel").
//!
//! `ssh` adds every `IdentityFile` line of the user's settings to the keys
//! it offers, and no option takes them away (`man ssh_config`: "Multiple
//! IdentityFile directives will add to the list"). Where `ssh -G` names
//! such a line for the host, Mimir asks the user in the pane:
//!
//! - **Only the chosen key** ([`OtherKeysAnswer::OnlyChosen`]): `ssh` gets
//!   a configuration of its own for this login (`-F`), written from what
//!   `ssh -G` printed for the host with the identity files left out
//!   ([`private_config`]). So the user's other settings for the host (user,
//!   port, host name, known hosts, algorithms, proxy command) still hold.
//!   `-F` makes `ssh` skip the system-wide file (`man ssh`), but `ssh -G`
//!   printed its effect already. The file must read back to the same
//!   (`ssh -G -F` with it, compared line by line, [`same_but_keys`]), or it
//!   is not used. It is not used either where the settings reach the host
//!   through `ProxyJump`: `ssh` hands its `-F` on to the `ssh` of that hop
//!   (seen in `ssh`'s own log: "Setting implicit ProxyCommand from
//!   ProxyJump: ssh -F …"), which would then read the target's settings.
//! - **As OpenSSH is set up** ([`OtherKeysAnswer::AsConfigured`]): `ssh`
//!   logs in with the user's settings, the chosen key among the others.
//!   Which key the host took is read from `ssh`'s own log of that login
//!   (`-o LogLevel=DEBUG1 -E <pipe>`, [`LoginLog`]): a named pipe in a
//!   private directory, read by Mimir alone and never written to a disk.
//!   `LogLevel` and not `-v`: `ssh` hands `-v` on to the `ssh` of a jump
//!   host, whose words would then fill the pane. What the log says that
//!   `ssh` would have said anyway (the lines without `debug`) goes into
//!   the pane as `ssh` would have written it; of the rest only the key the
//!   host accepted is kept, its fingerprint and its path.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use mimir_proto::ssh::{AcceptedKey, OnlyChosenBlocked};

use crate::ssh_keys::{is_chosen, is_safe_for_ssh, KeyError, PrivateDir, RuntimeDir, STAND_IN_KEY};

/// The keys the user's settings would offer besides the chosen one: every
/// `identityfile` line of the dump of `ssh -G` but the stand-in and the
/// chosen key file itself ([`is_chosen`]), in their order, each once. Paths
/// only, as `ssh -G` prints them.
pub fn offered_keys(dump: &str, chosen: Option<&str>) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for line in dump.lines() {
        let Some(path) = line.strip_prefix("identityfile ") else {
            continue;
        };
        if path.trim() == STAND_IN_KEY || is_chosen(path, chosen) {
            continue;
        }
        let path = printable(path.trim());
        if !found.contains(&path) {
            found.push(path);
        }
    }
    found
}

/// A path for the window: control characters and anything but printable
/// ASCII become `?`, and it is cut at 512 characters.
fn printable(text: &str) -> String {
    text.chars()
        .take(512)
        .map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                c
            } else {
                '?'
            }
        })
        .collect()
}

/// Whether the settings reach the host through `ProxyJump`.
pub fn jump_in_settings(dump: &str) -> bool {
    dump.lines()
        .filter_map(|line| line.strip_prefix("proxyjump "))
        .any(|value| !value.trim().eq_ignore_ascii_case("none"))
}

/// The configuration of a login with the chosen key alone: the dump of
/// `ssh -G` without its identity files and without its `host` line (which
/// names the host asked for, and would open a `Host` block in a file).
/// `Err` where it cannot be carried: a jump host of the settings.
pub fn private_config(dump: &str) -> Result<String, OnlyChosenBlocked> {
    if jump_in_settings(dump) {
        return Err(OnlyChosenBlocked::JumpInSettings);
    }
    let mut text = String::new();
    for line in dump.lines() {
        if line.starts_with("identityfile ") || line.starts_with("host ") || line.trim().is_empty()
        {
            continue;
        }
        text.push_str(line);
        text.push('\n');
    }
    if text.is_empty() {
        return Err(OnlyChosenBlocked::SettingsUnread);
    }
    Ok(text)
}

/// Whether two dumps of `ssh -G` say the same, the identity files and the
/// `host` line apart. Order does not count; how often a line stands does.
pub fn same_but_keys(first: &str, second: &str) -> bool {
    let lines = |dump: &str| {
        let mut lines: Vec<String> = dump
            .lines()
            .filter(|line| {
                !line.starts_with("identityfile ")
                    && !line.starts_with("host ")
                    && !line.trim().is_empty()
            })
            .map(str::to_owned)
            .collect();
        lines.sort();
        lines
    };
    let (first, second) = (lines(first), lines(second));
    !first.is_empty() && first == second
}

/// The configuration file of one login with the chosen key alone: 0600 in
/// a fresh private directory of the runtime directory, gone when this is
/// dropped (once the master is up or `ssh` has ended).
#[derive(Debug)]
pub struct PrivateConfig {
    directory: PrivateDir,
    file: PathBuf,
}

impl PrivateConfig {
    pub fn write(runtime: &RuntimeDir, text: &str) -> Result<Self, KeyError> {
        let directory = runtime.fresh()?;
        let file = directory.write_private("ssh_config", text.as_bytes())?;
        if !is_safe_for_ssh(&file) {
            return Err(KeyError::UnsafePath);
        }
        Ok(Self { directory, file })
    }

    pub fn path(&self) -> &Path {
        &self.file
    }

    /// Where the directory is, for tests that look that it is gone.
    pub fn directory(&self) -> &Path {
        self.directory.path()
    }
}

// The log of one login.

/// A named pipe (0600, in a fresh private directory) that `ssh` writes its
/// log of one login into, and Mimir reads. Gone when this is dropped; an
/// `ssh` that writes on after that (the master in the background) writes
/// into nothing: it ignores the signal of a pipe without a reader (seen on
/// this machine, OpenSSH 9.2: the master stays and serves its sessions).
pub(crate) struct LoginLog {
    /// Kept for its end: the directory and the pipe go with it.
    _directory: PrivateDir,
    fifo: PathBuf,
    pub(crate) receiver: tokio::net::unix::pipe::Receiver,
}

impl LoginLog {
    pub(crate) fn open(runtime: &RuntimeDir) -> Result<Self, KeyError> {
        let directory = runtime.fresh()?;
        let fifo = directory.path().join("log");
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &fifo,
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::from_raw_mode(0o600),
            0,
        )
        .map_err(io::Error::from)?;
        if !is_safe_for_ssh(&fifo) {
            return Err(KeyError::UnsafePath);
        }
        // Opened for writing too, so that reading before `ssh` has opened
        // it, and after it has closed it, is no end.
        let receiver = tokio::net::unix::pipe::OpenOptions::new()
            .read_write(true)
            .open_receiver(&fifo)?;
        Ok(Self {
            _directory: directory,
            fifo,
            receiver,
        })
    }

    /// What `ssh` gets before everything else: a log of the level that
    /// names the key the host accepted, into the pipe.
    pub(crate) fn ssh_arguments(&self) -> Vec<OsString> {
        vec![
            "-o".into(),
            "LogLevel=DEBUG1".into(),
            "-E".into(),
            self.fifo.clone().into_os_string(),
        ]
    }
}

/// What is read from the log of a login, line by line.
#[derive(Debug, Default)]
pub struct LogReading {
    /// The last key the host said it accepts, as `ssh` names it.
    accepted: Option<(String, Option<String>)>,
    /// The way the login was done, from "Authenticated to … using …".
    method: Option<String>,
}

impl LogReading {
    /// Reads one line of the log. Gives back what `ssh` would have written
    /// to the terminal without the log: the line, with its end as `ssh`
    /// writes it to a terminal; `None` for what only the log says.
    pub fn line(&mut self, line: &str) -> Option<String> {
        let line = line.trim_end_matches(['\r', '\n']);
        if let Some(rest) = line.strip_prefix("debug1: Server accepts key: ") {
            self.accepted = accepted_key(rest);
            return None;
        }
        if line.starts_with("debug") {
            return None;
        }
        if let Some(rest) = line.strip_prefix("Authenticated to ") {
            self.method = rest
                .rsplit_once(" using \"")
                .and_then(|(_, method)| method.strip_suffix("\"."))
                .map(str::to_owned);
            return None;
        }
        // What `ssh` says at the level `VERBOSE` and not at its usual one.
        if line.starts_with("Transferred: ") || line.starts_with("Bytes per second: ") {
            return None;
        }
        Some(format!("{line}\r\n"))
    }

    /// Which key got in, once the login is done. `chosen` is the path the
    /// chosen key was given to `ssh` with.
    pub fn accepted(&self, chosen: &[PathBuf]) -> AcceptedKey {
        match self.method.as_deref() {
            Some("publickey") => {}
            Some(_) => return AcceptedKey::NoKey,
            None => return AcceptedKey::NotKnown,
        }
        let Some((fingerprint, path)) = self.accepted.clone() else {
            return AcceptedKey::NotKnown;
        };
        let is_chosen = path
            .as_deref()
            .is_some_and(|path| chosen.iter().any(|chosen| Path::new(path) == chosen));
        AcceptedKey::Key {
            fingerprint,
            path,
            chosen: is_chosen,
        }
    }
}

/// The key in "Server accepts key: <name> <type> <fingerprint> <flags>":
/// its fingerprint in its exact form, and the name if it is a path (a key
/// of an agent is named by its comment, which is not shown).
fn accepted_key(rest: &str) -> Option<(String, Option<String>)> {
    let words: Vec<&str> = rest.split(' ').collect();
    let at = words.iter().position(|word| is_fingerprint(word))?;
    let fingerprint = words[at].to_owned();
    // The name is everything before the type, which stands before the
    // fingerprint; a path may hold spaces.
    let name = words.get(..at.checked_sub(1)?)?.join(" ");
    let path = (name.starts_with('/') && name.len() <= 1024)
        .then(|| printable(&name))
        .filter(|path| path == &name);
    Some((fingerprint, path))
}

/// `SHA256:` and 43 characters of Base64 without `=`.
pub fn is_fingerprint(word: &str) -> bool {
    word.strip_prefix("SHA256:").is_some_and(|rest| {
        rest.len() == 43
            && rest
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'+' || byte == b'/')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FP: &str = "SHA256:OEaftQOTYgiiV5C8cxFx/Fzjgx0qqRsd3x9irWGayPY";

    #[test]
    fn the_keys_of_the_settings_are_named_by_path_without_the_stand_in() {
        let dump = format!(
            "user dev\nidentityfile {STAND_IN_KEY}\nidentityfile ~/.ssh/id_work\n\
             identityfile /k/two\nidentityfile ~/.ssh/id_work\n"
        );
        assert_eq!(offered_keys(&dump, None), ["~/.ssh/id_work", "/k/two"]);
        assert_eq!(
            offered_keys("identityfile /a\u{1b}[31m\n", None),
            ["/a?[31m"]
        );
        // The chosen key is none of the others, whatever else is named.
        assert_eq!(offered_keys(&dump, Some("/k/two")), ["~/.ssh/id_work"]);
        assert_eq!(
            offered_keys(&dump, Some("/k/tw")),
            ["~/.ssh/id_work", "/k/two"]
        );
    }

    #[test]
    fn the_private_configuration_leaves_out_keys_and_the_host_line_and_no_jump() {
        let dump = "host web\nuser dev\nidentityfile /dev/null\nidentityfile /k\nport 2222\n";
        assert_eq!(private_config(dump).unwrap(), "user dev\nport 2222\n");
        assert_eq!(
            private_config("user dev\nproxyjump bastion\n"),
            Err(OnlyChosenBlocked::JumpInSettings)
        );
        assert!(private_config("user dev\nproxyjump none\n").is_ok());
        assert!(same_but_keys(
            "host a\nuser dev\nport 1\nidentityfile /k\n",
            "port 1\nuser dev\nidentityfile /dev/null\n"
        ));
        assert!(!same_but_keys("user dev\nport 1\n", "user dev\nport 2\n"));
        assert!(!same_but_keys(
            "user dev\nsendenv A\n",
            "user dev\nsendenv A\nsendenv A\n"
        ));
        assert!(!same_but_keys("", ""));
    }

    #[test]
    fn the_log_names_the_key_that_got_in_and_passes_on_what_ssh_would_say() {
        let mut reading = LogReading::default();
        let lines = [
            format!("debug1: Offering public key: /k/chosen ED25519 {FP} explicit\r\n"),
            format!("debug1: Server accepts key: /k/my other ED25519 {FP} explicit\r\n"),
            "Warning: Permanently added '[h]:22' (ED25519) to the list of known hosts.\r\n"
                .to_owned(),
            "Authenticated to h ([127.0.0.1]:22) using \"publickey\".\r\n".to_owned(),
        ];
        let passed: Vec<String> = lines.iter().filter_map(|l| reading.line(l)).collect();
        assert_eq!(
            passed,
            ["Warning: Permanently added '[h]:22' (ED25519) to the list of known hosts.\r\n"]
        );
        assert_eq!(
            reading.accepted(&[PathBuf::from("/k/chosen")]),
            AcceptedKey::Key {
                fingerprint: FP.to_owned(),
                path: Some("/k/my other".to_owned()),
                chosen: false
            }
        );
        assert_eq!(
            reading.accepted(&[PathBuf::from("/k/my other")]),
            AcceptedKey::Key {
                fingerprint: FP.to_owned(),
                path: Some("/k/my other".to_owned()),
                chosen: true
            }
        );
        // A key of an agent is named by its comment: not shown.
        let mut agent = LogReading::default();
        agent.line(&format!(
            "debug1: Server accepts key: me@laptop ED25519 {FP} agent"
        ));
        agent.line("Authenticated to h ([::1]:22) using \"publickey\".");
        assert!(matches!(
            agent.accepted(&[]),
            AcceptedKey::Key {
                path: None,
                chosen: false,
                ..
            }
        ));
        // A password, and nothing said at all.
        let mut password = LogReading::default();
        password.line("Authenticated to h ([::1]:22) using \"password\".");
        assert_eq!(password.accepted(&[]), AcceptedKey::NoKey);
        assert_eq!(LogReading::default().accepted(&[]), AcceptedKey::NotKnown);
        // A fingerprint that is not in its exact form is not taken.
        let mut odd = LogReading::default();
        odd.line("debug1: Server accepts key: /k ED25519 SHA256:short explicit");
        odd.line("Authenticated to h ([::1]:22) using \"publickey\".");
        assert_eq!(odd.accepted(&[]), AcceptedKey::NotKnown);
    }
}
