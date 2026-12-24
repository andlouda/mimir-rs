//! Why a pane did not get its connection to the host, from what `ssh`
//! printed while it tried (`docs/SPEC.md`, "SSH und Persistenz", "Wenn die
//! Verbindung nicht zustande kommt").
//!
//! Only the step that makes the connection is read: `ssh -N`, which runs
//! nothing on the host and ends with code 0 once the login is done. What a
//! shell or a session prints after the login never comes here. Before the
//! login the host can only send its greeting (`Banner`), and `ssh` always
//! writes a line of its own after that: the last line decides, and lines
//! before it only add to a refused login or a changed host key.
//!
//! The output is terminal data. It is only matched against fixed patterns
//! to choose one of Mimir's fixed answers; nothing of it is taken over but
//! a fingerprint in its exact form.

use std::ffi::OsStr;
use std::os::unix::fs::FileTypeExt;
use std::path::Path;

use mimir_proto::ssh::{
    AuthMethod, ConnectFailure, HostKeyFingerprint, KeyFileProblem, KeyToldBy, SshAuth,
};
use mimir_proto::Exit;

/// The most bytes of the end of the output that are read.
pub const MAX_READ: usize = 64 * 1024;

/// Why the connection was not made, from the output of the step that made
/// it and how that step ended. `None` if it ended with code 0: then the
/// login was done, whatever was printed. `way` is how the profile logs in.
pub fn classify(output: &[u8], exit: Exit, way: SshAuth) -> Option<ConnectFailure> {
    if exit == Exit::Code(0) {
        return None;
    }
    let lines = lines(output);
    let Some((last, before)) = lines.split_last() else {
        return Some(ConnectFailure::Other);
    };
    let last = last.as_str();
    let previous = before.last().map(String::as_str);
    if last == "Host key verification failed." {
        return Some(host_key(before));
    }
    if let Some(methods) = permission_denied(last) {
        return Some(login_refused(before, methods, way));
    }
    if last.starts_with("Disconnected from ")
        && previous.is_some_and(|line| line.ends_with(": Too many authentication failures"))
    {
        return Some(login_refused(before, Vec::new(), way));
    }
    if last
        .strip_prefix("ssh: Could not resolve hostname ")
        .is_some_and(|rest| rest.contains(": "))
    {
        return Some(ConnectFailure::NameUnknown);
    }
    if let Some(rest) = last.strip_prefix("ssh: connect to host ") {
        let reason = rest.rsplit_once(": ").map_or("", |(_, reason)| reason);
        return Some(match reason {
            "Connection refused" => ConnectFailure::PortClosed,
            "Connection timed out" | "Operation timed out" => ConnectFailure::NoAnswer,
            "No route to host" | "Network is unreachable" => ConnectFailure::NoRoute,
            _ => ConnectFailure::Other,
        });
    }
    const BANNER_TIMEOUT: &str = "Connection timed out during banner exchange";
    let timed_out = last.starts_with("Connection to ") && last.ends_with(" timed out");
    if last == BANNER_TIMEOUT || (timed_out && previous == Some(BANNER_TIMEOUT)) {
        return Some(ConnectFailure::NoAnswer);
    }
    Some(ConnectFailure::Other)
}

/// A host key that changed at one of so many jump hosts, where
/// [`classify`] found nothing: the `ssh` to that hop said so and ended, and
/// after it each `ssh` further on said that its connection was closed, one
/// that has no address (`UNKNOWN port 65535`). `None` for anything else. Which
/// hop it was is not read here: the words may be another's
/// (`crate::handed_key`).
pub fn changed_at_a_hop(output: &[u8], hops: usize) -> Option<ConnectFailure> {
    let lines = lines(output);
    let closed = |line: &&String| {
        line.starts_with("kex_exchange_identification: ") || line.contains("UNKNOWN port 65535")
    };
    // At most two lines for each `ssh` that stood behind the hop.
    let after = lines.iter().rev().take(2 * hops).take_while(closed).count();
    let (last, before) = lines[..lines.len() - after].split_last()?;
    if last != "Host key verification failed." {
        return None;
    }
    Some(host_key(before)).filter(|said| matches!(said, ConnectFailure::HostKeyChanged { .. }))
}

/// A refused login through the agent where there is no agent says so.
/// Every other failure stays as it is. `missing`: see [`agent_missing`].
pub fn without_agent(failure: ConnectFailure, missing: bool) -> ConnectFailure {
    match failure {
        ConnectFailure::LoginRefused {
            way: SshAuth::Agent,
            ..
        } if missing => ConnectFailure::NoAgent,
        other => other,
    }
}

/// Whether no agent can be reached at `socket` (the value of
/// `SSH_AUTH_SOCK`): it is not set, empty, or names no socket. Only looked
/// at; nothing connects to it.
pub fn agent_missing(socket: Option<&OsStr>) -> bool {
    let Some(socket) = socket.filter(|socket| !socket.is_empty()) else {
        return true;
    };
    !std::fs::metadata(Path::new(socket)).is_ok_and(|found| found.file_type().is_socket())
}

/// The lines of the end of the output, without colours, control
/// characters and blanks at their edges; empty lines left out.
fn lines(output: &[u8]) -> Vec<String> {
    let start = output.len().saturating_sub(MAX_READ);
    let text = String::from_utf8_lossy(&output[start..]);
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\n' => lines.push(std::mem::take(&mut line)),
            '\x1b' => match characters.next() {
                // A control sequence: up to its final byte.
                Some('[') => {
                    for next in characters.by_ref() {
                        if ('\x40'..='\x7e').contains(&next) {
                            break;
                        }
                    }
                }
                // An operating system command: up to BEL or ESC \.
                Some(']' | 'P' | '_' | '^' | 'X') => {
                    while let Some(next) = characters.next() {
                        if next == '\x07' {
                            break;
                        }
                        if next == '\x1b' {
                            characters.next_if_eq(&'\\');
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\t' => line.push(' '),
            character if mimir_proto::hidden::is_hidden(character) => {}
            character => line.push(character),
        }
    }
    lines.push(line);
    lines
        .into_iter()
        .map(|line| line.trim().to_owned())
        .filter(|line| !line.is_empty())
        .collect()
}

/// The ways named in `… Permission denied (…).`, as far as Mimir knows
/// them; `None` if the line is no such line.
fn permission_denied(line: &str) -> Option<Vec<AuthMethod>> {
    const START: &str = "Permission denied (";
    let at = line.find(START)?;
    // Nothing or `user@host: ` before it.
    if at != 0 && !line[..at].ends_with(": ") {
        return None;
    }
    let list = line[at + START.len()..].strip_suffix(").")?;
    let mut methods = Vec::new();
    for method in list.split(',').filter_map(AuthMethod::from_name) {
        if !methods.contains(&method) {
            methods.push(method);
        }
    }
    Some(methods)
}

/// A refused login, or what made it fail where `ssh` said it before:
/// a hardware key, then the key file.
fn login_refused(before: &[String], methods: Vec<AuthMethod>, way: SshAuth) -> ConnectFailure {
    if let Some(not_found) = before
        .iter()
        .rev()
        .find_map(|line| hardware_key(line.as_str()))
    {
        return ConnectFailure::HardwareKey { not_found };
    }
    if let Some(problem) = before.iter().rev().find_map(|line| key_file(line.as_str())) {
        return ConnectFailure::KeyFile { problem };
    }
    ConnectFailure::LoginRefused { methods, way }
}

/// For a line in which a hardware key did not sign: whether it was not
/// found at all.
fn hardware_key(line: &str) -> Option<bool> {
    let rest = line.strip_prefix("sign_and_send_pubkey: signing failed for ")?;
    let kind = rest.split(' ').next()?;
    let hardware = matches!(
        kind,
        "ECDSA-SK" | "ED25519-SK" | "ECDSA-SK-CERT" | "ED25519-SK-CERT"
    );
    hardware.then(|| rest.ends_with(": device not found"))
}

/// For a line in which `ssh` could not use a key file: what is wrong with
/// it. A wrong passphrase is none: that is a refused login.
fn key_file(line: &str) -> Option<KeyFileProblem> {
    if let Some(rest) = line.strip_prefix("Warning: Identity file ") {
        let (_, reason) = rest.rsplit_once(" not accessible: ")?;
        return Some(match reason.trim_end_matches('.') {
            "No such file or directory" => KeyFileProblem::Missing,
            _ => KeyFileProblem::NotReadable,
        });
    }
    let rest = line.strip_prefix("Load key \"")?;
    let (_, reason) = rest.rsplit_once("\": ")?;
    match reason {
        "No such file or directory" => Some(KeyFileProblem::Missing),
        "Permission denied" => Some(KeyFileProblem::NotReadable),
        "bad permissions" => Some(KeyFileProblem::TooOpen),
        "invalid format" | "error in libcrypto" | "unknown or unsupported key type" => {
            Some(KeyFileProblem::NotAKey)
        }
        _ => None,
    }
}

/// A host key that was refused: changed, with the fingerprint of the last
/// block that says so, or else something Mimir has no words for.
fn host_key(before: &[String]) -> ConnectFailure {
    match changed_block(before) {
        Some(block) => ConnectFailure::HostKeyChanged {
            fingerprint: sent_fingerprint(block),
            told_by: KeyToldBy::Terminal,
            hop: None,
        },
        None => ConnectFailure::Other,
    }
}

/// The last block that says that a host key has changed, from its first
/// line on.
fn changed_block(lines: &[String]) -> Option<&[String]> {
    let start = lines
        .iter()
        .rposition(|line| line.contains("REMOTE HOST IDENTIFICATION HAS CHANGED"))?;
    Some(&lines[start..])
}

/// The fingerprint such a block names in its exact form.
fn sent_fingerprint(block: &[String]) -> Option<HostKeyFingerprint> {
    let at = block
        .iter()
        .position(|line| line.ends_with(" key sent by the remote host is"))?;
    let line = block.get(at + 1)?.trim();
    HostKeyFingerprint::parse(line.strip_suffix('.').unwrap_or(line))
}

/// The key a host sent in the place of the known one, and which host that
/// was: what the core holds the user's word on the page "Known hosts"
/// against (`docs/SPEC.md`, "Seite 'Bekannte Hosts' und ein geänderter
/// Host-Schlüssel").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedKey {
    /// The host as `ssh` looks it up in the files of known hosts
    /// (`crate::known_hosts::known_name`).
    pub name: String,
    pub fingerprint: HostKeyFingerprint,
    /// Whether Mimir computed the fingerprint from the key `ssh` handed
    /// over (`crate::handed_key`), or the terminal says it.
    pub told_by: KeyToldBy,
}

/// Which host sent which key, from the output [`classify`] reads as a
/// changed host key. `None` where the last block names either not in the
/// exact form.
pub fn changed_key(output: &[u8]) -> Option<ChangedKey> {
    const CHANGED: &str = " has changed and you have requested strict checking.";
    let lines = lines(output);
    let block = changed_block(&lines)?;
    let fingerprint = sent_fingerprint(block)?;
    // Older versions name the kind of the key first ("RSA host key for").
    let name = block.iter().rev().find_map(|line| {
        let said = line.strip_suffix(CHANGED)?;
        said.strip_prefix("Host key for ")
            .or_else(|| said.split_once(" host key for ").map(|(_, name)| name))
    })?;
    Some(ChangedKey {
        name: crate::known_hosts::known_name(name)?,
        fingerprint,
        told_by: KeyToldBy::Terminal,
    })
}
