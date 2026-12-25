//! Whether the entry of an SSH key of Mimir's is the key the vault holds
//! (finding SF-2 of the audit of 25 December 2026; `docs/SPEC.md`,
//! "SSH-Schlüssel", "Der Eintrag wird am Tresor geprüft").
//!
//! The entry of a key (kind `ssh_key`) is a file in the data directory: its
//! name, its kind, the public key line and its fingerprint. Until now it
//! was checked against itself alone. Any process of the user's could put
//! its own public key and fingerprint into that file and leave the name;
//! the page "SSH keys" then offered, under the user's name for the key, the
//! command that appends the planted line to `~/.ssh/authorized_keys` on a
//! host. Mimir's own login failed afterwards (it signs with the seed in the
//! vault), which looked like "the key is not on the host yet".
//!
//! The vault is what nobody else can write. So:
//!
//! - With the vault open the public key is made anew from the secret: from
//!   the seed of a key in the vault, or read from the public part of the
//!   handle of a key on a hardware key. Only where it is the very key of
//!   the entry is the entry [`SshKeyStanding::Checked`]. Another key, or no
//!   secret under this id, is [`SshKeyStanding::NotTheVaultKey`]. That also
//!   holds the kind: a key in the vault has a seed and no handle.
//! - A checked entry is sealed with its content kept (`crate::seal`), so
//!   that with the vault locked later in the run it still reads as checked
//!   while it is exactly what the seal kept.
//! - With the vault locked and no seal read in this run, or no vault at
//!   all, nothing can be said: [`SshKeyStanding::NotCheckable`].
//!
//! Only a checked entry gets a command and a public key line in what the
//! window is told ([`info`]); for the others both are empty, and the
//! fingerprint of an entry that is not the vault's key is not shown as the
//! key's.

use std::sync::Arc;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use mimir_proto::ssh::{SshKeyInfo, SshKeyKind, SshKeyStanding};

use crate::seal::{Reading, Seals};
use crate::secrets::{SecretError, SecretSource, Vault};
use crate::ssh_agent::VaultSigningKey;
use crate::ssh_keys::{
    handle_secret_id, install_command, read_string, KeyEntry, KeyError, KeyKind, KeyStore, KIND,
};
use crate::store::{Entry, Store};

/// The first line of a handle as `ssh-keygen` writes it.
const HANDLE_BEGIN: &str = "-----BEGIN OPENSSH PRIVATE KEY-----"; // gitleaks:allow (the first line of the format, not a key)
/// What the bytes of a handle begin with.
const HANDLE_MAGIC: &[u8] = b"openssh-key-v1\0";
/// How many characters of the Base64 of a handle are read for its public
/// part: 180 bytes. The public part of a key on an authenticator ends
/// before byte 150 (also where the file names a cipher), and what follows
/// up to byte 180 is the length of the private part and its two check
/// numbers; the key handle itself begins after byte 190.
const HANDLE_HEAD_CHARS: usize = 240;

/// How the entry of the key `id` stands against the vault and the seals.
pub(crate) fn standing(
    id: &str,
    entry: &KeyEntry,
    vault: Option<&Vault>,
    seals: &Seals,
) -> SshKeyStanding {
    let Ok(public) = entry.public() else {
        return SshKeyStanding::NotTheVaultKey;
    };
    let Some(vault) = vault else {
        return SshKeyStanding::NotCheckable;
    };
    // A look at the list is no use of the vault: it must not keep it open.
    let quiet = vault.quietly();
    let derived = match entry.kind {
        KeyKind::VaultKey => match VaultSigningKey::load(id, entry, &quiet) {
            Ok(_) => Ok(true),
            Err(KeyError::Secret(failure)) => Err(failure),
            // No seed under this id, or one that makes another key.
            Err(_) => Ok(false),
        },
        KeyKind::HardwareKey { .. } => {
            let Some(secret_id) = handle_secret_id(id) else {
                return SshKeyStanding::NotTheVaultKey;
            };
            match quiet.get(&secret_id) {
                Ok(Some(handle)) => {
                    let head = public_blob_of_handle(handle.expose());
                    return by_handle(head.as_deref(), public.blob(), || by_seal(id, entry, seals));
                }
                Ok(None) => Ok(false),
                Err(failure) => Err(failure),
            }
        }
    };
    match derived {
        Ok(true) => SshKeyStanding::Checked,
        Ok(false) => SshKeyStanding::NotTheVaultKey,
        Err(SecretError::Locked) => by_seal(id, entry, seals),
        Err(_) => SshKeyStanding::NotCheckable,
    }
}

/// The standing of a hardware key by the head of its handle, which the
/// open vault gave: the key of the entry or another one, where the head
/// reads. Where it does not read, the seal decides; and where no seal
/// vouches either, the answer is that the handle could not be read, not
/// that the vault is locked (finding SO-10 of the review of 25 December
/// 2026): opening the vault changes nothing about it.
fn by_handle(
    head: Option<&[u8]>,
    public: &[u8],
    by_seal: impl FnOnce() -> SshKeyStanding,
) -> SshKeyStanding {
    match head {
        Some(blob) if blob == public => SshKeyStanding::Checked,
        Some(_) => SshKeyStanding::NotTheVaultKey,
        None => match by_seal() {
            SshKeyStanding::Checked => SshKeyStanding::Checked,
            _ => SshKeyStanding::HandleNotRead,
        },
    }
}

/// What the seals keep of the entry `id`, as the index reads now or as
/// this run last read it; `None` where there is no seal, none that fits
/// its content, or nothing was read.
fn kept_by_seal(id: &str, seals: &Seals) -> Option<serde_json::Value> {
    match seals.reading() {
        Reading::Open(opened) => opened.kept_of(KIND, id),
        Reading::Withheld(_) => seals
            .remembered_of(KIND)
            .and_then(|kept| kept.into_iter().find(|(known, _)| known == id))
            .map(|(_, kept)| kept),
        Reading::Unsealed | Reading::Held(_) => None,
    }
}

/// The standing of an entry by its seal alone: checked only where the
/// entry is exactly what the seal kept, as the index reads now or as this
/// run last read it.
fn by_seal(id: &str, entry: &KeyEntry, seals: &Seals) -> SshKeyStanding {
    let Ok(content) = serde_json::to_value(entry) else {
        return SshKeyStanding::NotCheckable;
    };
    if kept_by_seal(id, seals).is_some_and(|kept| kept == content) {
        SshKeyStanding::Checked
    } else {
        SshKeyStanding::NotCheckable
    }
}

/// The public key blob in the head of a handle (the private key file of
/// OpenSSH for a key on an authenticator): after the magic, the names of
/// cipher and key derivation with its options, and the count of keys,
/// which is one. Only the head of the file is decoded, and it holds
/// nothing secret ([`HANDLE_HEAD_CHARS`]).
fn public_blob_of_handle(handle: &[u8]) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(handle).ok()?;
    let body = text.trim_start().strip_prefix(HANDLE_BEGIN)?;
    let body = &body[..body.find("-----END")?];
    let mut head: String = body
        .chars()
        .filter(|character| !character.is_ascii_whitespace())
        .take(HANDLE_HEAD_CHARS)
        .collect();
    if !head.is_ascii() {
        return None;
    }
    // Whole groups of four only; a file shorter than the head ends with
    // its padding and is a whole group as it is.
    head.truncate(head.len() - head.len() % 4);
    let bytes = STANDARD.decode(head.as_bytes()).ok()?;
    let mut rest = bytes.strip_prefix(HANDLE_MAGIC)?;
    for _ in ["cipher", "key derivation", "its options"] {
        read_string(&mut rest)?;
    }
    let (count, after) = rest.split_first_chunk::<4>()?;
    if u32::from_be_bytes(*count) != 1 {
        return None;
    }
    rest = after;
    read_string(&mut rest).map(<[u8]>::to_vec)
}

/// Seals the entry of a key as it stands, with its content kept: called
/// where the key was just made, or just checked against the open vault.
/// Where the vault does not take it (a lock in between) nothing is lost:
/// the next list with the vault open checks the entry again and seals it.
pub(crate) fn seal(seals: &Seals, id: &str, entry: &KeyEntry) {
    if let Ok(content) = serde_json::to_value(entry) {
        let _ = seals.seal_written(KIND, id, &content);
    }
}

/// The keys as the window is told of them: each with how it stands, and a
/// command only where it was checked.
///
/// An entry that was checked against the open vault and never had a seal
/// gets one here (a key from before keys were sealed). One that has a seal
/// over something else is not sealed anew (finding SO-11 of the review of
/// 25 December 2026): the key is the vault's, but its name or its comment
/// was changed outside Mimir, so what the seal kept is shown and handed
/// out, with the word that the file says something else.
pub(crate) fn listed(
    store: &Arc<Store>,
    vault: Option<&Vault>,
    seals: &Seals,
) -> Result<Vec<SshKeyInfo>, KeyError> {
    let keys = KeyStore::new(store).list()?;
    let mut infos = Vec::with_capacity(keys.len());
    for key in &keys {
        let Some(value) = key.value.as_ref() else {
            continue;
        };
        let stands = standing(&key.id, value, vault, seals);
        let Reading::Open(opened) = seals.reading() else {
            infos.extend(info(key, stands));
            continue;
        };
        if stands != SshKeyStanding::Checked {
            infos.extend(info(key, stands));
            continue;
        }
        if !opened.has_seal(KIND, &key.id) {
            seal(seals, &key.id, value);
            infos.extend(info(key, stands));
            continue;
        }
        // Sealed: as the seal kept it, where the file says something else
        // and what was sealed is the vault's key as well.
        let content = serde_json::to_value(value).ok();
        let sealed = opened
            .kept_of(KIND, &key.id)
            .filter(|kept| Some(kept) != content.as_ref())
            .and_then(|kept| serde_json::from_value::<KeyEntry>(kept).ok())
            .filter(|sealed| standing(&key.id, sealed, vault, seals) == SshKeyStanding::Checked);
        match sealed {
            Some(sealed) => {
                let shown = Entry {
                    value: Some(sealed),
                    ..key.clone()
                };
                infos.extend(info(&shown, SshKeyStanding::ShownAsSealed));
            }
            None => infos.extend(info(key, stands)),
        }
    }
    Ok(infos)
}

/// A key that was just made, as the window is told of it: held against the
/// vault like every other one, and sealed where it is the vault's. `None`
/// where it is not (the public key `ssh-keygen` left is not the one of the
/// handle, the vault locked in between): the caller takes the key back.
///
/// The moment after making is when the user copies the command, and the
/// public key of a hardware key comes from a file a process of the user's
/// can swap (finding SO-9 of the review of 25 December 2026: such a key
/// was called checked without the derivation).
pub(crate) fn made(made: &Entry<KeyEntry>, vault: &Vault, seals: &Seals) -> Option<SshKeyInfo> {
    let value = made.value.as_ref()?;
    let stands = standing(&made.id, value, Some(vault), seals);
    if stands != SshKeyStanding::Checked {
        return None;
    }
    seal(seals, &made.id, value);
    info(made, stands)
}

/// What the window is told of a key: its public parts and, for a checked
/// one, the command that puts it on a host. `None` for an entry that does
/// not hold together.
pub(crate) fn info(entry: &Entry<KeyEntry>, standing: SshKeyStanding) -> Option<SshKeyInfo> {
    let value = entry.value.as_ref()?;
    let install = install_command(value).ok()?;
    let public = value.public().ok()?;
    let checked = standing.is_offered();
    Some(SshKeyInfo {
        id: entry.id.clone(),
        name: value.name.clone(),
        kind: match value.kind {
            KeyKind::HardwareKey { verify_required } => SshKeyKind::HardwareKey { verify_required },
            KeyKind::VaultKey => SshKeyKind::VaultKey,
        },
        // The fingerprint of an entry that is not the vault's key is not
        // the key's: it is not shown under the key's name.
        fingerprint: if standing == SshKeyStanding::NotTheVaultKey {
            String::new()
        } else {
            value.fingerprint.clone()
        },
        public_key: if checked {
            public.line()
        } else {
            String::new()
        },
        install_command: if checked { install } else { String::new() },
        standing,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh_keys::put_string;

    /// The head of a handle as `ssh-keygen` writes it for a key on an
    /// authenticator, with this public blob; the private part is noise.
    fn handle_with(blob: &[u8]) -> Vec<u8> {
        let mut bytes = HANDLE_MAGIC.to_vec();
        put_string(&mut bytes, b"none");
        put_string(&mut bytes, b"none");
        put_string(&mut bytes, b"");
        bytes.extend_from_slice(&1_u32.to_be_bytes());
        put_string(&mut bytes, blob);
        put_string(&mut bytes, &[7_u8; 200]);
        let encoded = STANDARD.encode(&bytes);
        let mut text = format!("{HANDLE_BEGIN}\n");
        for line in encoded.as_bytes().chunks(70) {
            text.push_str(std::str::from_utf8(line).unwrap());
            text.push('\n');
        }
        text.push_str("-----END OPENSSH PRIVATE KEY-----\n"); // gitleaks:allow (the last line of the format, not a key)
        text.into_bytes()
    }

    /// The blob of a key on an authenticator with this point.
    fn sk_blob(point: u8) -> Vec<u8> {
        let mut blob = Vec::new();
        put_string(&mut blob, b"sk-ssh-ed25519@openssh.com");
        put_string(&mut blob, &[point; 32]);
        put_string(&mut blob, b"ssh:");
        blob
    }

    /// Finding SO-10: a handle whose head does not read was "the vault is
    /// locked or missing", which opening the vault never mends. Fails
    /// where `by_handle` answers `NotCheckable` for it, or lets an
    /// unreadable head pass without a seal.
    #[test]
    fn a_handle_that_does_not_read_says_so_and_only_a_seal_vouches_for_it() {
        let blob = sk_blob(3);
        let locked = || SshKeyStanding::NotCheckable;
        let sealed = || SshKeyStanding::Checked;
        assert_eq!(
            by_handle(Some(blob.as_slice()), &blob, locked),
            SshKeyStanding::Checked
        );
        assert_eq!(
            by_handle(Some(sk_blob(4).as_slice()), &blob, sealed),
            SshKeyStanding::NotTheVaultKey,
            "another key in the handle, whatever a seal says"
        );
        assert_eq!(
            by_handle(None, &blob, locked),
            SshKeyStanding::HandleNotRead
        );
        assert_eq!(by_handle(None, &blob, sealed), SshKeyStanding::Checked);
        assert!(!SshKeyStanding::HandleNotRead.is_offered());
        assert!(SshKeyStanding::ShownAsSealed.is_offered());
    }

    /// Fails where the public part is read from the wrong place of the
    /// handle, or where anything but the head is needed.
    #[test]
    fn the_public_part_of_a_handle_is_read_from_its_head() {
        let blob = sk_blob(3);
        assert_eq!(public_blob_of_handle(&handle_with(&blob)), Some(blob));
        // No handle, another format, two keys.
        assert_eq!(public_blob_of_handle(b"not a handle"), None);
        assert_eq!(
            public_blob_of_handle(format!("{HANDLE_BEGIN}\nAAAA\n-----END").as_bytes()),
            None
        );
        let mut two = HANDLE_MAGIC.to_vec();
        put_string(&mut two, b"none");
        put_string(&mut two, b"none");
        put_string(&mut two, b"");
        two.extend_from_slice(&2_u32.to_be_bytes());
        put_string(&mut two, &sk_blob(3));
        let text = format!("{HANDLE_BEGIN}\n{}\n-----END", STANDARD.encode(&two));
        assert_eq!(public_blob_of_handle(text.as_bytes()), None);
    }
}
