//! Mimir's own words for a connection that was not made (`docs/SPEC.md`,
//! "SSH und Persistenz", "Wenn die Verbindung nicht zustande kommt").
//!
//! Every word comes from the texts of the interface. The only thing that
//! is not Mimir's is the fingerprint, and the type of that has checked its
//! exact form. `ssh`'s own words stay in the terminal of the pane.

use mimir_proto::ssh::{
    AuthMethod, ConnectFailure, KeyFileProblem, KeyLoginProblem, SshAuth, SshKeyInfo, SshLogin,
    SshProfile,
};
use rust_i18n::t;

/// What a pane says about a connection that was not made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectFailureWords {
    /// What happened.
    pub what: String,
    /// The ways the host allows, for a refused login where it named some
    /// Mimir knows.
    pub allowed: Option<String>,
    /// For a changed host key: the fingerprint the host sent, or that
    /// there is none to show.
    pub fingerprint: Option<String>,
    /// What to do.
    pub todo: String,
    /// That `ssh`'s own words stand below in the pane.
    pub below: String,
}

impl ConnectFailureWords {
    /// The lines in the order the pane shows them.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![self.what.clone()];
        lines.extend(self.allowed.clone());
        lines.extend(self.fingerprint.clone());
        lines.push(self.todo.clone());
        lines.push(self.below.clone());
        lines
    }
}

/// The words for `failure` in the language `locale`.
/// The way a profile logs in, in words, as a passed connection test says
/// it (`docs/SPEC.md`, "Verbindung testen"): the chosen key alone, named,
/// or a password, or what the user's SSH settings offer. The way is that of
/// the profile as it was saved when the test was asked for; the core lets a
/// login with a chosen key offer that key and nothing else. A key that is
/// not in `keys` is named by the way alone.
pub fn tested_way(profile: &SshProfile, keys: &[SshKeyInfo], locale: &str) -> String {
    let name = |id: &str| {
        keys.iter()
            .find(|key| key.id == id)
            .map(|key| crate::ai_page::as_data(&key.name))
    };
    match &profile.login {
        SshLogin::HardwareKey { key } => match name(key) {
            Some(key) => t!("ssh_test.way_hardware_key", key = key, locale = locale),
            None => t!("ssh_test.way_hardware_key_unnamed", locale = locale),
        }
        .into_owned(),
        SshLogin::VaultKey { key, .. } => match name(key) {
            Some(key) => t!("ssh_test.way_vault_key", key = key, locale = locale),
            None => t!("ssh_test.way_vault_key_unnamed", locale = locale),
        }
        .into_owned(),
        SshLogin::Configured => match profile.auth {
            SshAuth::Key => t!(
                "ssh_test.way_key_file",
                file = crate::ai_page::as_data(&profile.key_path),
                locale = locale
            ),
            SshAuth::Password => t!("ssh_test.way_password", locale = locale),
            SshAuth::Agent => t!("ssh_test.way_configured", locale = locale),
        }
        .into_owned(),
    }
}

pub fn words(failure: &ConnectFailure, locale: &str) -> ConnectFailureWords {
    let (what, todo) = match failure {
        ConnectFailure::LoginRefused { way, .. } => (
            t!("connect_failure.login_refused", locale = locale),
            match way {
                SshAuth::Key => t!("connect_failure.todo_login_key", locale = locale),
                SshAuth::Agent => t!("connect_failure.todo_login_agent", locale = locale),
                SshAuth::Password => t!("connect_failure.todo_login_password", locale = locale),
            },
        ),
        ConnectFailure::NameUnknown => (
            t!("connect_failure.name_unknown", locale = locale),
            t!("connect_failure.todo_name_unknown", locale = locale),
        ),
        ConnectFailure::PortClosed => (
            t!("connect_failure.port_closed", locale = locale),
            t!("connect_failure.todo_port_closed", locale = locale),
        ),
        ConnectFailure::NoAnswer => (
            t!("connect_failure.no_answer", locale = locale),
            t!("connect_failure.todo_no_answer", locale = locale),
        ),
        ConnectFailure::NoRoute => (
            t!("connect_failure.no_route", locale = locale),
            t!("connect_failure.todo_no_route", locale = locale),
        ),
        ConnectFailure::KeyFile { problem } => match problem {
            KeyFileProblem::Missing => (
                t!("connect_failure.key_missing", locale = locale),
                t!("connect_failure.todo_key_missing", locale = locale),
            ),
            KeyFileProblem::NotReadable => (
                t!("connect_failure.key_not_readable", locale = locale),
                t!("connect_failure.todo_key_not_readable", locale = locale),
            ),
            KeyFileProblem::TooOpen => (
                t!("connect_failure.key_too_open", locale = locale),
                t!("connect_failure.todo_key_too_open", locale = locale),
            ),
            KeyFileProblem::NotAKey => (
                t!("connect_failure.key_not_a_key", locale = locale),
                t!("connect_failure.todo_key_not_a_key", locale = locale),
            ),
        },
        ConnectFailure::HardwareKey { not_found: true } => (
            t!("connect_failure.hardware_key_missing", locale = locale),
            t!("connect_failure.todo_hardware_key_missing", locale = locale),
        ),
        ConnectFailure::HardwareKey { not_found: false } => (
            t!("connect_failure.hardware_key_refused", locale = locale),
            t!("connect_failure.todo_hardware_key_refused", locale = locale),
        ),
        ConnectFailure::NoAgent => (
            t!("connect_failure.no_agent", locale = locale),
            t!("connect_failure.todo_no_agent", locale = locale),
        ),
        ConnectFailure::HostKeyChanged { .. } => (
            t!("connect_failure.host_key_changed", locale = locale),
            t!("connect_failure.todo_host_key_changed", locale = locale),
        ),
        ConnectFailure::KeyLogin { problem } => match problem {
            KeyLoginProblem::AgentForwarded => (
                t!("connect_failure.key_agent_forwarded", locale = locale),
                t!("connect_failure.todo_key_agent_forwarded", locale = locale),
            ),
            KeyLoginProblem::VaultLocked => (
                t!("connect_failure.key_vault_locked", locale = locale),
                t!("connect_failure.todo_key_vault_locked", locale = locale),
            ),
            KeyLoginProblem::NoVault => (
                t!("connect_failure.key_no_vault", locale = locale),
                t!("connect_failure.todo_key_no_vault", locale = locale),
            ),
            KeyLoginProblem::KeyGone => (
                t!("connect_failure.key_gone", locale = locale),
                t!("connect_failure.todo_key_gone", locale = locale),
            ),
            KeyLoginProblem::NotRecorded => (
                t!("connect_failure.key_not_recorded", locale = locale),
                t!("connect_failure.todo_key_not_recorded", locale = locale),
            ),
            KeyLoginProblem::NoPlace => (
                t!("connect_failure.key_no_place", locale = locale),
                t!("connect_failure.todo_key_no_place", locale = locale),
            ),
            KeyLoginProblem::Refused => (
                t!("connect_failure.key_refused", locale = locale),
                t!("connect_failure.todo_key_refused", locale = locale),
            ),
        },
        ConnectFailure::OtherKeys => (
            t!("connect_failure.other_keys", locale = locale),
            t!("connect_failure.todo_other_keys", locale = locale),
        ),
        ConnectFailure::Other => (
            t!("connect_failure.other", locale = locale),
            t!("connect_failure.todo_other", locale = locale),
        ),
    };
    let allowed = match failure {
        ConnectFailure::LoginRefused { methods, .. } if !methods.is_empty() => {
            let named: Vec<String> = methods
                .iter()
                .map(|method| method_word(*method, locale))
                .collect();
            Some(
                t!(
                    "connect_failure.allowed",
                    locale = locale,
                    methods = named.join(", ")
                )
                .into_owned(),
            )
        }
        _ => None,
    };
    let fingerprint = match failure {
        ConnectFailure::HostKeyChanged {
            fingerprint: Some(fingerprint),
        } => Some(
            t!(
                "connect_failure.fingerprint",
                locale = locale,
                fingerprint = fingerprint.as_str()
            )
            .into_owned(),
        ),
        ConnectFailure::HostKeyChanged { fingerprint: None } => {
            Some(t!("connect_failure.no_fingerprint", locale = locale).into_owned())
        }
        _ => None,
    };
    ConnectFailureWords {
        what: what.into_owned(),
        allowed,
        fingerprint,
        todo: todo.into_owned(),
        below: t!("connect_failure.below", locale = locale).into_owned(),
    }
}

/// A way to log in, in Mimir's words.
fn method_word(method: AuthMethod, locale: &str) -> String {
    match method {
        AuthMethod::PublicKey => t!("connect_failure.method_publickey", locale = locale),
        AuthMethod::Password => t!("connect_failure.method_password", locale = locale),
        AuthMethod::KeyboardInteractive => {
            t!(
                "connect_failure.method_keyboard_interactive",
                locale = locale
            )
        }
        AuthMethod::HostBased => t!("connect_failure.method_hostbased", locale = locale),
        AuthMethod::Gssapi => t!("connect_failure.method_gssapi", locale = locale),
    }
    .into_owned()
}
