//! SSH profiles as they travel between the core and its clients.
//!
//! A profile says where to connect and how to log in. It never holds a
//! secret: passwords and passphrases are kept by the core's sources of
//! secrets and are found by the id of the profile.

use serde::{Deserialize, Serialize};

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

/// The host a connection goes through.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SshJump {
    pub host: String,
    pub port: u16,
    /// Empty: the same user as on the target.
    pub user: String,
    pub auth: SshAuth,
    pub key_path: String,
}

impl Default for SshJump {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: SSH_PORT,
            user: String::new(),
            auth: SshAuth::Agent,
            key_path: String::new(),
        }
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
    pub jump: Option<SshJump>,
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
            jump: None,
            tmux: true,
            agent_host: false,
            layout_on_host: false,
            shell: SshShell::Host,
            shell_settings: String::new(),
            clipboard_write: false,
            secret_source: None,
            hooks: false,
            hooks_declined: false,
        }
    }
}

impl SshProfile {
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
    ShellSettings,
}

/// What is wrong with a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "problem", rename_all = "snake_case")]
pub enum SshProblem {
    /// It is needed and empty.
    Missing,
    /// It is longer than `max` characters.
    TooLong { max: usize },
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
