//! The login with an SSH key of Mimir's (`docs/SPEC.md`, "SSH-Schlüssel:
//! auf dem Hardware-Schlüssel und im Tresor"), for the `ssh` that makes the
//! shared connection of a host and for nothing else.
//!
//! The core makes a [`KeyLogin`] for a pane whose profile logs in with a
//! key of Mimir's. When that pane makes the connection (`SshHost`), the
//! login is prepared ([`KeyLogin::prepare`]):
//!
//! - a key in the vault: the user's own SSH settings must not forward the
//!   agent to the host (`ssh -G`, `crate::ssh_keys::config_forwards_agent`),
//!   unless the profile's switch says to go ahead all the same; the seed
//!   comes out of the vault into Mimir's agent for this one login
//!   ([`AgentForLogin`]), which answers only the `ssh` it was given to;
//! - a key on a hardware key: the handle comes out of the vault into a
//!   file of its own for this one login ([`HandleFile`]).
//!
//! A locked vault is said to the window as for the password helper
//! (`Event::LoginWantsVault`) and waited for; nothing falls back to another
//! way. Every use of a key is in the log of the logins before `ssh` gets
//! it (`login_key_used`, the key and the profile); if that cannot be
//! written, the key is not used. What [`KeyLogin::prepare`] gives back
//! ([`KeyHeld`]) goes when it is dropped: as soon as the connection stands
//! or `ssh` has ended.

use std::ffi::OsString;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use mimir_proto::ssh::{KeyLoginProblem, SshKeyInfo, SshKeyKind, SshLogin};
use mimir_proto::{Event, PaneId};
use tokio::sync::mpsc;

use crate::audit::{AuditEntry, AuditLog, AuditOutcome, AuditSink, LOGIN, LOGIN_CLIENT};
use crate::hook_server::now_ms;
use crate::secrets::{Secret, SecretError, SecretSource, Vault};
use crate::ssh_agent::{AgentForLogin, SshProcess, VaultSigningKey};
use crate::ssh_keys::{
    handle_secret_id, install_command, HandleFile, KeyEntry, KeyError, KeyKind, KeyStore,
    RuntimeDir,
};
use crate::store::{Entry, Store};

/// How often a login that waits for the vault looks whether it is open.
const VAULT_LOOK: Duration = Duration::from_millis(100);

/// What a login with a key of Mimir's needs, made by the core for one pane.
pub(crate) struct KeyLogin {
    profile: String,
    pane: PaneId,
    /// [`SshLogin::HardwareKey`] or [`SshLogin::VaultKey`].
    login: SshLogin,
    store: Option<Arc<Store>>,
    vault: Option<Arc<Vault>>,
    runtime: Option<RuntimeDir>,
    log: Option<Arc<AuditLog>>,
    events: mpsc::Sender<Event>,
    patience: Duration,
    vouch: Option<crate::profiles::Vouch>,
    /// Why the last preparation did not go, for the window.
    failure: Mutex<Option<KeyLoginProblem>>,
}

/// What the core hands a [`KeyLogin`]: the places of the run.
pub(crate) struct KeyPlaces {
    pub(crate) store: Option<Arc<Store>>,
    pub(crate) vault: Option<Arc<Vault>>,
    pub(crate) runtime: Option<RuntimeDir>,
    pub(crate) log: Option<Arc<AuditLog>>,
    pub(crate) events: mpsc::Sender<Event>,
    pub(crate) patience: Duration,
    /// What vouches for the profile when its key is to be handed out;
    /// without one the key is not.
    pub(crate) vouch: Option<crate::profiles::Vouch>,
}

/// What the `ssh` of one login holds on to. Everything of it goes when
/// this is dropped: the file of the handle, or the agent with its socket
/// and its key.
pub(crate) enum KeyHeld {
    Handle(HandleFile),
    Agent {
        agent: AgentForLogin,
        ssh: SshProcess,
    },
}

impl KeyHeld {
    /// What `ssh` gets on its command line, before everything else: `ssh`
    /// takes the first value it is given for an option.
    pub(crate) fn ssh_arguments(&self) -> Vec<OsString> {
        match self {
            Self::Handle(handle) => handle.ssh_arguments(),
            Self::Agent { agent, .. } => agent.ssh_arguments(),
        }
    }

    /// Names the `ssh` the login was given to: only that process itself
    /// gets an answer of the agent, none of its children.
    pub(crate) fn bind(&self, ssh: u32) {
        if let Self::Agent { ssh: process, .. } = self {
            process.bind(ssh);
        }
    }
}

impl KeyLogin {
    /// A login of `profile` in `pane` the way `login` says; `None` for a
    /// way without a key of Mimir's.
    pub(crate) fn new(
        profile: &str,
        pane: PaneId,
        login: &SshLogin,
        places: KeyPlaces,
    ) -> Option<Self> {
        login.key()?;
        Some(Self {
            profile: profile.to_owned(),
            pane,
            login: login.clone(),
            store: places.store,
            vault: places.vault,
            runtime: places.runtime,
            log: places.log,
            events: places.events,
            patience: places.patience,
            vouch: places.vouch,
            failure: Mutex::new(None),
        })
    }

    /// Whether the user's own SSH settings have to be asked whether they
    /// forward the agent: for a key in the vault, unless the profile says
    /// to go ahead all the same.
    pub(crate) fn wants_forward_check(&self) -> bool {
        matches!(
            self.login,
            SshLogin::VaultKey {
                ignore_forward_agent: false,
                ..
            }
        )
    }

    /// Why the last preparation did not go, if it did not.
    pub(crate) fn failure(&self) -> Option<KeyLoginProblem> {
        *self.failure.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn fail(&self, problem: KeyLoginProblem) -> KeyLoginProblem {
        *self.failure.lock().unwrap_or_else(PoisonError::into_inner) = Some(problem);
        problem
    }

    /// Makes ready what `ssh` needs to log in with the key. `forwards` is
    /// what `ssh -G` said of the agent for this host: `Some(true)` if the
    /// user's settings forward it, `None` where that could not be asked
    /// (then it counts as forwarding: not known is not allowed). It is
    /// looked at only where [`KeyLogin::wants_forward_check`].
    pub(crate) async fn prepare(&self, forwards: Option<bool>) -> Result<KeyHeld, KeyLoginProblem> {
        if self.wants_forward_check() && forwards != Some(false) {
            return Err(self.fail(KeyLoginProblem::AgentForwarded));
        }
        let Some(key) = self.login.key().map(str::to_owned) else {
            return Err(self.fail(KeyLoginProblem::KeyGone));
        };
        let runtime = self
            .runtime
            .clone()
            .ok_or_else(|| self.fail(KeyLoginProblem::NoPlace))?;
        let store = self
            .store
            .clone()
            .ok_or_else(|| self.fail(KeyLoginProblem::KeyGone))?;
        let vault = self
            .vault
            .clone()
            .ok_or_else(|| self.fail(KeyLoginProblem::NoVault))?;
        let log = self
            .log
            .clone()
            .ok_or_else(|| self.fail(KeyLoginProblem::NotRecorded))?;
        let hardware = matches!(self.login, SshLogin::HardwareKey { .. });
        let material = self.material(&key, hardware, &store, &vault).await?;
        // The vault is open now: the profile vouches for the key as it
        // stands, or the key is not used.
        let vouch = self.vouch.clone();
        let holds = tokio::task::spawn_blocking(move || {
            vouch.as_ref().is_some_and(crate::profiles::Vouch::holds)
        })
        .await
        .unwrap_or(false);
        if !holds {
            drop(material);
            return Err(self.fail(KeyLoginProblem::ProfileUnconfirmed));
        }
        let held = match material {
            Material::Handle(handle) => HandleFile::write(&runtime, &handle).map(KeyHeld::Handle),
            Material::Signing(signing) => {
                let ssh = SshProcess::new();
                AgentForLogin::start(&runtime, *signing, ssh.check()).map(|agent| {
                    // A lock of the vault, whoever locks it, wipes the key
                    // of this login while it is still under way.
                    agent.tie_to(&vault);
                    KeyHeld::Agent { agent, ssh }
                })
            }
        }
        .map_err(|error| {
            self.fail(match error {
                KeyError::Damaged => KeyLoginProblem::KeyGone,
                KeyError::HandleOnDisk => KeyLoginProblem::HandleOnDisk,
                _ => KeyLoginProblem::NoPlace,
            })
        })?;
        // In the log before `ssh` gets it, or `ssh` does not get it: the
        // file or the agent goes with `held`.
        if !record_key_event(&log, "login_key_used", &key, Some(&self.profile)).await {
            drop(held);
            return Err(self.fail(KeyLoginProblem::NotRecorded));
        }
        Ok(held)
    }

    /// The handle or the signing key out of the vault. A locked vault is
    /// said to the window and waited for, for as long as the patience
    /// lasts.
    async fn material(
        &self,
        key: &str,
        hardware: bool,
        store: &Arc<Store>,
        vault: &Arc<Vault>,
    ) -> Result<Material, KeyLoginProblem> {
        let mut told = false;
        let until = Instant::now() + self.patience;
        let found = loop {
            let attempt = {
                let (key, store, vault) = (key.to_owned(), Arc::clone(store), Arc::clone(vault));
                tokio::task::spawn_blocking(move || read_material(&key, hardware, &store, &vault))
                    .await
                    .unwrap_or(Err(KeyError::Damaged))
            };
            match attempt {
                Err(KeyError::Secret(SecretError::Locked)) if Instant::now() < until => {
                    if !told {
                        told = true;
                        let _ = self
                            .events
                            .send(Event::LoginWantsVault {
                                pane: self.pane,
                                waits: true,
                            })
                            .await;
                    }
                    tokio::time::sleep(VAULT_LOOK).await;
                }
                other => break other,
            }
        };
        if told {
            let _ = self
                .events
                .send(Event::LoginWantsVault {
                    pane: self.pane,
                    waits: false,
                })
                .await;
        }
        found.map_err(|error| {
            self.fail(match error {
                KeyError::Secret(SecretError::Locked) => KeyLoginProblem::VaultLocked,
                KeyError::Secret(SecretError::NotSetUp) => KeyLoginProblem::NoVault,
                _ => KeyLoginProblem::KeyGone,
            })
        })
    }
}

/// The secret part of a key, for one login.
enum Material {
    /// The handle of a key on a hardware key.
    Handle(Secret),
    /// A key of the vault, ready to sign.
    Signing(Box<VaultSigningKey>),
}

crate::secrets::never_implements!(
    Material: Clone,
    std::fmt::Debug,
    std::fmt::Display,
    serde::Serialize
);

/// Reads the key of this id, which must be of the kind the way names, and
/// its secret out of the vault.
fn read_material(
    key: &str,
    hardware: bool,
    store: &Store,
    vault: &Vault,
) -> Result<Material, KeyError> {
    let entry = KeyStore::new(store).get(key)?;
    // A login is no use of the vault, whoever opened it: a client or a
    // host could otherwise keep the vault open by logging in again and
    // again (finding M8 of the third review).
    let quiet = vault.quietly();
    match (entry.kind, hardware) {
        (KeyKind::HardwareKey { .. }, true) => {
            let id = handle_secret_id(key).ok_or(KeyError::NoSuchKey)?;
            let handle = quiet.get(&id)?.ok_or(KeyError::NoSuchKey)?;
            Ok(Material::Handle(handle))
        }
        (KeyKind::VaultKey, false) => Ok(Material::Signing(Box::new(VaultSigningKey::load(
            key, &entry, &quiet,
        )?))),
        _ => Err(KeyError::NoSuchKey),
    }
}

/// Writes an entry about a key into the log of the logins, away from the
/// runtime: `login_key_used` with the profile, `ssh_key_made` and
/// `ssh_key_deleted` without. False if it could not be written.
pub(crate) async fn record_key_event(
    log: &Arc<AuditLog>,
    tool: &'static str,
    key: &str,
    profile: Option<&str>,
) -> bool {
    let entry = key_entry(tool, key, profile, AuditOutcome::Done);
    let log = Arc::clone(log);
    matches!(
        tokio::task::spawn_blocking(move || log.record(&entry)).await,
        Ok(Ok(()))
    )
}

/// The same, where the caller is away from the runtime already.
pub(crate) fn record_key_event_now(log: &AuditLog, tool: &'static str, key: &str) -> bool {
    log.record(&key_entry(tool, key, None, AuditOutcome::Done))
        .is_ok()
}

fn key_entry(
    tool: &'static str,
    key: &str,
    profile: Option<&str>,
    outcome: AuditOutcome,
) -> AuditEntry {
    AuditEntry {
        time: now_ms(),
        role: LOGIN,
        client: LOGIN_CLIENT.to_owned(),
        tool,
        level: None,
        pane: None,
        profile: profile.map(str::to_owned),
        key: None,
        size: None,
        address: None,
        allowed_by: None,
        named: false,
        outcome,
        local_port: None,
        remote_port: None,
        ssh_key: Some(key.to_owned()),
    }
}

/// What the window is told of a key: its public parts and the command
/// that puts it on a host. `None` for an entry that does not hold
/// together.
pub(crate) fn info(entry: &Entry<KeyEntry>) -> Option<SshKeyInfo> {
    let value = entry.value.as_ref()?;
    let install = install_command(value).ok()?;
    let public = value.public().ok()?;
    Some(SshKeyInfo {
        id: entry.id.clone(),
        name: value.name.clone(),
        kind: match value.kind {
            KeyKind::HardwareKey { verify_required } => SshKeyKind::HardwareKey { verify_required },
            KeyKind::VaultKey => SshKeyKind::VaultKey,
        },
        fingerprint: value.fingerprint.clone(),
        public_key: public.line(),
        install_command: install,
    })
}

#[cfg(test)]
mod tests {
    use mimir_proto::ssh::{SshProfile, SshPurpose};
    use mimir_proto::Response;

    use super::*;
    use crate::profiles::{Profiles, Vouch, KIND as PROFILE};
    use crate::seal::Seals;

    /// An open vault with a key of Mimir's, and a profile that logs in
    /// with it, saved by the user and sealed. The key is random and made
    /// here: no key material stands in this file.
    struct Places {
        directory: tempfile::TempDir,
        store: Arc<Store>,
        vault: Arc<Vault>,
        runtime: RuntimeDir,
        log: Arc<AuditLog>,
        profiles: Profiles,
        profile: SshProfile,
    }

    fn places() -> Places {
        let directory = tempfile::tempdir().unwrap();
        let data = directory.path().join("data");
        let vault = Arc::new(Vault::open(&directory.path().join("vault")));
        vault
            .set_up(&Secret::new(b"not-a-real-master-password".to_vec()))
            .unwrap();
        let store = Arc::new(Store::open(&data).unwrap());
        let key = KeyStore::new(&store)
            .create_vault_key("Test", &*vault)
            .unwrap();
        let profiles =
            Profiles::open(Some(data.as_path())).sealed_by(Seals::of_vault(vault.clone()));
        let saved = profiles.save(&SshProfile {
            name: "Build box".to_owned(),
            host: "10.0.0.5".to_owned(),
            user: "dev".to_owned(),
            purpose: Some(SshPurpose::Server),
            login: SshLogin::VaultKey {
                key: key.id,
                ignore_forward_agent: false,
            },
            ..SshProfile::default()
        });
        let Response::ProfileSaved { profile } = saved else {
            panic!("not saved: {saved:?}");
        };
        Places {
            runtime: RuntimeDir::open(&directory.path().join("run")).unwrap(),
            log: Arc::new(AuditLog::open(&directory.path().join("log")).unwrap()),
            directory,
            store,
            vault,
            profiles,
            profile: *profile,
        }
    }

    impl Places {
        /// What vouches for the profile as a use reads it now.
        fn vouch(&self) -> Vouch {
            match self.profiles.get(&self.profile.id) {
                Ok(used) => {
                    assert!(used.unverified().is_none(), "the profile is sealed");
                    used.vouch()
                }
                Err(refused) => panic!("no profile: {refused:?}"),
            }
        }

        fn login(&self, vouch: Option<Vouch>) -> KeyLogin {
            // Nobody listens: the vault is open, so nothing is told.
            let (events, _) = mpsc::channel(4);
            let places = KeyPlaces {
                store: Some(self.store.clone()),
                vault: Some(self.vault.clone()),
                runtime: Some(self.runtime.clone()),
                log: Some(self.log.clone()),
                events,
                patience: Duration::from_millis(200),
                vouch,
            };
            KeyLogin::new(&self.profile.id, PaneId(1), &self.profile.login, places)
                .expect("a login with a key of Mimir's")
        }

        /// How much lies in the directory of the short-lived files.
        fn left(&self) -> usize {
            std::fs::read_dir(self.runtime.path()).unwrap().count()
        }

        fn used(&self) -> usize {
            let read = self.log.recent(100).unwrap();
            read.entries
                .iter()
                .filter(|entry| entry.tool == "login_key_used")
                .count()
        }

        /// The login is refused because the profile does not vouch, and it
        /// leaves nothing: no agent and no file of one, and no word in the
        /// log that the key was used.
        async fn refuses(&self, vouch: Option<Vouch>, what: &str) {
            let login = self.login(vouch);
            let prepared = login.prepare(Some(false)).await;
            assert_eq!(
                prepared.err(),
                Some(KeyLoginProblem::ProfileUnconfirmed),
                "{what}"
            );
            assert_eq!(
                login.failure(),
                Some(KeyLoginProblem::ProfileUnconfirmed),
                "{what}"
            );
            assert_eq!(self.left(), 0, "{what}: something stayed behind");
            assert_eq!(self.used(), 0, "{what}");
        }
    }

    /// `docs/SPEC.md`, "Dein eigenes Verbinden mit einem Profil ohne
    /// gültiges Siegel": the key of a login leaves the vault while the
    /// profile vouches for it, and is there for that login alone.
    #[tokio::test]
    async fn a_key_is_made_ready_while_its_profile_vouches_and_goes_with_the_login() {
        let places = places();
        let login = places.login(Some(places.vouch()));

        let prepared = login.prepare(Some(false)).await;

        assert_eq!(login.failure(), None);
        let Ok(held) = prepared else {
            panic!("the key was not made ready");
        };
        assert!(matches!(&held, KeyHeld::Agent { agent, .. } if agent.holds_key()));
        assert_eq!((places.left(), places.used()), (1, 1));
        drop(held);
        assert_eq!(places.left(), 0, "nothing stays behind");
    }

    /// Without the look at the vouch in `prepare` each of these would get
    /// the key.
    #[tokio::test]
    async fn a_key_is_refused_once_its_profile_does_not_vouch_and_nothing_is_left() {
        // A caller that brings nothing that vouches.
        let places = places();
        places.refuses(None, "nothing vouches").await;

        // Changed after it was read, also by the user: the login under way
        // is one to the host of before.
        let read = places.vouch();
        let changed = places.profiles.save(&SshProfile {
            host: "10.0.0.6".to_owned(),
            ..places.profile.clone()
        });
        assert!(
            matches!(changed, Response::ProfileSaved { .. }),
            "{changed:?}"
        );
        places
            .refuses(Some(read), "changed after it was read")
            .await;

        // Its seal is gone, although nothing in it changed.
        let read = places.vouch();
        assert!(places.profiles.seals().unseal(PROFILE, &places.profile.id));
        places.refuses(Some(read), "without its seal").await;
        assert!(places.directory.path().is_dir());
    }

    /// The file was changed outside the window after the profile was read,
    /// while its seal stands: the case the vouch is there for.
    #[tokio::test]
    async fn a_key_is_refused_for_a_profile_changed_outside_after_it_was_read() {
        let places = places();
        let read = places.vouch();
        let turned = SshProfile {
            host: "192.0.2.66".to_owned(),
            ..places.profile.clone()
        };
        places
            .store
            .put(PROFILE, &places.profile.id, &turned)
            .unwrap();
        places.refuses(Some(read), "changed outside").await;
    }
}
