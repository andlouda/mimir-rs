//! SSH profiles as they travel between the core and its clients.
//!
//! A profile says where to connect and how to log in. It never holds a
//! secret: passwords and passphrases are kept by the core's sources of
//! secrets and are found by the id of the profile.

use serde::{Deserialize, Serialize};

use crate::RecordLevel;

mod hops;
mod shell_diff;

pub use hops::{as_chain, HopAt, HopPart, SshJump, MAX_JUMPS, MAX_JUMP_SLOT};
pub use shell_diff::{ShellDiff, ShellDiffKind, ShellDiffLine};

/// The port of SSH.
pub const SSH_PORT: u16 = 22;

/// How a login proves who the user is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SshAuth {
    /// A password that Mimir keeps.
    Password,
    /// A private key in a file.
    Key,
    /// The SSH agent, hardware keys, and whatever the user's own SSH
    /// configuration says.
    #[default]
    Agent,
}

/// What runs in a new session on the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SshShell {
    /// The login shell with the host's own settings.
    #[default]
    Host,
    /// A shell that reads none of the settings files on the host.
    Clean,
    /// The shell with the user's own settings from a local file, carried
    /// along without a file on the host.
    Own,
}

/// What a profile is for (`docs/SPEC.md`, "SSH und Persistenz", "Wofür ein
/// Profil ist"). A profile without one is "not chosen" and behaves as
/// before the kinds existed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SshPurpose {
    /// A host where Claude Code runs: Mimir looks for agents there and
    /// offers the hooks.
    AgentHost,
    /// A machine for maintenance: its panes begin isolated, Mimir looks for
    /// no agents there, offers no hooks, and no AI client reaches it.
    Server,
}

/// What the agents on an agent host are (`docs/SPEC.md`, "Hooks prüfen
/// (PreToolUse)", "Wenn Mimir fehlt"): it decides what the checking hook
/// answers while Mimir cannot be reached. The word travels in the hook
/// entry Mimir writes into the settings file on the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostAgents {
    /// Agents the user works with: without Mimir, Claude Code asks the
    /// user before every checked call. The default.
    #[default]
    Personal,
    /// Agents that work on their own: without Mimir, Claude Code's own
    /// rules decide; SSH files and Mimir's directories stay denied.
    Autonomous,
}

impl HostAgents {
    /// Both, the default first.
    pub const ALL: [HostAgents; 2] = [HostAgents::Personal, HostAgents::Autonomous];

    /// Whether this is the default, which a profile leaves out of its
    /// message.
    pub fn is_default(&self) -> bool {
        *self == HostAgents::default()
    }

    /// The word as it stands on the wire, in files and in the hook entry
    /// on the host.
    pub fn word(self) -> &'static str {
        match self {
            HostAgents::Personal => "personal",
            HostAgents::Autonomous => "autonomous",
        }
    }
}

/// What the checking hook does with the tool calls of the agents on a host
/// (`docs/SPEC.md`, "Was der prüfende Hook auf einem Host tut"). SSH files and
/// Mimir's own directories are denied in both. The word travels in the hook
/// entry Mimir writes into the settings file on the host. It says nothing
/// about what a client of the control interface may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HookMode {
    /// Every danger is asked about. The default.
    #[default]
    AskAtDangers,
    /// The user trusts the rules of Claude Code itself: what the bar list of
    /// the host names is denied, and there is no decision about the rest.
    OnlyBar,
}

impl HookMode {
    /// Both, the default first.
    pub const ALL: [HookMode; 2] = [HookMode::AskAtDangers, HookMode::OnlyBar];

    /// Whether this is the default, which a profile leaves out of its
    /// message.
    pub fn is_default(&self) -> bool {
        *self == HookMode::default()
    }

    /// The word as it stands on the wire and in files.
    pub fn word(self) -> &'static str {
        match self {
            HookMode::AskAtDangers => "ask_at_dangers",
            HookMode::OnlyBar => "only_bar",
        }
    }
}

/// The way the login to the host of a profile goes ("Anmeldung",
/// `docs/SPEC.md`, "SSH-Schlüssel: auf dem Hardware-Schlüssel und im
/// Tresor"). Of the four ways the window offers, two are this one value:
/// "OpenSSH wie eingestellt" and "Gespeichertes Passwort oder Passphrase"
/// are both [`SshLogin::Configured`], and the second is the case where the
/// vault keeps a password or passphrase of the profile. So a profile saved
/// before the field existed reads as it behaved.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "way", rename_all = "snake_case")]
pub enum SshLogin {
    /// OpenSSH as the profile's `auth` and the user's own SSH settings
    /// say; a password or passphrase kept in the vault for the profile is
    /// given through Mimir's helper.
    #[default]
    Configured,
    /// A key Mimir made on a hardware key: its handle comes out of the
    /// vault for the login alone.
    HardwareKey {
        /// The id of the key.
        key: String,
    },
    /// A key Mimir keeps in the vault: Mimir's own agent signs the login.
    VaultKey {
        /// The id of the key.
        key: String,
        /// "Weiterleitung aus meinen SSH-Einstellungen übergehen": the user
        /// said, after a warning, that the login may go ahead although
        /// their own SSH settings forward the agent to this host. Nothing
        /// is forwarded then either.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        ignore_forward_agent: bool,
    },
}

impl SshLogin {
    /// Whether this is the way of a profile that names none.
    pub fn is_default(&self) -> bool {
        *self == Self::Configured
    }

    /// The id of the key of a way with a key of Mimir's.
    pub fn key(&self) -> Option<&str> {
        match self {
            Self::Configured => None,
            Self::HardwareKey { key } | Self::VaultKey { key, .. } => Some(key),
        }
    }
}

/// What kind of SSH key Mimir made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SshKeyKind {
    /// On a hardware key; `verify_required`: the PIN on every use.
    HardwareKey { verify_required: bool },
    /// In the vault.
    VaultKey,
}

/// An SSH key Mimir made, as the window shows it. Only public parts: never
/// a handle, never a seed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SshKeyInfo {
    pub id: String,
    pub name: String,
    pub kind: SshKeyKind,
    /// `SHA256:` and Base64 without `=`, as `ssh-keygen -l` shows it.
    pub fingerprint: String,
    /// The public key line.
    pub public_key: String,
    /// The one line of `sh` that puts the key on a host, as the core made
    /// it from the checked public key. Empty unless `standing` is
    /// [`SshKeyStanding::Checked`]: read it through
    /// [`SshKeyInfo::command`].
    pub install_command: String,
    /// Whether the core could hold this entry against the vault. Only a
    /// checked key has a command or a public key to hand out.
    pub standing: SshKeyStanding,
}

/// Whether the entry of an SSH key of Mimir's is the key the vault holds
/// (finding SF-2 of the audit of 25 December 2026). The entry is a file
/// anybody of the user's can write; the vault is not. A planted public key
/// under the user's own name for a key must never become the line the user
/// puts on a host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SshKeyStanding {
    /// The public key was made anew from the secret in the open vault (the
    /// seed, or the handle's public part) and is the one of the entry; or,
    /// with the vault locked, the entry is as the seal this run last read
    /// kept it.
    Checked,
    /// The vault is locked, missing or does not answer, and no seal read in
    /// this run vouches for the entry: nothing can be said, and nothing is
    /// handed out until the vault is open.
    NotCheckable,
    /// The vault is open and holds another key under this id, or none:
    /// this entry is not the key in the vault.
    NotTheVaultKey,
    /// The key is the vault's, but the file of its entry says something
    /// else than what was sealed when it was made (its name, its comment):
    /// what is shown and handed out is what the seal kept, and the seal is
    /// left as it is (finding SO-11 of the review of 25 December 2026: a
    /// name changed outside Mimir was sealed anew without a word, and the
    /// user could be led to put key "staging" on the host meant for
    /// "prod").
    ShownAsSealed,
    /// The vault is open and holds the handle of this hardware key, but
    /// the public part in its head does not read (a layout Mimir does not
    /// know), and no seal vouches for the entry: it cannot be checked, and
    /// opening the vault does not change that (finding SO-10).
    HandleNotRead,
}

impl SshKeyStanding {
    /// Whether the core hands out a command and a public key line for a
    /// key that stands like this.
    pub fn is_offered(self) -> bool {
        matches!(self, Self::Checked | Self::ShownAsSealed)
    }
}

impl SshKeyInfo {
    /// The command that puts the key on a host, only for a key the core
    /// checked against the vault.
    pub fn command(&self) -> Option<&str> {
        (self.standing.is_offered() && !self.install_command.is_empty())
            .then_some(self.install_command.as_str())
    }

    /// The public key line, only for a key the core checked against the
    /// vault.
    pub fn checked_public_key(&self) -> Option<&str> {
        (self.standing.is_offered() && !self.public_key.is_empty())
            .then_some(self.public_key.as_str())
    }
}

/// Where to connect and how to log in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SshProfile {
    /// Empty for a profile that was never saved: the core gives the id.
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: SshAuth,
    /// The private key, for `SshAuth::Key`. May start with `~/`.
    pub key_path: String,
    /// The hosts the connection goes through, in the order of the way
    /// (`docs/SPEC.md`, "Ketten von Jump Hosts"). In messages and files it
    /// is `jump`, in the form [`as_chain`] gives it.
    #[serde(rename = "jump", default, with = "as_chain")]
    pub jumps: Vec<SshJump>,
    /// Keep the sessions in tmux on the host, where it is installed.
    pub tmux: bool,
    /// Look for coding agents in the panes of this host.
    pub agent_host: bool,
    /// Remember the names and the arrangement of the panes on the host.
    pub layout_on_host: bool,
    pub shell: SshShell,
    /// The local file with the user's settings, for `SshShell::Own`.
    pub shell_settings: String,
    /// The host may write to the clipboard (OSC 52). It may never read it.
    pub clipboard_write: bool,
    /// The source of the secrets of this profile; the local one if absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_source: Option<String>,
    /// Report the hooks of Claude Code on this host to Mimir: on connect
    /// Mimir forwards a socket over the connection and the panes get its
    /// path. Off by default; left out of the message when it is off, so
    /// that a profile without it reads as before.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hooks: bool,
    /// The user said "not for this host" to the offer to set up the hooks:
    /// the pane does not offer it again (the page Hooks still does). Left
    /// out of the message when it is off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hooks_declined: bool,
    /// The hooks of this host also check ("Hooks prüfen auch"): the setup
    /// writes the checking hook of `PreToolUse` and the rules of
    /// `permissions.deny` as well. Needs `hooks`; off by default and left
    /// out of the message when it is off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hooks_check: bool,
    /// What the profile is for. `None`: not chosen, as every profile saved
    /// before the kinds and every one taken over from the Go version. Left
    /// out of the message then, so that such a profile reads as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<SshPurpose>,
    /// How much of what the agents on this host do Mimir records, once its
    /// hooks are set up ("Aufzeichnung der Agenten"): what was done by
    /// default. Left out of the message at the default, so that a profile
    /// without it reads as before and records what was done.
    #[serde(default, skip_serializing_if = "RecordLevel::is_default")]
    pub hooks_record: RecordLevel,
    /// What the agents on this host are, for the checking hook while Mimir
    /// cannot be reached. Personal by default and left out of the message
    /// then, so that a profile without it reads as before.
    #[serde(default, skip_serializing_if = "HostAgents::is_default")]
    pub agents: HostAgents,
    /// The way of the login ("Anmeldung"). Left out of the message for
    /// OpenSSH as configured, so that a profile without it reads as before.
    /// With a key of Mimir's, `auth` is the agent and there is no key path:
    /// the key comes from here.
    #[serde(default, skip_serializing_if = "SshLogin::is_default")]
    pub login: SshLogin,
    /// What a login with a chosen key does where the user's own SSH
    /// settings would offer other keys too (`docs/SPEC.md`, "Nur der
    /// gewählte Schlüssel"): the answer the user kept for this profile.
    /// `None`: Mimir asks in the pane every time. Left out of the message
    /// then, so that a profile without it reads as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other_keys: Option<OtherKeysAnswer>,
    /// The sets of approvals that are on in the panes of this host where the
    /// user chose nothing else for the pane ("Freigabe-Sets"), by their ids.
    /// Left out of the message where there is none, so that a profile without
    /// it reads as before and its seal stands.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approval_sets: Vec<String>,
    /// What the checking hook of this host does. Left out of the message at
    /// the default.
    #[serde(default, skip_serializing_if = "HookMode::is_default")]
    pub hooks_mode: HookMode,
    /// The bar list for [`HookMode::OnlyBar`], by the id of its entry.
    /// `None`: the one that comes with Mimir.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bar_set: Option<String>,
}

/// The answer to the question that a login with a chosen key asks where
/// the user's own SSH settings would offer other keys too (`IdentityFile`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OtherKeysAnswer {
    /// Log in with the chosen key alone: `ssh` gets a configuration of its
    /// own for this login, made from what `ssh -G` says for the host with
    /// the identity files left out.
    OnlyChosen,
    /// Log in as the user's SSH settings say: other keys may get in, and
    /// Mimir says which one did.
    AsConfigured,
}

/// Why "only the chosen key" cannot be offered for a host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnlyChosenBlocked {
    /// `ssh -G` could not be asked: Mimir does not know what the settings
    /// say for this host.
    SettingsUnread,
    /// The settings reach this host through a jump host (`ProxyJump`):
    /// `ssh` would hand Mimir's own configuration on to that hop.
    JumpInSettings,
    /// What `ssh -G` said does not read back the same from a file: Mimir
    /// cannot carry these settings into a configuration of its own.
    NotCarried,
    /// The directory for the short-lived files of logins cannot be used.
    NoPlace,
}

/// Which key got in where a login with a chosen key went as the user's
/// SSH settings say ([`OtherKeysAnswer::AsConfigured`]), read from `ssh`'s
/// own log of that login on a private stream, never from the terminal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AcceptedKey {
    /// The host took this key. `fingerprint` in the exact form `SHA256:`
    /// and 43 characters; `path` where `ssh` named a file; `chosen` if it
    /// is the key the profile chose.
    Key {
        fingerprint: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        chosen: bool,
    },
    /// The host let the login in without a key (a password, for one).
    NoKey,
    /// Nothing that says which key.
    NotKnown,
}

impl Default for SshProfile {
    /// A profile nobody has filled in yet: the SSH agent on port 22, the
    /// sessions kept in tmux, everything else off.
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            host: String::new(),
            port: SSH_PORT,
            user: String::new(),
            auth: SshAuth::Agent,
            key_path: String::new(),
            jumps: Vec::new(),
            tmux: true,
            agent_host: false,
            layout_on_host: false,
            shell: SshShell::Host,
            shell_settings: String::new(),
            clipboard_write: false,
            secret_source: None,
            hooks: false,
            hooks_declined: false,
            hooks_check: false,
            purpose: None,
            hooks_record: RecordLevel::default(),
            agents: Default::default(),
            login: SshLogin::Configured,
            other_keys: None,
            approval_sets: Vec::new(),
            hooks_mode: HookMode::default(),
            bar_set: None,
        }
    }
}

impl SshProfile {
    /// Whether the profile is a server for maintenance.
    pub fn is_server(&self) -> bool {
        self.purpose == Some(SshPurpose::Server)
    }

    /// Whether Mimir looks for agents on the host of its own accord: never
    /// on a server, always on an agent host, as the switch says where no
    /// kind is chosen.
    pub fn looks_for_agents(&self) -> bool {
        match self.purpose {
            Some(SshPurpose::Server) => false,
            Some(SshPurpose::AgentHost) => true,
            None => self.agent_host,
        }
    }

    /// Whether the hooks of the host are reported to Mimir: never for a
    /// server, as the switch says otherwise.
    pub fn reports_hooks(&self) -> bool {
        self.hooks && !self.is_server()
    }

    /// Whether the hooks of the host also check the tool calls of its
    /// agents ("Hooks prüfen auch"): never for a server, which has no
    /// hooks; as the switch says otherwise.
    pub fn checks_tool_calls(&self) -> bool {
        self.hooks_check && !self.is_server()
    }

    /// How much of what the agents on the host do Mimir records
    /// ("Aufzeichnung der Agenten"): nothing on a server, which has no
    /// hooks; the level of the profile otherwise.
    pub fn records(&self) -> RecordLevel {
        if self.is_server() {
            RecordLevel::Off
        } else {
            self.hooks_record
        }
    }

    /// What to call the profile in one line: its name, or `user@host` for a
    /// profile without a name, with the port where it is not the port of
    /// SSH.
    ///
    /// A profile that is not filled in yet may have no user; then the host
    /// stands alone. An IPv6 address gets brackets before a port, because
    /// nobody could tell otherwise where the address ends.
    pub fn label(&self) -> String {
        let name = self.name.trim();
        if !name.is_empty() {
            return name.to_owned();
        }
        let host = self.host.trim();
        let host = match (self.port, host.contains(':')) {
            (SSH_PORT, _) => host.to_owned(),
            (port, true) => format!("[{host}]:{port}"),
            (port, false) => format!("{host}:{port}"),
        };
        match self.user.trim() {
            "" => host,
            user => format!("{user}@{host}"),
        }
    }
}

/// A field of a profile, for saying what is wrong with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SshField {
    Name,
    Host,
    Port,
    User,
    KeyPath,
    JumpHost,
    JumpPort,
    JumpUser,
    JumpKeyPath,
    /// A field of a further jump host, counted from 1 (so from 2 here):
    /// made with [`SshField::of_hop`].
    Hop {
        number: u8,
        part: HopPart,
    },
    ShellSettings,
    /// The key of a login with a key of Mimir's: missing (there is no such
    /// key) or invalid (no id, or a key of the other kind).
    LoginKey,
    /// What the profile is for.
    Purpose,
}

/// What is wrong with a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "problem", rename_all = "snake_case")]
pub enum SshProblem {
    /// It is needed and empty.
    Missing,
    /// It is longer than `max` characters.
    TooLong { max: usize },
    /// There are more than `max` of it.
    TooMany { max: usize },
    /// The way comes by this place already, or ends there.
    Twice,
    /// It has a character that is not allowed there, or is out of range.
    Invalid,
}

/// One thing that is wrong with a profile: `{"field": …, "problem": …}`,
/// and `"max"` beside them for a text that is too long.
///
/// Unknown fields are not refused here as they are everywhere else: serde
/// does not support that together with a flattened field. The message is
/// meant to go from the core to its clients only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshFieldProblem {
    pub field: SshField,
    #[serde(flatten)]
    pub problem: SshProblem,
}

/// A private key found on this machine: where it is and what kind, never
/// what is in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SshKey {
    pub path: String,
    /// `ed25519`, `ecdsa`, `rsa`, `dsa`, `ed25519-sk`, `ecdsa-sk` or `openssh`.
    pub kind: String,
}

/// Where the fingerprint of a key a host sent comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyToldBy {
    /// Mimir computed it from the key `ssh` handed over.
    Handed,
    /// It was read from what stands on the terminal.
    #[default]
    Terminal,
}

/// Why a pane did not get its connection to the host, in Mimir's own words
/// (`docs/SPEC.md`, "SSH und Persistenz", "Wenn die Verbindung nicht
/// zustande kommt").
///
/// The core finds it by matching what `ssh` printed before the login
/// against fixed patterns. Nothing of that text travels in here but the
/// fingerprint, and that only in its exact form ([`HostKeyFingerprint`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConnectFailure {
    /// The host refused the login. `methods` are the ways the host says it
    /// allows, as far as Mimir knows them; `way` is how the profile logs in.
    LoginRefused {
        methods: Vec<AuthMethod>,
        way: SshAuth,
    },
    /// The name of the host could not be resolved.
    NameUnknown,
    /// The host answered, but nothing takes connections on the port.
    PortClosed,
    /// The host did not answer in time.
    NoAnswer,
    /// This machine finds no way to the host.
    NoRoute,
    /// The key file of the profile could not be used.
    KeyFile { problem: KeyFileProblem },
    /// A hardware key did not sign; `not_found`: it was not found at all.
    HardwareKey { not_found: bool },
    /// The profile logs in through the agent, and there is none.
    NoAgent,
    /// The host sent another key than the one known for this host and
    /// port; `ssh` refused to go on. The fingerprint of the key it sent,
    /// where one is known that nobody on the way could have made up, and
    /// where it comes from.
    HostKeyChanged {
        fingerprint: Option<HostKeyFingerprint>,
        #[serde(default)]
        told_by: KeyToldBy,
        /// The jump host whose key it is, where it is not that of the host
        /// itself.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hop: Option<HopAt>,
    },
    /// The login with a key of Mimir's did not start, or the host refused
    /// that key.
    KeyLogin { problem: KeyLoginProblem },
    /// The login with a chosen key (a key of Mimir's or the key file of
    /// the profile) did not start yet: the user's own SSH settings add
    /// other keys for this host (`IdentityFile`), which `ssh` would offer
    /// too, or they could not be read. A question to the user in the pane,
    /// not an end: `offered` are the paths of those keys (paths only, as
    /// `ssh -G` prints them); `blocked` says why "only the chosen key"
    /// cannot be done here, if it cannot.
    OtherKeys {
        offered: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        blocked: Option<OnlyChosenBlocked>,
        /// The jump hosts on the way whose login with a key file it is
        /// about as well. One answer holds for the whole way.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        hops: Vec<HopAt>,
    },
    /// The profile of the pane carries no seal that counts, so nobody can
    /// say that it still leads where the user left it (`docs/SPEC.md`,
    /// "Dein eigenes Verbinden mit einem Profil ohne gültiges Siegel"). A
    /// question to the user in the pane, not an end: nothing was started,
    /// and nothing is before the user has seen `way` and said yes
    /// (`Request::ConnectUnconfirmed`).
    UnconfirmedWay { way: Box<UnconfirmedWay> },
    /// Mimir did not give the password or passphrase the vault keeps for
    /// this login to `ssh` (`docs/SPEC.md`, "Gespeichertes Passwort oder
    /// Passphrase", "Host-Schlüssel"): the user's own SSH settings do not
    /// really check the host key of the host (`hop`: of that jump host), so
    /// a host that is not the one the user means could get it. A note, not
    /// an end: `ssh` asks in the pane, and the user may answer it there.
    SecretWithheld {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hop: Option<HopAt>,
        weakness: HostKeyWeakness,
    },
    /// Where the socket of the shared connection was to be, there was
    /// something that no `ssh` makes for this login (`docs/SPEC.md`, "Eine
    /// geteilte Verbindung wird nur benutzt, wenn dieser Lauf sie gemacht
    /// hat"): a file or a link, something that stood there before the login
    /// began, a socket of another user, one that was made under another name
    /// and linked there, or one on which a process listens that the `ssh` of
    /// the login did not start. Somebody on this machine put it there.
    /// Nothing went over it, and the login was ended.
    ConnectionNotOurs,
    /// A socket stands where the one of this login was to be, and Mimir
    /// cannot prove that the `ssh` it started made it: another process
    /// listens on it (an `ssh` on the search path that is a script and
    /// starts the real one, say), the number of the started process is not
    /// known, or nothing answered on it. Not a finding that anybody put it
    /// there. Nothing went over it, and the login was ended.
    ConnectionNotProved,
    /// The login stands, and the shell did not start: the local file with
    /// the user's shell settings was not sent.
    ShellSettings { problem: ShellSettingsProblem },
    /// Something else: `ssh`'s own words in the pane are all there is.
    Other,
}

/// Why the local file with the user's shell settings was not sent to a host
/// ([`ConnectFailure::ShellSettings`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellSettingsProblem {
    /// It is not there, no regular file, or the system does not let it be
    /// read.
    Unreadable,
    /// It is larger than what Mimir carries.
    TooLarge,
    /// It is not text, or has a NUL character.
    NotText,
    /// It changed while the pane was opened.
    Changed,
    /// The host did not take it in time.
    NotTaken,
}

/// Where a profile without a seal that counts leads, for the question
/// before its login ([`ConnectFailure::UnconfirmedWay`]). Read from a file
/// anybody of the user's could have written: data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnconfirmedWay {
    pub host: WayHop,
    /// The jump hosts on the way there, in the order of the way: all of
    /// them, as the user says yes to the whole way.
    #[serde(
        rename = "jump",
        default,
        skip_serializing_if = "Vec::is_empty",
        with = "as_chain"
    )]
    pub jumps: Vec<WayHop>,
    /// Why the seal does not count.
    pub why: crate::ProfileRestriction,
    /// Whether Mimir's own file of known hosts, which `ssh` reads for this
    /// login, is as Mimir left it: a key planted there keeps `ssh` from
    /// asking about a host nobody knows.
    pub known_hosts: KnownHostsCheck,
    /// Where the profile led the last time a pane was opened on it, as
    /// Mimir noted it; `None` where that is not known. A note in a file of
    /// the user's: a word for the question, never a reason not to ask.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<LastWay>,
    /// The path of the local file with the user's shell settings, where the
    /// question is about it: its lines would run on the host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell_settings: Option<String>,
    /// What changed in that file since the user last said yes to it, where
    /// the question is about a changed file and the vault kept the text of
    /// then: the lines that went and came, bounded. `None` where there is
    /// no earlier text to compare with. Data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell_diff: Option<ShellDiff>,
}

impl UnconfirmedWay {
    /// Whether the way is the one of the last time, by Mimir's note; `None`
    /// where there is none. The same names are not enough where the user's
    /// SSH settings or the login are known to be others.
    pub fn as_last_time(&self) -> Option<bool> {
        self.names_as_last_time().map(|same| {
            same && self.last.as_ref().and_then(|last| last.same_settings) != Some(false)
        })
    }

    /// Whether the profile names the hosts of the last time.
    pub fn names_as_last_time(&self) -> Option<bool> {
        self.last
            .as_ref()
            .map(|last| last.host == self.host && last.jumps == self.jumps)
    }
}

/// Where a profile led the last time ([`UnconfirmedWay::last`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LastWay {
    pub host: WayHop,
    #[serde(
        rename = "jump",
        default,
        skip_serializing_if = "Vec::is_empty",
        with = "as_chain"
    )]
    pub jumps: Vec<WayHop>,
    /// Whether Mimir's own file of known hosts says what it said then;
    /// `None` where that is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_known_hosts: Option<bool>,
    /// Whether the login of the profile, and what the user's SSH settings
    /// make of the hosts on the way (`ssh -G`), are as they were then;
    /// `None` where that is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_settings: Option<bool>,
    /// They are not as they were, and what Mimir compares was made with
    /// another Mimir or another `ssh` then: after an update of either,
    /// nothing says whether the way is as it was, and the user's settings
    /// are not to blame. Only together with `same_settings` being
    /// `Some(false)`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub settings_made_otherwise: bool,
}

/// One host on a way: who logs in where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WayHop {
    /// Empty where the profile names nobody.
    pub user: String,
    pub host: String,
    pub port: u16,
}

impl std::fmt::Display for WayHop {
    /// `user@host:port`, the port always.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if !self.user.is_empty() {
            write!(formatter, "{}@", self.user)?;
        }
        if self.host.contains(':') {
            write!(formatter, "[{}]:{}", self.host, self.port)
        } else {
            write!(formatter, "{}:{}", self.host, self.port)
        }
    }
}

/// Mimir's own file of known hosts against the digest the vault keeps of it
/// under a seal (`docs/SPEC.md`, "Seite 'Bekannte Hosts' und ein geänderter
/// Host-Schlüssel").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnownHostsCheck {
    /// As Mimir last wrote it or the user last confirmed it; also without
    /// a vault, where nothing is sealed, and where there is no file and
    /// never was one.
    #[default]
    AsSealed,
    /// It says something else than what was sealed.
    Differs,
    /// It is there and was never sealed.
    NotSealed,
    /// The vault was not open in this run, or its seals do not read.
    NotChecked,
}

/// What in the user's own SSH settings, as `ssh -G` prints them, keeps the
/// host key of a host from being really checked
/// ([`ConnectFailure::SecretWithheld`]). The first that applies, in this
/// order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostKeyWeakness {
    /// `ssh -G` could not be asked or did not say whether host keys are
    /// checked: not known is not allowed.
    SettingsUnread,
    /// `StrictHostKeyChecking no`: a changed or unknown key does not stop
    /// the connection.
    StrictOff,
    /// `StrictHostKeyChecking accept-new`: the key of a host that is not
    /// known yet is taken without asking.
    AcceptNew,
    /// `NoHostAuthenticationForLocalhost yes`: a host reached at a local
    /// address is not checked at all.
    LocalhostUnchecked,
    /// `VerifyHostKeyDNS yes`: a key that DNS vouches for is taken without
    /// asking; DNS decides, not a known file.
    DnsTrusted,
    /// `UserKnownHostsFile` and `GlobalKnownHostsFile` name no file but
    /// `/dev/null` or `none`: there is nothing to check against.
    NoKnownHosts,
    /// `KnownHostsCommand`: a program says which keys are known, and Mimir
    /// cannot see what it says.
    KnownHostsCommand,
    /// `GSSAPIKeyExchange yes` (a Debian extension of OpenSSH): Kerberos
    /// may stand in for the host key, which is then not checked.
    GssapiKeyExchange,
}

/// Why a login with a key of Mimir's did not go
/// ([`ConnectFailure::KeyLogin`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyLoginProblem {
    /// The user's own SSH settings forward the agent to this host, or
    /// could not be read: Mimir never forwards its key and did not start
    /// the login.
    AgentForwarded,
    /// The vault stayed locked while the login waited for it.
    VaultLocked,
    /// There is no vault, or it was never set up.
    NoVault,
    /// The key is not there any more or does not hold together.
    KeyGone,
    /// The entry of the audit log could not be written, so the key was not
    /// used.
    NotRecorded,
    /// The directory for the short-lived files of the login cannot be
    /// used.
    NoPlace,
    /// The login of the user has no runtime directory of its own, and the
    /// handle of a hardware key is not written below `/tmp`.
    HandleOnDisk,
    /// The host refused the login with the key: its line is not in
    /// `~/.ssh/authorized_keys` there, or the hardware key did not sign.
    Refused,
    /// The profile did not carry its valid seal when the key was to be
    /// handed out, or no longer said what the pane was opened with: the key
    /// was not used (`docs/SPEC.md`, "Dein eigenes Verbinden mit einem
    /// Profil ohne gültiges Siegel").
    ProfileUnconfirmed,
}

/// A way to log in that a host names when it refuses a login.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMethod {
    /// `publickey`
    PublicKey,
    /// `password`
    Password,
    /// `keyboard-interactive`
    KeyboardInteractive,
    /// `hostbased`
    HostBased,
    /// `gssapi-with-mic` (Kerberos)
    Gssapi,
}

impl AuthMethod {
    /// The method of this name, as SSH names them; `None` for any other.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "publickey" => Some(Self::PublicKey),
            "password" => Some(Self::Password),
            "keyboard-interactive" => Some(Self::KeyboardInteractive),
            "hostbased" => Some(Self::HostBased),
            "gssapi-with-mic" => Some(Self::Gssapi),
            _ => None,
        }
    }
}

/// What is wrong with the key file of a profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyFileProblem {
    /// It is not there.
    Missing,
    /// The user may not read it.
    NotReadable,
    /// Others may read it, so `ssh` does not take it.
    TooOpen,
    /// It holds no key `ssh` can read.
    NotAKey,
}

/// The SHA256 fingerprint of a host key in the form `ssh` prints it:
/// `SHA256:` and exactly 43 characters of Base64 without padding. Nothing
/// else is ever one, also not when it is read from JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct HostKeyFingerprint(String);

impl HostKeyFingerprint {
    /// The number of Base64 characters after `SHA256:`.
    pub const DIGITS: usize = 43;

    /// The fingerprint if `text` is exactly one, else `None`.
    pub fn parse(text: &str) -> Option<Self> {
        let digits = text.strip_prefix("SHA256:")?;
        let base64 = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'+' || byte == b'/';
        (digits.len() == Self::DIGITS && digits.bytes().all(base64)).then(|| Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// How many characters of the end the user types to say that the
    /// fingerprint is the one read at the host itself.
    pub const CHECKED: usize = 8;

    /// Whether what the user typed is the end of this fingerprint, at
    /// least its last [`Self::CHECKED`] characters. Blanks around it fall
    /// away; capital and small letters are different.
    pub fn is_confirmed_by(&self, typed: &str) -> bool {
        let typed = typed.trim();
        typed.len() >= Self::CHECKED && self.0.ends_with(typed)
    }
}

/// A host key in a file of known hosts, as the page "Known hosts" lists it
/// (`docs/SPEC.md`, "Seite 'Bekannte Hosts' und ein geänderter
/// Host-Schlüssel"). Everything in it but the fingerprint is text from a
/// file: data. For the window alone; no tool of the control interface is
/// told any of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnownHostKey {
    pub file: String,
    /// The file is Mimir's own; every other one Mimir only reads.
    pub own: bool,
    /// The line in the file, counted from 1.
    pub line: u32,
    /// The names as the line has them; empty for a hashed one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
    /// The host the line was found for, as `ssh` looks it up (`host`, or
    /// `[host]:port`); missing where the whole file is listed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// The kind of the key, as the line has it (`ssh-ed25519`).
    pub kind: String,
    pub fingerprint: HostKeyFingerprint,
}

impl TryFrom<String> for HostKeyFingerprint {
    type Error = String;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::parse(&text).ok_or_else(|| "not a SHA256 fingerprint".to_owned())
    }
}

impl From<HostKeyFingerprint> for String {
    fn from(fingerprint: HostKeyFingerprint) -> Self {
        fingerprint.0
    }
}
