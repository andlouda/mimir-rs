//! The known hosts as the page "Known hosts" shows them, and the guided way
//! out of a changed host key (`docs/SPEC.md`, "Seite 'Bekannte Hosts' und
//! ein geänderter Host-Schlüssel"; owner's decision D12).
//!
//! - **Only looked at.** Which files `ssh` reads for a host is asked of
//!   `ssh -G`, which connects to nothing. The files of the user and the
//!   system are read and never written.
//! - **One entry of Mimir's own file** can be removed, by the user in the
//!   window alone ([`remove`]): only while the host has sent, at the last
//!   attempt of that pane, the very key the user was shown
//!   ([`crate::connect_failure::changed_key`]), with the end of its
//!   fingerprint typed as read at the host itself, and only if the line
//!   still holds the old key that was shown
//!   ([`crate::known_hosts::remove_key`]).
//! - **No key is accepted here.** `ssh` asks about the new one in the pane
//!   of the next connection, with the fingerprint of that connection.
//!
//! Everything here reads files and starts `ssh -G`: it runs away from the
//! core's own task.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use mimir_proto::ssh::{HostKeyFingerprint, KnownHostKey, SshProfile};
use mimir_proto::{ErrorCode, Response};

use crate::audit::{AuditEntry, AuditLog, AuditOutcome, AuditSink, HOST_KEY_ACTIONS, USER};
use crate::connect_failure::ChangedKey;
use crate::known_hosts::{self, ListedKey, RemoveError, MAX_ASKED_HOSTS};
use crate::ssh::SshClient;

/// A host and its port, as a profile names them.
pub(crate) type Place = (String, u16);

/// The hosts whose keys `ssh` checks for a profile: the host itself and its
/// jump host.
pub(crate) fn places_of(profile: &SshProfile) -> Vec<Place> {
    let jump = profile
        .jump
        .as_ref()
        .map(|jump| (jump.host.clone(), jump.port));
    std::iter::once((profile.host.clone(), profile.port))
        .chain(jump)
        .collect()
}

/// How `ssh` looks this host up and which files of known hosts it reads for
/// it; `None` if that cannot be said.
fn asked(client: &SshClient, home: Option<&Path>, place: &Place) -> Option<(String, Vec<PathBuf>)> {
    let dump = client.known_hosts_dump(&place.0, place.1)?;
    Some((
        known_hosts::lookup_name(&dump)?,
        known_hosts::files_named(&dump, home)?,
    ))
}

/// The files read so far, each once: `Ok(None)` for one that is not there.
#[derive(Default)]
struct Texts(HashMap<PathBuf, Result<Option<String>, ()>>);

impl Texts {
    fn of(&mut self, file: &Path) -> &Result<Option<String>, ()> {
        self.0
            .entry(file.to_owned())
            .or_insert_with(|| known_hosts::text_of(file))
    }
}

fn told(file: &Path, own: bool, host: Option<&str>, key: ListedKey) -> KnownHostKey {
    KnownHostKey {
        file: file.to_string_lossy().into_owned(),
        own,
        line: key.line,
        names: key.names,
        host: host.map(str::to_owned),
        kind: key.kind,
        fingerprint: key.fingerprint,
    }
}

/// Every key of Mimir's own file, and what the other files `ssh` reads have
/// for these hosts.
pub(crate) fn view(
    client: Option<&SshClient>,
    home: Option<&Path>,
    places: impl IntoIterator<Item = Place>,
) -> Response {
    let own = client.and_then(|client| client.own_known_hosts.as_deref());
    let mut texts = Texts::default();
    let mut unread = BTreeSet::new();
    let (mut own_keys, mut other_lines) = (Vec::new(), 0);
    if let Some(own) = own {
        match texts.of(own) {
            Ok(Some(text)) => {
                let (keys, others) = known_hosts::every_key(text);
                own_keys.extend(keys.into_iter().map(|key| told(own, true, None, key)));
                other_lines = others;
            }
            Ok(None) => {}
            Err(()) => {
                unread.insert(own.to_string_lossy().into_owned());
            }
        }
    }
    let mut others: Vec<KnownHostKey> = Vec::new();
    let places: BTreeSet<Place> = places.into_iter().collect();
    for (asked_before, place) in places.iter().enumerate() {
        let named = client
            .filter(|_| asked_before < MAX_ASKED_HOSTS)
            .and_then(|client| asked(client, home, place));
        let Some((name, files)) = named else {
            unread.insert(place.0.clone());
            continue;
        };
        for file in files.iter().filter(|file| Some(file.as_path()) != own) {
            match texts.of(file) {
                Ok(Some(text)) => {
                    for key in known_hosts::keys_for(text, &name) {
                        let key = told(file, false, Some(&name), key);
                        // Two profiles may lead to the same host.
                        if !others.contains(&key) {
                            others.push(key);
                        }
                    }
                }
                Ok(None) => {}
                Err(()) => {
                    unread.insert(file.to_string_lossy().into_owned());
                }
            }
        }
    }
    Response::KnownHosts {
        own_file: own.map(|own| own.to_string_lossy().into_owned()),
        own: own_keys,
        other_lines,
        others,
        unread: unread.into_iter().collect(),
    }
}

/// What is known of the host that sent another key: every entry for it, in
/// each file `ssh` reads, that names another key than the one it sent.
pub(crate) fn changed(
    client: &SshClient,
    home: Option<&Path>,
    places: &[Place],
    changed: &ChangedKey,
) -> Response {
    let own = client.own_known_hosts.as_deref();
    let mut complete = true;
    let mut files: Vec<PathBuf> = own.map(Path::to_owned).into_iter().collect();
    for place in places {
        match asked(client, home, place) {
            // The files of the other hop say nothing of this host.
            Some((name, _)) if name != changed.name && places.len() > 1 => {}
            Some((_, named)) => {
                for file in named {
                    if !files.contains(&file) {
                        files.push(file);
                    }
                }
            }
            None => complete = false,
        }
    }
    let mut texts = Texts::default();
    let mut old = Vec::new();
    for file in &files {
        match texts.of(file) {
            Ok(Some(text)) => old.extend(
                known_hosts::keys_for(text, &changed.name)
                    .into_iter()
                    .filter(|key| key.fingerprint != changed.fingerprint)
                    .map(|key| {
                        let own = Some(file.as_path()) == own;
                        told(file, own, Some(&changed.name), key)
                    }),
            ),
            Ok(None) => {}
            Err(()) => complete = false,
        }
    }
    Response::ChangedHostKey {
        host: changed.name.clone(),
        sent: changed.fingerprint.clone(),
        old,
        complete,
    }
}

/// What the user asks to be removed, as the window showed it and as the
/// user typed it.
pub(crate) struct Removal {
    pub line: u32,
    pub old: HostKeyFingerprint,
    pub sent: HostKeyFingerprint,
    pub typed: String,
}

/// Removes one old key from Mimir's own file. `changed` is what the host
/// sent at the last attempt of the pane, as the core read it from `ssh`;
/// `profile` goes into the entry of the log.
pub(crate) fn remove(
    client: &SshClient,
    changed: &ChangedKey,
    removal: &Removal,
    profile: &str,
    log: &AuditLog,
) -> Response {
    let refused = |code, message: &str| Response::Error {
        code,
        message: message.to_owned(),
    };
    let Some(own) = client.own_known_hosts.as_deref() else {
        return refused(
            ErrorCode::Unavailable,
            "the core has no file of known hosts of its own",
        );
    };
    if changed.fingerprint != removal.sent {
        return refused(
            ErrorCode::Invalid,
            "the host has sent another key since; nothing was removed",
        );
    }
    if removal.old == removal.sent {
        return refused(ErrorCode::Invalid, "this is the key the host sent");
    }
    if !changed.fingerprint.is_confirmed_by(&removal.typed) {
        return refused(
            ErrorCode::Invalid,
            "what was typed is not the end of the fingerprint; nothing was removed",
        );
    }
    let entry = AuditEntry {
        time: crate::hook_server::now_ms(),
        role: USER,
        client: crate::access::WINDOW.to_owned(),
        tool: HOST_KEY_ACTIONS[0],
        level: None,
        pane: None,
        profile: Some(profile.to_owned()),
        key: None,
        size: None,
        address: None,
        allowed_by: None,
        named: false,
        outcome: AuditOutcome::Done,
        local_port: None,
        remote_port: None,
        ssh_key: None,
    };
    let done = known_hosts::remove_key(own, &changed.name, removal.line, &removal.old, || {
        log.record(&entry).is_ok()
    });
    match done {
        Ok(()) => Response::Done,
        Err(why) => {
            let code = match why {
                RemoveError::NotAsShown | RemoveError::Pattern => ErrorCode::Invalid,
                RemoveError::OwnFile | RemoveError::NotLogged => ErrorCode::Unavailable,
            };
            refused(code, &why.to_string())
        }
    }
}
