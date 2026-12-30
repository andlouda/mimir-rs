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
//! - **Only a host of the pane.** Which host sent another key is read from
//!   what `ssh` printed, and before the login a jump host can print too. So
//!   the name counts only if it is one `ssh` looks up for the profile of
//!   the pane ([`of_the_pane`]; finding P11 of the fifth review). The
//!   fingerprints of the old keys are computed from the files, that of the
//!   new one from the key `ssh` handed over ([`crate::handed_key`]). Where
//!   it handed over none, the words on the terminal are marked as such, and
//!   behind a jump host they do not count for what comes after it. Either way the
//!   user reads it at the host itself and types its end.
//! - **Mimir's file is Mimir's.** The vault keeps a digest of it under a
//!   seal ([`check_of`]; finding P8). A write of Mimir's seals the new
//!   text only if the text before was as sealed, so that a line planted
//!   there is never sealed on the way; the user can confirm the file as it
//!   stands ([`confirm`]).
//!
//! Everything here reads files and starts `ssh -G`: it runs away from the
//! core's own task.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use mimir_proto::control::RefusalCode;
use mimir_proto::ssh::{HostKeyFingerprint, KnownHostKey, KnownHostsCheck, SshProfile};
use mimir_proto::{ErrorCode, Response};

use crate::audit::{AuditLog, AuditOutcome, AuditSink, HostKeyDetails};
use crate::connect_failure::ChangedKey;
use crate::known_hosts::{self, ListedKey, RemoveError, Report, MAX_ASKED_HOSTS};
use crate::seal::{Reading, Seals, KNOWN_HOSTS_KIND};
use crate::ssh::SshClient;

/// A host and its port, as a profile names them.
pub(crate) type Place = (String, u16);

/// The hosts whose keys `ssh` checks for a profile: the host itself and
/// every one of its jump hosts.
pub(crate) fn places_of(profile: &SshProfile) -> Vec<Place> {
    let jumps = profile
        .jumps
        .iter()
        .map(|jump| (jump.host.clone(), jump.port));
    std::iter::once((profile.host.clone(), profile.port))
        .chain(jumps)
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

/// The id under which the digest of Mimir's own file is sealed.
const OWN_FILE_ID: &str = "own";

/// The digest of the text of Mimir's own file, as it is sealed and shown.
fn digest_of(text: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The text of Mimir's own file against the digest its seal keeps. A file
/// that is not there has the text of an empty one. While the vault is
/// locked, what this run last read under a valid seal counts.
pub(crate) fn check_of(seals: &Seals, text: &str) -> KnownHostsCheck {
    let kept = match seals.reading() {
        // Without a vault nothing is sealed.
        Reading::Unsealed | Reading::Held(_) => return KnownHostsCheck::AsSealed,
        Reading::Open(opened) => opened.kept(KNOWN_HOSTS_KIND),
        Reading::Withheld(_) => match seals.remembered_of(KNOWN_HOSTS_KIND) {
            Some(kept) => kept,
            None => return KnownHostsCheck::NotChecked,
        },
    };
    let sealed = kept
        .iter()
        .find(|(id, _)| id == OWN_FILE_ID)
        .and_then(|(_, value)| value.get("digest")?.as_str());
    match sealed {
        Some(digest) if digest == digest_of(text) => KnownHostsCheck::AsSealed,
        Some(_) => KnownHostsCheck::Differs,
        None if text.trim().is_empty() => KnownHostsCheck::AsSealed,
        None => KnownHostsCheck::NotSealed,
    }
}

/// Mimir's own file as it is now: whether it is as sealed, and its digest
/// if it is there and reads. One that does not read differs.
pub(crate) fn own_file(
    client: Option<&SshClient>,
    seals: &Seals,
) -> (KnownHostsCheck, Option<String>) {
    let Some(own) = client.and_then(|client| client.own_known_hosts.as_deref()) else {
        return (KnownHostsCheck::AsSealed, None);
    };
    match known_hosts::text_of(own) {
        Ok(text) => (
            check_of(seals, text.as_deref().unwrap_or_default()),
            text.as_deref().map(digest_of),
        ),
        Err(()) => (KnownHostsCheck::Differs, None),
    }
}

/// Seals the digest of Mimir's own file. `false` if the vault does not take
/// it.
fn seal_digest(seals: &Seals, digest: &str) -> bool {
    let content = serde_json::json!({ "digest": digest });
    seals.seal_written(KNOWN_HOSTS_KIND, OWN_FILE_ID, &content)
}

/// Mimir wrote its own file: what it wrote is sealed if what stood there
/// before was as sealed. Otherwise the seal stays as it was and the page
/// goes on saying that the file differs. Without the open vault nothing is
/// sealed, and the page asks the user once it is open.
fn written(seals: &Seals, before: &str, after: &str) {
    if check_of(seals, before) == KnownHostsCheck::AsSealed {
        let _ = seal_digest(seals, &digest_of(after));
    }
}

/// Takes over the known hosts of the Go version
/// ([`known_hosts::import_file_checked`]), with the seal over Mimir's file.
pub(crate) fn import(
    old: &Path,
    own: &Path,
    users_files: impl FnOnce(&[(String, u16)]) -> Option<Vec<PathBuf>>,
    seals: &Seals,
) -> Result<Report, known_hosts::ImportError> {
    known_hosts::import_file_told(old, own, users_files, |before, after| {
        written(seals, before, after);
    })
}

/// The user's word that Mimir's own file is right as the page showed it,
/// with this digest: sealed, after the entry of the log. Only with the open
/// vault, and only while the file still says exactly that.
pub(crate) fn confirm(
    client: Option<&SshClient>,
    seals: &Seals,
    digest: &str,
    log: &AuditLog,
) -> Response {
    if !matches!(seals.reading(), Reading::Open(_)) {
        return refused(
            ErrorCode::Locked,
            "the vault is not open: without it nothing can be sealed",
        );
    }
    if own_file(client, seals).1.as_deref() != Some(digest) {
        return refused(
            ErrorCode::Invalid,
            "the file has changed since it was shown; nothing was sealed",
        );
    }
    let entry = crate::vault_lock::vault_entry(crate::access::SEAL_CONFIRMED);
    if log.record(&entry).is_err() {
        return refused(
            ErrorCode::Unavailable,
            "the log cannot be written, so nothing was sealed",
        );
    }
    // The digest the user saw, never one of what stands there by now.
    if seal_digest(seals, digest) {
        Response::Done
    } else {
        refused(ErrorCode::Unavailable, "the vault did not take the seal")
    }
}

fn refused(code: ErrorCode, message: &str) -> Response {
    Response::Error {
        code,
        message: message.to_owned(),
    }
}

/// Whether `name` is one `ssh` looks up when it connects a pane with these
/// places: its host or one of its jump hosts. A name that cannot be found out is
/// none.
fn of_the_pane(client: &SshClient, places: &[Place], name: &str) -> bool {
    places.iter().any(|(host, port)| {
        client
            .known_hosts_dump(host, *port)
            .and_then(|dump| known_hosts::lookup_name(&dump))
            .is_some_and(|looked_up| looked_up == name)
    })
}

/// The answer where `ssh`'s words named a host this pane does not lead to.
fn not_of_the_pane() -> Response {
    refused(
        ErrorCode::Invalid,
        "the host named as changed is none this pane connects to: something on the way may have \
         written these words, so nothing can be removed for it",
    )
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
    seals: &Seals,
) -> Response {
    let own = client.and_then(|client| client.own_known_hosts.as_deref());
    let (mut own_check, mut own_digest) = (KnownHostsCheck::AsSealed, None);
    let mut texts = Texts::default();
    let mut unread = BTreeSet::new();
    let (mut own_keys, mut other_lines) = (Vec::new(), 0);
    if let Some(own) = own {
        match texts.of(own) {
            Ok(Some(text)) => {
                // From the very text the keys are listed from.
                own_check = check_of(seals, text);
                own_digest = Some(digest_of(text));
                let (keys, others) = known_hosts::every_key(text);
                own_keys.extend(keys.into_iter().map(|key| told(own, true, None, key)));
                other_lines = others;
            }
            Ok(None) => own_check = check_of(seals, ""),
            Err(()) => {
                own_check = KnownHostsCheck::Differs;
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
        own_file: own.map(|own| own.to_string_lossy().into()),
        own_check,
        own_digest: own_digest.map(String::into_boxed_str),
        own: own_keys,
        other_lines,
        others,
        unread: unread.into_iter().collect(),
    }
}

/// What is known of the host that sent another key: every entry for it, in
/// each file `ssh` reads, that names another key than the one it sent. Only
/// for a host of the pane ([`of_the_pane`]).
pub(crate) fn changed(
    client: &SshClient,
    home: Option<&Path>,
    places: &[Place],
    changed: &ChangedKey,
) -> Response {
    if !of_the_pane(client, places, &changed.name) {
        return not_of_the_pane();
    }
    let own = client.own_known_hosts.as_deref();
    let mut complete = true;
    let mut files: Vec<PathBuf> = own.map(Path::to_owned).into_iter().collect();
    for place in places {
        match asked(client, home, place) {
            // The files of the other hop say nothing of this host.
            Some((name, _)) if name != changed.name => {}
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
        told_by: changed.told_by,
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
/// sent at the last attempt of the pane, as the core read it from `ssh`,
/// and `places` where that pane leads; `profile` goes into the entries of
/// the log: one before the write, without which nothing is written, and
/// one after it with what came of it.
pub(crate) fn remove(
    client: &SshClient,
    places: &[Place],
    changed: &ChangedKey,
    removal: &Removal,
    profile: &str,
    (log, seals): (&AuditLog, &Seals),
) -> Response {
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
    if !of_the_pane(client, places, &changed.name) {
        return not_of_the_pane();
    }
    let details = HostKeyDetails {
        host: changed.name.clone(),
        line: removal.line,
        old: removal.old.as_str().to_owned(),
        sent: changed.fingerprint.as_str().to_owned(),
    };
    let note = |outcome| {
        log.record_host_key(crate::hook_server::now_ms(), profile, &details, outcome)
            .is_ok()
    };
    // The line has to hold the old key: its fingerprint is computed from
    // the key in the file, under the lock of the write.
    let done = known_hosts::remove_key_told(
        own,
        &changed.name,
        removal.line,
        &removal.old,
        || note(AuditOutcome::Allowed),
        |before, after| written(seals, before, after),
    );
    match done {
        Ok(()) if note(AuditOutcome::Done) => Response::Done,
        Ok(()) => {
            log.missing();
            refused(
                ErrorCode::Unavailable,
                "the old key was removed, but the log could not be written afterwards",
            )
        }
        Err(why) => {
            let code = match why {
                RemoveError::NotAsShown | RemoveError::Pattern => ErrorCode::Invalid,
                RemoveError::OwnFile | RemoveError::NotLogged => ErrorCode::Unavailable,
            };
            // Said in the log only where it holds the entry from before
            // the write: the write failed.
            if why == RemoveError::OwnFile && !note(AuditOutcome::Refused(RefusalCode::Busy)) {
                log.missing();
            }
            refused(code, &why.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seal::MemorySeals;
    use base64::Engine as _;
    use std::os::unix::fs::OpenOptionsExt;

    /// A line of a file of known hosts for `name`, with a key made of this
    /// byte, and its fingerprint. The key belongs to nobody.
    fn line(name: &str, byte: u8) -> (String, HostKeyFingerprint) {
        let mut key = Vec::new();
        for part in [b"ssh-ed25519".as_slice(), &[byte; 32]] {
            key.extend_from_slice(&u32::try_from(part.len()).unwrap().to_be_bytes());
            key.extend_from_slice(part);
        }
        let key = base64::engine::general_purpose::STANDARD.encode(key);
        let text = format!("{name} ssh-ed25519 {key}\n");
        let fingerprint = known_hosts::every_key(&text).0[0].fingerprint.clone();
        (text, fingerprint)
    }

    struct Setup {
        directory: tempfile::TempDir,
        client: SshClient,
        own: PathBuf,
        log: AuditLog,
        place: std::sync::Arc<MemorySeals>,
        seals: Seals,
    }

    /// A client whose `ssh` is a script that says of every host what
    /// `ssh -G` would, and connects to nothing.
    fn setup() -> Setup {
        let directory = tempfile::tempdir().unwrap();
        let program = directory.path().join("ssh");
        let own = directory.path().join("known_hosts");
        // The last word is the host; the port follows `-p`.
        let script = "#!/bin/sh\nport=22\nwhile [ $# -gt 1 ]; do\n\
            [ \"$1\" = -p ] && port=$2\nshift\ndone\n\
            printf 'hostname %s\\nport %s\\n' \"$1\" \"$port\"\n\
            printf 'userknownhostsfile /dev/null\\nglobalknownhostsfile /dev/null\\n'\n";
        {
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o700)
                .open(&program)
                .unwrap();
            file.write_all(script.as_bytes()).unwrap();
        }
        let client = SshClient {
            program,
            own_known_hosts: Some(own.clone()),
            agent: false,
            ..SshClient::for_user(directory.path().to_owned())
        };
        let place = MemorySeals::open();
        Setup {
            log: AuditLog::open(&directory.path().join("log")).unwrap(),
            seals: Seals::new(place.clone()),
            place,
            own,
            client,
            directory,
        }
    }

    fn removal(line: u32, old: &HostKeyFingerprint, sent: &HostKeyFingerprint) -> Removal {
        let end = sent.as_str().len() - HostKeyFingerprint::CHECKED;
        Removal {
            line,
            old: old.clone(),
            sent: sent.clone(),
            typed: sent.as_str()[end..].to_owned(),
        }
    }

    const PROFILE: &str = "0123456789abcdef0123456789abcdef";

    /// Finding P11 of the fifth review: a jump host writes, before the
    /// login, the words `ssh` has for a changed host key, about a host the
    /// pane does not lead to. Nothing is shown for it and nothing can be
    /// removed, whatever the user types.
    ///
    /// On the old code the name was taken as it stood in the words: the
    /// page showed the old key of the other host, and the removal went
    /// through.
    #[test]
    fn a_changed_key_of_a_host_the_pane_does_not_lead_to_is_refused() {
        let setup = setup();
        let (text, old) = line("bank.example", 1);
        std::fs::write(&setup.own, &text).unwrap();
        let (_, sent) = line("bank.example", 2);
        let made_up = ChangedKey {
            name: "bank.example".to_owned(),
            fingerprint: sent.clone(),
            told_by: mimir_proto::ssh::KeyToldBy::Terminal,
        };
        for places in [
            vec![("build.example".to_owned(), 22)],
            vec![
                ("build.example".to_owned(), 22),
                ("jump.example".to_owned(), 22),
            ],
            // The same name at another port is another host for `ssh`.
            vec![("bank.example".to_owned(), 2222)],
        ] {
            let shown = super::changed(&setup.client, None, &places, &made_up);
            assert_eq!(shown, not_of_the_pane(), "{places:?}");
            let removed = remove(
                &setup.client,
                &places,
                &made_up,
                &removal(1, &old, &sent),
                PROFILE,
                (&setup.log, &setup.seals),
            );
            assert_eq!(removed, not_of_the_pane(), "{places:?}");
            assert_eq!(std::fs::read_to_string(&setup.own).unwrap(), text);
        }
        assert!(setup.log.recent(10).unwrap().entries.is_empty());
    }

    /// The host of the pane and its jump host are both the pane's. The log
    /// says before the write what is to go and afterwards that it went,
    /// each with host, line and both fingerprints.
    #[test]
    fn a_key_of_the_panes_own_host_goes_and_the_log_says_so_before_and_after() {
        let setup = setup();
        let (text, old) = line("[jump.example]:2222", 1);
        std::fs::write(&setup.own, format!("# mine\n{text}")).unwrap();
        let (_, sent) = line("x", 2);
        let changed = ChangedKey {
            name: "[jump.example]:2222".to_owned(),
            fingerprint: sent.clone(),
            told_by: mimir_proto::ssh::KeyToldBy::Terminal,
        };
        let places = [
            ("build.example".to_owned(), 22),
            ("jump.example".to_owned(), 2222),
        ];
        let Response::ChangedHostKey { old: listed, .. } =
            super::changed(&setup.client, None, &places, &changed)
        else {
            panic!("shown");
        };
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].fingerprint, old);
        let removed = remove(
            &setup.client,
            &places,
            &changed,
            &removal(2, &old, &sent),
            PROFILE,
            (&setup.log, &setup.seals),
        );
        assert_eq!(removed, Response::Done);
        assert_eq!(std::fs::read_to_string(&setup.own).unwrap(), "# mine\n");
        let entries = setup.log.recent(10).unwrap().entries;
        let expected = HostKeyDetails {
            host: "[jump.example]:2222".to_owned(),
            line: 2,
            old: old.as_str().to_owned(),
            sent: sent.as_str().to_owned(),
        };
        let told: Vec<_> = entries
            .iter()
            .map(|entry| (entry.outcome.clone(), entry.host_key.clone()))
            .collect();
        assert_eq!(
            told,
            [
                (crate::audit::ReadOutcome::Allowed, Some(expected.clone())),
                (crate::audit::ReadOutcome::Done, Some(expected)),
            ]
        );
    }

    /// Finding P8 of the fifth review: a key planted in Mimir's own file
    /// keeps `ssh` from asking about the host it is for. The vault keeps a
    /// digest of the file, and the file is said to differ, also after a
    /// write of Mimir's own beside the planted line, until the user
    /// confirms it as it was shown.
    ///
    /// By mutation: with `written` sealing whatever stood there before, the
    /// planted line is sealed by the next removal.
    #[test]
    fn a_line_planted_in_mimirs_file_shows_until_the_user_confirms_it() {
        let setup = setup();
        let state = || own_file(Some(&setup.client), &setup.seals);
        assert_eq!(state(), (KnownHostsCheck::AsSealed, None));
        // Mimir writes: sealed.
        let old = setup.directory.path().join("old");
        let (first, first_print) = line("build.example", 1);
        let (second, _) = line("web.example", 2);
        std::fs::write(&old, format!("{first}{second}")).unwrap();
        import(&old, &setup.own, |_| Some(Vec::new()), &setup.seals).unwrap();
        assert_eq!(state().0, KnownHostsCheck::AsSealed);

        let (planted, _) = line("evil.example", 3);
        let mut text = std::fs::read_to_string(&setup.own).unwrap();
        text.push_str(&planted);
        std::fs::write(&setup.own, &text).unwrap();
        assert_eq!(state().0, KnownHostsCheck::Differs);
        // Locked, what this run read still says so.
        setup.place.lock();
        assert_eq!(state().0, KnownHostsCheck::Differs);
        // A run that never saw the vault open cannot say.
        let fresh = Seals::new(setup.place.clone());
        assert_eq!(
            own_file(Some(&setup.client), &fresh).0,
            KnownHostsCheck::NotChecked
        );
        setup.place.unlock();

        // Mimir's own write beside the planted line does not seal it.
        let (_, sent) = line("x", 4);
        let changed = ChangedKey {
            name: "build.example".to_owned(),
            fingerprint: sent.clone(),
            told_by: mimir_proto::ssh::KeyToldBy::Terminal,
        };
        let removed = remove(
            &setup.client,
            &[("build.example".to_owned(), 22)],
            &changed,
            &removal(1, &first_print, &sent),
            PROFILE,
            (&setup.log, &setup.seals),
        );
        assert_eq!(removed, Response::Done);
        assert_eq!(state().0, KnownHostsCheck::Differs);

        // The user confirms what was shown, and nothing else.
        let shown = state().1.expect("a file");
        let mut more = std::fs::read_to_string(&setup.own).unwrap();
        more.push('\n');
        std::fs::write(&setup.own, &more).unwrap();
        let late = confirm(Some(&setup.client), &setup.seals, &shown, &setup.log);
        assert!(matches!(late, Response::Error { .. }), "{late:?}");
        assert_eq!(state().0, KnownHostsCheck::Differs);
        let now = state().1.expect("a file");
        assert_eq!(
            confirm(Some(&setup.client), &setup.seals, &now, &setup.log),
            Response::Done
        );
        assert_eq!(state().0, KnownHostsCheck::AsSealed);
        setup.place.lock();
        let locked = confirm(Some(&setup.client), &setup.seals, &now, &setup.log);
        assert!(matches!(
            locked,
            Response::Error {
                code: ErrorCode::Locked,
                ..
            }
        ));
    }
}
