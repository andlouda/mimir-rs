//! Nothing secret leaves the vault or the key store but where it is meant
//! to go (`docs/SPEC.md`, "Secrets"): no private key, no seed, no handle of
//! a hardware key, no password, no passphrase and no master password in an
//! answer or event of the core, in its error words, in a file it writes
//! (the store of entries, the logs of hooks and logins, an export), or in
//! the way a type that holds one is printed.
//!
//! What may leave the vault in an export is decided by one rule
//! (`mimir_core::secrets::may_leave_in_export`); `tests/vault_export.rs`
//! tests it. Here every other way out is gone through with values that are
//! easy to find, in clear, as hex and as Base64.
//!
//! No secret in this file is anyone's: the words are made up for the tests.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use base64::Engine as _;
use mimir_core::askpass::AskpassListener;
use mimir_core::hook_server::HookListener;
use mimir_core::secrets::{Secret, SecretSource, Vault};
use mimir_core::ssh_keys::{handle_secret_id, seed_secret_id};
use mimir_core::{Core, CoreOptions};
use mimir_proto::ssh::{SshAuth, SshJump, SshProfile, SshPurpose};
use mimir_proto::{Event, Request, Response, SecretSlot, SecretText, VaultProof};
use tokio::sync::mpsc::Receiver;
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(60);
const MASTER: &str = "made-up-master-password-for-the-sweep";
const NEW_MASTER: &str = "made-up-second-master-password-of-it";
const PASSWORD: &str = "made-up-login-password-of-a-profile";
const JUMP_PASSWORD: &str = "made-up-password-of-the-jump-host";
const PASSPHRASE: &str = "made-up-passphrase-of-the-export";
/// What stands for the handle of a key on a hardware key.
const HANDLE: &str = "-----BEGIN OPENSSH PRIVATE KEY-----\nbWFkZS11cCBoYW5kbGUgb2YgdGhlIHN3ZWVw\n-----END OPENSSH PRIVATE KEY-----\n"; // gitleaks:allow (test dummy, not a key)
/// The id of the entry that handle belongs to.
const HANDLE_KEY: &str = "e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7"; // gitleaks:allow (test dummy, not a key)

/// Every form in which a secret could show: as it is, as hex, as Base64.
fn forms(secret: &[u8]) -> Vec<Vec<u8>> {
    let hex_lower: String = secret.iter().map(|byte| format!("{byte:02x}")).collect();
    let hex_upper = hex_lower.to_uppercase();
    vec![
        secret.to_vec(),
        hex_lower.into_bytes(),
        hex_upper.into_bytes(),
        STANDARD.encode(secret).into_bytes(),
        STANDARD_NO_PAD.encode(secret).into_bytes(),
    ]
}

fn holds(whole: &[u8], part: &[u8]) -> bool {
    !part.is_empty() && whole.windows(part.len()).any(|window| window == part)
}

/// The secrets of the sweep, in every form, with what they are.
struct Canaries(Vec<(String, Vec<u8>)>);

impl Canaries {
    fn add(&mut self, what: &str, secret: &[u8]) {
        for form in forms(secret) {
            self.0.push((what.to_owned(), form));
        }
    }

    /// Fails if `bytes` hold any of them; `place` says where they were.
    fn absent_from(&self, place: &str, bytes: &[u8]) {
        for (what, form) in &self.0 {
            assert!(!holds(bytes, form), "the {what} shows in {place}");
        }
    }

    /// An answer or event, as `Debug` prints it and as JSON goes on the
    /// wire.
    fn absent_from_message<T: std::fmt::Debug + serde::Serialize>(&self, place: &str, message: &T) {
        self.absent_from(place, format!("{message:?}").as_bytes());
        let json = serde_json::to_vec(message).expect("every message is JSON");
        self.absent_from(place, &json);
    }
}

struct Places {
    _root: tempfile::TempDir,
    root: PathBuf,
}

impl Places {
    fn new() -> Self {
        let root_dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(root_dir.path()).unwrap();
        for private in ["run", "audit", "exports"] {
            std::fs::create_dir(root.join(private)).unwrap();
            std::fs::set_permissions(root.join(private), std::fs::Permissions::from_mode(0o700))
                .unwrap();
        }
        Self {
            _root: root_dir,
            root,
        }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }
}

/// A core with everything that writes somewhere: the store of entries,
/// the vault, the log of hooks (exports and imports are written down
/// there) and the log of logins (the keys are written down there).
fn start(places: &Places) -> (Core, Receiver<Event>) {
    let hooks = HookListener::bind(&places.at("run").join("hook.sock"), &places.at("audit"))
        .expect("the socket of the hooks is bound");
    let askpass = AskpassListener::bind(
        &places.at("run").join("askpass.sock"),
        &places.at("audit"),
        Path::new("/bin/false"),
    )
    .expect("the socket of the helper is bound");
    Core::start(CoreOptions {
        shell: "/bin/sh".into(),
        data: Some(places.at("data")),
        vault: Some(places.at("vault")),
        hooks: Some(hooks),
        askpass: Some(askpass),
        ssh_keys: Some(places.at("run").join("mimir-rs").join("ssh-keys")),
        ..CoreOptions::default()
    })
}

fn text(typed: &str) -> SecretText {
    SecretText::new(typed.to_owned())
}

fn by_master(master: &str) -> VaultProof {
    VaultProof::Master {
        master: text(master),
    }
}

/// Every file below `directory` but those below `except`.
fn files_below(directory: &Path, except: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut left = vec![directory.to_owned()];
    while let Some(next) = left.pop() {
        if next.starts_with(except) {
            continue;
        }
        for entry in std::fs::read_dir(&next).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                left.push(path);
            } else {
                found.push(path);
            }
        }
    }
    found
}

#[tokio::test]
async fn no_password_passphrase_seed_or_handle_leaves_by_any_answer_event_file_or_log() {
    let places = Places::new();
    let (core, mut events) = start(&places);
    // Every event the core sends, kept to be looked at in the end.
    let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Event>::new()));
    let keeping = std::sync::Arc::clone(&heard);
    tokio::spawn(async move {
        while let Some(event) = events.recv().await {
            keeping.lock().unwrap().push(event);
        }
    });
    let mut canaries = Canaries(Vec::new());
    for (what, secret) in [
        ("master password", MASTER),
        ("new master password", NEW_MASTER),
        ("password of a profile", PASSWORD),
        ("password of a jump host", JUMP_PASSWORD),
        ("passphrase of the export", PASSPHRASE),
        ("handle of a hardware key", HANDLE),
    ] {
        canaries.add(what, secret.as_bytes());
    }
    // The answers asked for, each looked at as soon as it comes.
    let mut answers: Vec<(String, Response)> = Vec::new();
    macro_rules! ask {
        ($request:expr) => {{
            let request = $request;
            let place = format!("the answer to {request:?}");
            let response = timeout(PATIENCE, core.request(request))
                .await
                .expect("an answer in time");
            answers.push((place, response.clone()));
            response
        }};
    }

    assert_eq!(
        ask!(Request::SetUpVault {
            master: text(MASTER)
        }),
        Response::Done
    );
    // A profile with a password and a jump host with one.
    let profile = SshProfile {
        name: "Sweep box".to_owned(),
        host: "10.0.0.9".to_owned(),
        user: "dev".to_owned(),
        auth: SshAuth::Password,
        jumps: vec![SshJump {
            host: "10.0.0.1".to_owned(),
            user: "dev".to_owned(),
            auth: SshAuth::Password,
            ..SshJump::default()
        }],
        purpose: Some(SshPurpose::Server),
        ..SshProfile::default()
    };
    let Response::ProfileSaved { profile } = ask!(Request::SaveProfile {
        profile: Box::new(profile)
    }) else {
        panic!("the profile is not saved: {:?}", answers.last());
    };
    for (slot, secret) in [
        (SecretSlot::Login, PASSWORD),
        (SecretSlot::Jump, JUMP_PASSWORD),
    ] {
        let stored = ask!(Request::StoreSecret {
            profile: profile.id.clone(),
            slot,
            secret: text(secret),
        });
        assert_eq!(stored, Response::Done);
    }
    // A key in the vault, made as the window makes one, and the handle of
    // a key on a hardware key where the core keeps it.
    let Response::SshKeyMade { key } = ask!(Request::MakeVaultSshKey {
        name: "Desk".to_owned()
    }) else {
        panic!("no key was made");
    };
    let vault = Vault::open(&places.at("vault"));
    vault
        .unlock(&Secret::new(MASTER.as_bytes().to_vec()))
        .unwrap();
    let seed = vault
        .get(&seed_secret_id(&key.id).unwrap())
        .unwrap()
        .expect("the seed is in the vault");
    canaries.add("seed of a key in the vault", seed.expose());
    vault
        .put(
            &handle_secret_id(HANDLE_KEY).unwrap(),
            &Secret::new(HANDLE.as_bytes().to_vec()),
        )
        .unwrap();
    // The answer that made the key is looked at again, now that the seed
    // is known: it holds the public key only.
    let made = answers.last().cloned().unwrap();
    canaries.absent_from_message(&made.0, &made.1);

    // Every request of the vault and the keys, the right way and wrong
    // ways: wrong master passwords and passphrases are secrets too.
    let export = places.at("exports").join("sweep.mimir-export");
    let path = export.to_str().unwrap().to_owned();
    ask!(Request::Vault {});
    ask!(Request::VaultWays {});
    ask!(Request::SecretSources {});
    ask!(Request::KeyringEntries {});
    ask!(Request::ListSshKeys {});
    ask!(Request::ListProfiles {});
    ask!(Request::ExportVault {
        proof: by_master(NEW_MASTER),
        file: path.clone(),
        passphrase: text(PASSPHRASE),
    });
    assert!(
        matches!(
            ask!(Request::ExportVault {
                proof: by_master(MASTER),
                file: path.clone(),
                passphrase: text(PASSPHRASE),
            }),
            Response::VaultExported { secrets: 2 }
        ),
        "the two secrets of the profile go, nothing of a key"
    );
    ask!(Request::ReadVaultExport {
        file: path.clone(),
        passphrase: text(NEW_MASTER),
    });
    ask!(Request::ReadVaultExport {
        file: path.clone(),
        passphrase: text(PASSPHRASE),
    });
    ask!(Request::ImportVault {
        file: path.clone(),
        passphrase: text(PASSPHRASE),
        replace: vec![seed_secret_id(&key.id).unwrap().as_str().to_owned()],
    });
    ask!(Request::ChangeMasterPassword {
        old: text(NEW_MASTER),
        new: text(MASTER),
    });
    ask!(Request::DeleteVault {
        proof: by_master(NEW_MASTER),
        name: "not the name".to_owned(),
    });
    ask!(Request::DeleteVault {
        proof: by_master(MASTER),
        name: "not the name".to_owned(),
    });
    ask!(Request::StoreSecret {
        profile: "0".repeat(32),
        slot: SecretSlot::Login,
        secret: text(PASSWORD),
    });
    ask!(Request::LockVault {});
    ask!(Request::UnlockVault {
        master: text(NEW_MASTER)
    });
    ask!(Request::Vault {});
    ask!(Request::ListSshKeys {});
    ask!(Request::ChangeMasterPassword {
        old: text(MASTER),
        new: text(NEW_MASTER),
    });
    ask!(Request::UnlockVault {
        master: text(NEW_MASTER)
    });
    ask!(Request::DeleteSshKey { id: key.id.clone() });
    timeout(PATIENCE, core.stop()).await.expect("stops in time");

    // No answer and no event says a secret.
    for (place, response) in &answers {
        canaries.absent_from_message(place, response);
    }
    let heard = heard.lock().unwrap().clone();
    for event in &heard {
        canaries.absent_from_message(&format!("the event {event:?}"), event);
    }
    // (The vault and the keys answer; the core sends events about them only
    // where a pane is involved, which none is here.)

    // No file the core wrote outside the vault holds one: the store of
    // entries, the logs of hooks and logins, the runtime directory, and
    // the export itself, which is sealed.
    let files = files_below(&places.root, &places.at("vault"));
    assert!(files.contains(&export), "{files:?}");
    assert!(
        files
            .iter()
            .any(|file| file.starts_with(places.at("audit"))),
        "{files:?}"
    );
    for file in files {
        let bytes = std::fs::read(&file).unwrap();
        canaries.absent_from(&file.display().to_string(), &bytes);
    }
    // In the vault, every secret is sealed: none stands in clear there
    // either.
    for file in files_below(&places.at("vault"), &places.at("nowhere")) {
        let bytes = std::fs::read(&file).unwrap();
        canaries.absent_from(&file.display().to_string(), &bytes);
    }
}

/// Whether `text` names `word` as a whole word.
fn names(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        let part = |character: Option<char>| {
            character.is_some_and(|character| character.is_alphanumeric() || character == '_')
        };
        !part(text[..at].chars().next_back()) && !part(text[at + word.len()..].chars().next())
    })
}

/// The name of the struct or enum a line starts, if it starts one.
fn item_start(line: &str) -> Option<&str> {
    let mut line = line.trim_start();
    for visibility in ["pub(crate) ", "pub(super) ", "pub "] {
        if let Some(rest) = line.strip_prefix(visibility) {
            line = rest;
            break;
        }
    }
    line.strip_prefix("struct ")
        .or_else(|| line.strip_prefix("enum "))
}

/// A guard for whoever adds a type: `Zeroizing` prints what it holds with
/// `Debug`, and `serde` writes it out. A type that holds secret bytes in a
/// `Zeroizing` (or in an alias of one, or in the signing key of ed25519)
/// writes its `Debug` by hand and is never `Serialize`. Read from the
/// sources of every crate.
#[test]
fn no_type_that_holds_secret_bytes_derives_debug_or_serialize() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut sources = Vec::new();
    let mut left = vec![crates.clone()];
    while let Some(next) = left.pop() {
        for entry in std::fs::read_dir(&next).unwrap().flatten() {
            let path = entry.path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.is_dir() && name != "target" && name != "tests" {
                left.push(path);
            } else if name.ends_with(".rs") && path.to_string_lossy().contains("/src/") {
                sources.push(path);
            }
        }
    }
    assert!(
        sources.len() > 50,
        "the sources are found: {}",
        sources.len()
    );

    let mut derived = 0;
    for path in sources {
        let text = std::fs::read_to_string(&path).unwrap();
        // What holds secret bytes in this file: `Zeroizing`, the signing
        // key of ed25519, and the aliases of them made here.
        let mut words = vec!["SigningKey".to_owned()];
        for line in text.lines() {
            let line = line.trim_start();
            let line = line.strip_prefix("pub ").unwrap_or(line);
            if let Some(rest) = line.strip_prefix("type ") {
                if rest.contains("Zeroizing<") || names(rest, "SigningKey") {
                    words.push(
                        rest.chars()
                            .take_while(|character| {
                                character.is_alphanumeric() || *character == '_'
                            })
                            .collect(),
                    );
                }
            }
        }
        let lines: Vec<&str> = text.lines().collect();
        for (at, line) in lines.iter().enumerate() {
            if !line.trim_start().starts_with("#[derive(") {
                continue;
            }
            // The derive, also where it spans lines.
            let mut derive = String::new();
            let mut next = at;
            for line in &lines[at..] {
                derive.push_str(line);
                next += 1;
                if line.contains(")]") {
                    break;
                }
            }
            if !names(&derive, "Debug") && !names(&derive, "Serialize") {
                continue;
            }
            // The item it belongs to, after further attributes and
            // comments, and its body to the end of its braces.
            let Some(start) = lines[next..]
                .iter()
                .take(30)
                .position(|line| item_start(line).is_some())
                .map(|offset| next + offset)
            else {
                continue;
            };
            let mut body = String::new();
            let mut depth = 0i32;
            for line in &lines[start..] {
                let code = line.split("//").next().unwrap_or("");
                body.push_str(code);
                body.push('\n');
                depth += code.matches('{').count() as i32 - code.matches('}').count() as i32;
                if depth <= 0 && (code.contains('}') || code.trim_end().ends_with(';')) {
                    break;
                }
            }
            derived += 1;
            let holds_secret =
                body.contains("Zeroizing<") || words.iter().any(|word| names(&body, word));
            assert!(
                !holds_secret,
                "{}:{}: a type that holds secret bytes derives Debug or Serialize:\n{body}",
                path.display(),
                start + 1
            );
        }
    }
    assert!(derived > 100, "the derived types are found: {derived}");
}
