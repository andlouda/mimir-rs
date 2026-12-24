//! SSH profiles: the rules a profile has to keep before it is saved, the
//! import of the profiles of the Go version, and the private keys there are
//! on this machine.
//!
//! What passes `check` ends up on the command line of `ssh`. The rules are
//! strict for that reason: every size has a limit, and what looks wrong is
//! refused and never repaired. What is wrong is reported as data (the field
//! and the kind of problem); the interface finds the words for it.

use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::Path;

use mimir_proto::ssh::{
    HopPart, SshAuth, SshField, SshFieldProblem, SshJump, SshKey, SshLogin, SshProblem,
    SshProfile, SshShell, MAX_JUMPS, MAX_JUMP_SLOT, SSH_PORT,
};
use serde_json::{Map, Value};

/// The longest name of a profile, in characters.
pub const MAX_NAME: usize = 200;
/// The longest name of a host, in characters: no name in the DNS is longer.
pub const MAX_HOST: usize = 253;
/// The longest name of a user, in characters.
pub const MAX_USER: usize = 128;
/// The longest path of a key or of a file with settings, in characters.
pub const MAX_PATH: usize = 1024;
/// The longest name of a source of secrets, in characters.
pub const MAX_SECRET_SOURCE: usize = 64;

/// What a text may be made of. No text may have a character that `forbidden`
/// names.
#[derive(Clone, Copy)]
enum Form {
    /// Any other character.
    Free,
    /// The name or the address of a host.
    Host,
    /// The name of a user.
    User,
    /// The path of a file.
    Path,
}

/// The rule for one text of a profile.
#[derive(Clone, Copy)]
struct Rule {
    /// It must not be empty.
    needed: bool,
    /// The most characters it may have.
    max: usize,
    form: Form,
}

const NAME: Rule = Rule {
    needed: false,
    max: MAX_NAME,
    form: Form::Free,
};
const HOST: Rule = Rule {
    needed: true,
    max: MAX_HOST,
    form: Form::Host,
};
const USER: Rule = Rule {
    needed: true,
    max: MAX_USER,
    form: Form::User,
};
/// Without a user the jump host is asked as the user of the target.
const JUMP_USER: Rule = Rule {
    needed: false,
    ..USER
};
const PATH: Rule = Rule {
    needed: true,
    max: MAX_PATH,
    form: Form::Path,
};

/// A character that no text of a profile may have: the control characters,
/// which steer a terminal or break a line, the two separators that break a
/// line without being control characters (U+2028 and U+2029), and the
/// characters that turn the direction of a text around (U+202A to U+202E and
/// U+2066 to U+2069), with which a text can look like another one.
fn forbidden(character: char) -> bool {
    let breaks_or_turns = matches!(character, '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
    character.is_control() || breaks_or_turns
}

/// The characters of a host name and of an address, also one of IPv6 with a
/// zone. No brackets, no spaces, no slashes and no `@`: the host is one word
/// of a command line and names nothing but a host.
fn in_a_host(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_' | ':' | '%')
}

/// The characters of a user name, also one with a domain before or after it.
fn in_a_user(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-' | '@' | '+' | '\\')
}

/// What is wrong with a text that is trimmed already.
fn problem_of(text: &str, rule: Rule) -> Option<SshProblem> {
    if text.is_empty() {
        return rule.needed.then_some(SshProblem::Missing);
    }
    if text.chars().nth(rule.max).is_some() {
        return Some(SshProblem::TooLong { max: rule.max });
    }
    // `ssh` takes a word that starts with a dash for an option.
    let well_formed = match rule.form {
        Form::Free => true,
        Form::Host => !text.starts_with('-') && text.chars().all(in_a_host),
        Form::User => !text.starts_with('-') && text.chars().all(in_a_user),
        Form::Path => !text.starts_with('-'),
    };
    if well_formed && !text.chars().any(forbidden) {
        None
    } else {
        Some(SshProblem::Invalid)
    }
}

/// Whether this is a host as a profile may name one, by the one rule for it:
/// for what a file says of a way (`crate::audit`, `crate::last_ways`).
pub(crate) fn is_host(text: &str) -> bool {
    problem_of(text, HOST).is_none()
}

/// The same for a user; empty where the profile names nobody.
pub(crate) fn is_user_or_none(text: &str) -> bool {
    problem_of(text, JUMP_USER).is_none()
}

/// What is wrong with a profile, in the order the fields are looked at.
#[derive(Default)]
struct Found {
    problems: Vec<SshFieldProblem>,
}

impl Found {
    fn report(&mut self, field: SshField, problem: Option<SshProblem>) {
        if let Some(problem) = problem {
            self.problems.push(SshFieldProblem { field, problem });
        }
    }

    /// The text as it is saved: trimmed. A text with a problem comes back
    /// empty, because nothing of this profile will be saved.
    fn text(&mut self, field: SshField, text: &str, rule: Rule) -> String {
        let text = text.trim();
        match problem_of(text, rule) {
            Some(problem) => {
                self.report(field, Some(problem));
                String::new()
            }
            None => text.to_owned(),
        }
    }

    fn port(&mut self, field: SshField, port: u16) {
        self.report(field, (port == 0).then_some(SshProblem::Invalid));
    }

    /// The path of the key. Only a login with a key has one; for the others
    /// the path is dropped without a look at it.
    fn key_path(&mut self, field: SshField, auth: SshAuth, path: &str) -> String {
        match auth {
            SshAuth::Key => self.text(field, path, PATH),
            SshAuth::Password | SshAuth::Agent => String::new(),
        }
    }

    /// The jump host with this number, counted from 1; `misplaced`: why it
    /// may not stand where it does, whatever it is.
    fn jump(&mut self, number: usize, jump: &SshJump, misplaced: Option<SshProblem>) -> SshJump {
        let host = jump.host.trim();
        let problem = problem_of(host, HOST).or(misplaced);
        let host = match problem {
            Some(_) => String::new(),
            None => host.to_owned(),
        };
        let field = |part| SshField::of_hop(number, part);
        self.report(field(HopPart::Host), problem);
        self.port(field(HopPart::Port), jump.port);
        let user = self.text(field(HopPart::User), &jump.user, JUMP_USER);
        let key_path = self.key_path(field(HopPart::KeyPath), jump.auth, &jump.key_path);
        SshJump {
            host,
            port: jump.port,
            user,
            auth: jump.auth,
            key_path,
            slot: jump.slot,
        }
    }

    /// The jump hosts of a profile, in the order of the way. Refused beside
    /// what is wrong with one of them: more than [`MAX_JUMPS`], said at the
    /// first that is too many; one the way has come by already
    /// ([`places_twice`]); and one whose place for a secret is no place, or
    /// is that of another hop, because the secret of one would go to the
    /// other.
    fn jumps(&mut self, profile: &SshProfile) -> Vec<SshJump> {
        let twice = places_twice(profile);
        let mut slots = Vec::new();
        let mut checked = Vec::new();
        for (index, jump) in profile.jumps.iter().enumerate() {
            let number = index + 1;
            if number > MAX_JUMPS {
                let too_many = SshProblem::TooMany { max: MAX_JUMPS };
                self.report(SshField::of_hop(number, HopPart::Host), Some(too_many));
                break;
            }
            let no_slot = !(1..=MAX_JUMP_SLOT).contains(&jump.slot) || slots.contains(&jump.slot);
            slots.push(jump.slot);
            let misplaced = if twice.contains(&index) {
                Some(SshProblem::Twice)
            } else {
                no_slot.then_some(SshProblem::Invalid)
            };
            checked.push(self.jump(number, jump, misplaced));
        }
        checked
    }
}

/// The jump hosts, by their place in the list, at which the way comes by a
/// place it has been at or ends at: the target itself (its host and port; a
/// connection through the target goes nowhere), or a hop before with the
/// same host, port and user.
pub(crate) fn places_twice(profile: &SshProfile) -> Vec<usize> {
    let hops = profile.way_hops();
    let same_host = |one: &str, other: &str| one.trim().eq_ignore_ascii_case(other.trim());
    (0..hops.len())
        .filter(|index| {
            let hop = &hops[*index];
            let is_the_target = same_host(&hop.host, &profile.host) && hop.port == profile.port;
            is_the_target
                || hops[..*index].iter().any(|before| {
                    same_host(&before.host, &hop.host)
                        && before.port == hop.port
                        && before.user.trim() == hop.user.trim()
                })
        })
        .collect()
}

/// Checks a profile before it is saved.
///
/// Returns the profile as it is to be saved, or everything that is wrong
/// with it: in the order of the fields in `SshField`, and one problem for a
/// field at most.
///
/// Every text is trimmed first. A key path is kept only for a login with a
/// key and the file with settings only for the user's own shell; the
/// arrangement of the panes is kept on the host only together with tmux. An
/// empty source of secrets is none. The id is passed on as it is, and so is
/// a source of secrets that has a name: `valid_secret_source` judges that.
///
/// What the profile is for decides two switches (`docs/SPEC.md`, "Wofür ein
/// Profil ist"): a server never looks for agents and never reports hooks,
/// an agent host always looks for agents. A profile without a kind keeps
/// both as they are; whether a profile has to have a kind is for the store
/// to say (`Profiles::save`), because old entries and imports have none.
pub fn check(profile: &SshProfile) -> Result<SshProfile, Vec<SshFieldProblem>> {
    let mut found = Found::default();

    let name = found.text(SshField::Name, &profile.name, NAME);
    let host = found.text(SshField::Host, &profile.host, HOST);
    found.port(SshField::Port, profile.port);
    let user = found.text(SshField::User, &profile.user, USER);
    // With a key of Mimir's the key comes from the way of the login: `ssh`
    // gets no other key of the profile, and the agent stands for "nothing
    // of the profile's own" on its command line.
    let auth = match profile.login {
        SshLogin::Configured => profile.auth,
        SshLogin::HardwareKey { .. } | SshLogin::VaultKey { .. } => SshAuth::Agent,
    };
    let key_path = found.key_path(SshField::KeyPath, auth, &profile.key_path);
    let jumps = found.jumps(profile);
    let key_at_a_hop = jumps.iter().any(|jump| jump.auth == SshAuth::Key);
    let shell_settings = match profile.shell {
        SshShell::Own => found.text(SshField::ShellSettings, &profile.shell_settings, PATH),
        SshShell::Host | SshShell::Clean => String::new(),
    };
    let secret_source = profile
        .secret_source
        .as_deref()
        .map(str::trim)
        .filter(|source| !source.is_empty())
        .map(str::to_owned);
    // Named in the order of the fields: after the file with settings.
    let login = login_of(&mut found, &profile.login);

    if !found.problems.is_empty() {
        return Err(found.problems);
    }
    Ok(SshProfile {
        id: profile.id.clone(),
        name,
        host,
        port: profile.port,
        user,
        auth,
        key_path,
        jumps,
        tmux: profile.tmux,
        agent_host: profile.looks_for_agents(),
        // The arrangement is kept in tmux; without it there is no place for it.
        layout_on_host: profile.layout_on_host && profile.tmux,
        shell: profile.shell,
        shell_settings,
        clipboard_write: profile.clipboard_write,
        secret_source,
        hooks: profile.reports_hooks(),
        hooks_declined: profile.hooks_declined,
        hooks_check: profile.checks_tool_calls(),
        purpose: profile.purpose,
        hooks_record: profile.hooks_record,
        agents: profile.agents,
        // The answer about other keys of the settings means something only
        // where a login on the way has a chosen key; else it is not kept.
        other_keys: (login.key().is_some() || auth == SshAuth::Key || key_at_a_hop)
            .then_some(profile.other_keys)
            .flatten(),
        login,
        // What is no id of a set is left out: it could switch nothing on. A
        // server has no AI clients and no hooks.
        approval_sets: if profile.is_server() {
            Vec::new()
        } else {
            let mut sets: Vec<String> = profile
                .approval_sets
                .iter()
                .filter(|set| crate::sets::is_set_id(set))
                .cloned()
                .collect();
            sets.sort();
            sets.dedup();
            sets.truncate(crate::sets::MAX_PANE_SETS);
            sets
        },
        hooks_mode: if profile.checks_tool_calls() {
            profile.hooks_mode
        } else {
            Default::default()
        },
        bar_set: profile
            .bar_set
            .clone()
            .filter(|set| crate::audit::is_profile_id(set) && profile.checks_tool_calls()),
    })
}

/// The way of the login as it is saved. The key of a way with a key of
/// Mimir's has to have the form of an id of the store (32 characters of
/// 0-9 and a-f); whether there is such a key of that kind is for the store
/// to say (`Profiles::save`), because this check sees no store. A way
/// with a key that is no id comes back as OpenSSH as configured, beside
/// the problem: nothing of this profile is saved then.
fn login_of(found: &mut Found, login: &SshLogin) -> SshLogin {
    match login {
        SshLogin::Configured => SshLogin::Configured,
        SshLogin::HardwareKey { key } | SshLogin::VaultKey { key, .. } if !is_key_id(key) => {
            found.report(SshField::LoginKey, Some(SshProblem::Invalid));
            SshLogin::Configured
        }
        other => other.clone(),
    }
}

/// Whether this has the form of the id of a key: that of an entry of the
/// store.
pub fn is_key_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Whether a source of secrets may have this name: 1 to `MAX_SECRET_SOURCE`
/// ASCII letters, digits, `-` and `_`. The name is taken as it is, without
/// trimming.
pub fn valid_secret_source(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_SECRET_SOURCE
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// The largest file of profiles of the Go version that is read, in bytes.
pub const MAX_IMPORT_BYTES: usize = 1 << 20;
/// The most entries a file of profiles of the Go version may have.
pub const MAX_IMPORT_PROFILES: usize = 1000;
/// The longest id of a profile of the Go version, in characters.
pub const MAX_GO_ID: usize = 64;

/// The file with settings the Go version carried along if none was named.
const GO_SHELL_SETTINGS: &str = "~/.bashrc";
/// Stands for a port of the Go version that is none. `check` refuses it and
/// names the field, together with everything else that is wrong.
const NO_PORT: u16 = 0;

/// What an import found, in the order of the file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Imported {
    pub profiles: Vec<ImportedProfile>,
    /// The entries that were left out, each with the reason.
    pub skipped: Vec<Skipped>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedProfile {
    /// The id the profile had in the Go version; its secrets are kept under
    /// it there. Empty if the entry had none.
    pub go_id: String,
    /// The profile, checked and with an empty `id`.
    pub profile: SshProfile,
}

/// An entry of the file that was not imported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    /// The place of the entry in the file, counted from 0.
    pub index: usize,
    /// The name of the entry as far as it can be shown: without characters
    /// that no name may have and at most `MAX_NAME` long. Empty if the entry
    /// has none.
    pub name: String,
    pub reason: SkipReason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkipReason {
    /// The entry is no object, or one of its values is of another kind than
    /// the Go version wrote, or its id could not be one of the Go version.
    NotAProfile,
    /// A way to log in that is not known. It is never guessed: a guess
    /// could turn a login with a key into one that sends a password.
    UnknownAuth,
    /// The entry is a profile, and `check` refuses it for these reasons.
    Problems(Vec<SshFieldProblem>),
}

/// Why nothing of a file was imported. The messages never quote the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ImportError {
    #[error("the file of profiles has more than {max} bytes", max = MAX_IMPORT_BYTES)]
    TooLarge,
    #[error("the file of profiles is not a list in JSON")]
    NotAList,
    #[error("the file of profiles has more than {max} entries", max = MAX_IMPORT_PROFILES)]
    TooMany,
}

/// Reads the profiles of the Go version from the text of its file
/// `ssh_profiles.json`.
///
/// Every profile goes through `check`. An entry that is no profile or does
/// not pass is left out and listed with the reason; it does not stop the
/// others. No imported profile lets the host write to the clipboard, and
/// each has the local source of secrets.
pub fn import_go(json: &str) -> Result<Imported, ImportError> {
    if json.len() > MAX_IMPORT_BYTES {
        return Err(ImportError::TooLarge);
    }
    // Why a text is no JSON is not passed on: the reason could quote the file.
    let entries = match serde_json::from_str::<Value>(json) {
        Ok(Value::Array(entries)) => entries,
        // The Go version read `null` as no profiles, and wrote it for a
        // list it had never filled.
        Ok(Value::Null) => Vec::new(),
        _ => return Err(ImportError::NotAList),
    };
    if entries.len() > MAX_IMPORT_PROFILES {
        return Err(ImportError::TooMany);
    }

    let mut imported = Imported::default();
    for (index, entry) in entries.iter().enumerate() {
        match from_go(entry) {
            Ok(profile) => imported.profiles.push(profile),
            Err(reason) => imported.skipped.push(Skipped {
                index,
                name: name_to_show(entry),
                reason,
            }),
        }
    }
    Ok(imported)
}

/// One entry of the file of the Go version as a checked profile.
///
/// Keys the Go version did not have are ignored, because a version nobody
/// has looked at may have written more. A key that is absent or null has
/// the value the Go version read for it.
fn from_go(entry: &Value) -> Result<ImportedProfile, SkipReason> {
    let Value::Object(entry) = entry else {
        return Err(SkipReason::NotAProfile);
    };

    // First what makes the entry no profile at all, then the ways to log
    // in, then the rules of a profile: so the reason does not depend on the
    // order of the keys.
    let go_id = go_text(entry, "id")?;
    if !valid_go_id(go_id) {
        return Err(SkipReason::NotAProfile);
    }
    let name = go_text(entry, "name")?;
    let host = go_text(entry, "host")?;
    let user = go_text(entry, "username")?;
    let key_path = go_text(entry, "keyPath")?;
    let tmux = go_flag(entry, "useTmux", true)?;
    let agent_host = go_flag(entry, "agentHost", false)?;
    let layout_on_host = go_flag(entry, "layoutOnHost", false)?;
    let rc_mode = go_text(entry, "rcMode")?;
    let rc_snippet = go_text(entry, "rcSnippet")?;
    // A jump host that is switched off is not looked at, whatever it says.
    let jump = if go_flag(entry, "jumpHostEnabled", false)? {
        Some((
            go_text(entry, "jumpHost")?,
            go_text(entry, "jumpUsername")?,
            go_text(entry, "jumpKeyPath")?,
        ))
    } else {
        None
    };

    let auth = go_auth(entry, "authMethod")?;
    let jumps = if let Some((host, user, key_path)) = jump {
        vec![SshJump {
            host: host.to_owned(),
            port: go_port(entry, "jumpPort"),
            user: user.to_owned(),
            auth: go_auth(entry, "jumpAuthMethod")?,
            key_path: key_path.to_owned(),
            ..SshJump::default()
        }]
    } else {
        Vec::new()
    };

    let (shell, shell_settings) = match rc_mode {
        "mimir" => (SshShell::Clean, ""),
        "local-snippet" => match rc_snippet.trim() {
            "" => (SshShell::Own, GO_SHELL_SETTINGS),
            path => (SshShell::Own, path),
        },
        // "off", "remote-default" and whatever else there may have been:
        // the shell of the host with its own settings carries nothing along.
        _ => (SshShell::Host, ""),
    };

    let profile = SshProfile {
        id: String::new(),
        name: name.to_owned(),
        host: host.to_owned(),
        port: go_port(entry, "port"),
        user: user.to_owned(),
        auth,
        key_path: key_path.to_owned(),
        jumps,
        tmux,
        agent_host,
        layout_on_host,
        shell,
        shell_settings: shell_settings.to_owned(),
        clipboard_write: false,
        secret_source: None,
        // The Go version reported no hooks over SSH: off, as for a new
        // profile.
        hooks: false,
        hooks_declined: false,
        hooks_check: false,
        // The Go version knew no kinds, and a guess would either open a
        // server to AI clients or isolate the panes of an agent host.
        purpose: None,
        hooks_record: Default::default(),
        agents: Default::default(),
        // The Go version had no keys of Mimir's.
        login: SshLogin::Configured,
        other_keys: None,
        approval_sets: Vec::new(),
        hooks_mode: Default::default(),
        bar_set: None,
    };
    match check(&profile) {
        Ok(profile) => Ok(ImportedProfile {
            go_id: go_id.to_owned(),
            profile,
        }),
        Err(problems) => Err(SkipReason::Problems(problems)),
    }
}

/// A text of an entry; empty if the key is absent or null.
fn go_text<'a>(entry: &'a Map<String, Value>, key: &str) -> Result<&'a str, SkipReason> {
    match entry.get(key) {
        None | Some(Value::Null) => Ok(""),
        Some(Value::String(text)) => Ok(text.as_str()),
        Some(_) => Err(SkipReason::NotAProfile),
    }
}

/// A switch of an entry; `absent` if the key is absent or null.
fn go_flag(entry: &Map<String, Value>, key: &str, absent: bool) -> Result<bool, SkipReason> {
    match entry.get(key) {
        None | Some(Value::Null) => Ok(absent),
        Some(Value::Bool(flag)) => Ok(*flag),
        Some(_) => Err(SkipReason::NotAProfile),
    }
}

/// A port of an entry. 0 and an absent key stand for the port of SSH, as in
/// the Go version. Anything that is not a whole number from 0 to 65535 is
/// `NO_PORT`.
fn go_port(entry: &Map<String, Value>, key: &str) -> u16 {
    match entry.get(key) {
        None | Some(Value::Null) => SSH_PORT,
        Some(Value::Number(number)) => match number.as_u64() {
            Some(0) => SSH_PORT,
            Some(port) => u16::try_from(port).unwrap_or(NO_PORT),
            None => NO_PORT,
        },
        Some(_) => NO_PORT,
    }
}

/// A way to log in of an entry. The Go version asked for a password where
/// the entry names none. Any other value than the three it wrote is unknown.
fn go_auth(entry: &Map<String, Value>, key: &str) -> Result<SshAuth, SkipReason> {
    match entry.get(key) {
        None | Some(Value::Null) => Ok(SshAuth::Password),
        Some(Value::String(method)) => match method.as_str() {
            "" | "password" => Ok(SshAuth::Password),
            "key" => Ok(SshAuth::Key),
            "agent" => Ok(SshAuth::Agent),
            _ => Err(SkipReason::UnknownAuth),
        },
        Some(_) => Err(SkipReason::UnknownAuth),
    }
}

/// Whether this could be the id of a profile of the Go version, which is a
/// UUID. The secrets of the Go version are looked up by it later, so it
/// has to be a harmless word. An entry without an id has no secrets.
fn valid_go_id(id: &str) -> bool {
    id.len() <= MAX_GO_ID
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// The name of an entry for the list of what was left out.
fn name_to_show(entry: &Value) -> String {
    let name = entry
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let shown: String = name
        .trim()
        .chars()
        .filter(|character| !forbidden(*character))
        .take(MAX_NAME)
        .collect();
    shown.trim().to_owned()
}

/// The most keys `list_keys` returns.
pub const MAX_KEYS: usize = 200;
/// The largest file that is taken for a key, in bytes.
pub const MAX_KEY_FILE_BYTES: u64 = 64 << 10;
/// The most entries of a directory `list_keys` looks at.
pub const MAX_DIRECTORY_ENTRIES: usize = 4096;
/// The most bytes that are read of a file. The first line of a key and the
/// first word of a public key are shorter.
const MAX_START_BYTES: usize = 64;

/// The kind of a key whose file does not say more than that it holds one.
const KIND_UNKNOWN: &str = "openssh";

/// The private keys directly in a directory, sorted by the name of the
/// file; `MAX_KEYS` at most.
///
/// A key is a regular file (also behind a symbolic link) of at most
/// `MAX_KEY_FILE_BYTES` whose first line begins a private key. Nothing but
/// that line is read, and nothing of it is returned: a key is known by its
/// path and its kind. Files whose names are not UTF-8 are left out, and so
/// are public keys, hidden files and the other files of an SSH directory.
/// A directory that is missing or cannot be read has no keys.
///
/// Of a directory with more than `MAX_DIRECTORY_ENTRIES` entries only that
/// many are looked at, whichever the system names first.
pub fn list_keys(directory: &Path) -> Vec<SshKey> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .take(MAX_DIRECTORY_ENTRIES)
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| !never_a_key(name))
        .collect();
    names.sort_unstable();

    let mut keys = Vec::new();
    for name in names {
        if keys.len() == MAX_KEYS {
            break;
        }
        let file = directory.join(&name);
        let Some(path) = file.to_str() else {
            continue;
        };
        let Some(kind) = kind_of_key(&file) else {
            continue;
        };
        keys.push(SshKey {
            path: path.to_owned(),
            kind: kind.to_owned(),
        });
    }
    keys
}

/// The names in an SSH directory that are never private keys.
fn never_a_key(name: &str) -> bool {
    name.starts_with('.')
        || name.ends_with(".pub")
        || name.starts_with("known_hosts")
        || name.starts_with("authorized_keys")
        || name == "config"
        || name == "environment"
}

/// The kind of the private key in a file; nothing if the file is no key.
fn kind_of_key(file: &Path) -> Option<&'static str> {
    let line = read_start(open_regular(file)?, |byte| byte == b'\n')?;
    match line.trim_end_matches(['\r', ' ', '\t']) {
        "-----BEGIN RSA PRIVATE KEY-----" => Some("rsa"),
        "-----BEGIN EC PRIVATE KEY-----" => Some("ecdsa"),
        "-----BEGIN DSA PRIVATE KEY-----" => Some("dsa"),
        "-----BEGIN OPENSSH PRIVATE KEY-----" => Some(kind_of_public_key(file)),
        "-----BEGIN PRIVATE KEY-----" | "-----BEGIN ENCRYPTED PRIVATE KEY-----" => {
            Some(KIND_UNKNOWN)
        }
        _ => None,
    }
}

/// The kind of a key in the format of OpenSSH. Its file tells the kind only
/// to someone who reads the key; the public key beside it names it in its
/// first word.
fn kind_of_public_key(private_key: &Path) -> &'static str {
    let mut public_key = private_key.as_os_str().to_owned();
    public_key.push(".pub");
    let word = open_regular(Path::new(&public_key))
        .and_then(|file| read_start(file, |byte| byte.is_ascii_whitespace()))
        .unwrap_or_default();
    match word.as_str() {
        "ssh-ed25519" => "ed25519",
        "ssh-rsa" => "rsa",
        "ssh-dss" => "dsa",
        "sk-ssh-ed25519@openssh.com" => "ed25519-sk",
        "sk-ecdsa-sha2-nistp256@openssh.com" => "ecdsa-sk",
        word if word.starts_with("ecdsa-sha2-") => "ecdsa",
        _ => KIND_UNKNOWN,
    }
}

/// Opens a regular file of at most `MAX_KEY_FILE_BYTES`; nothing else.
fn open_regular(path: &Path) -> Option<File> {
    // Opening a pipe would wait for someone to write to it: look first.
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let file = File::open(path).ok()?;
    // What was opened counts, not what was at the path a moment before.
    let metadata = file.metadata().ok()?;
    (metadata.is_file() && metadata.len() <= MAX_KEY_FILE_BYTES).then_some(file)
}

/// The start of a file up to the first byte that `ends` it, without that
/// byte; nothing if it is not UTF-8. Stops after `MAX_START_BYTES`. Byte by
/// byte, so that nothing behind the first line of a key is ever read.
fn read_start(mut file: File, ends: fn(u8) -> bool) -> Option<String> {
    let mut start = Vec::with_capacity(MAX_START_BYTES);
    let mut byte = [0u8; 1];
    while start.len() < MAX_START_BYTES {
        let read = match file.read(&mut byte) {
            Ok(read) => read,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return None,
        };
        if read == 0 || ends(byte[0]) {
            break;
        }
        start.push(byte[0]);
    }
    String::from_utf8(start).ok()
}
