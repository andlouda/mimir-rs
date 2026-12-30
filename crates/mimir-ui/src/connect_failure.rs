//! Mimir's own words for a connection that was not made (`docs/SPEC.md`,
//! "SSH und Persistenz", "Wenn die Verbindung nicht zustande kommt").
//!
//! Every word comes from the texts of the interface. The only thing that
//! is not Mimir's is the fingerprint, and the type of that has checked its
//! exact form. `ssh`'s own words stay in the terminal of the pane.

use mimir_proto::ssh::{
    AcceptedKey, AuthMethod, ConnectFailure, HostKeyWeakness, KeyFileProblem, KeyLoginProblem,
    KeyToldBy, OnlyChosenBlocked, OtherKeysAnswer, ShellSettingsProblem, SshAuth, SshKeyInfo,
    SshLogin, SshProfile,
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
    // With this answer kept, a login with a chosen key may offer others too,
    // and which one got in is not known here.
    let chosen_key = profile.login != SshLogin::Configured || profile.auth == SshAuth::Key;
    if chosen_key && profile.other_keys == Some(OtherKeysAnswer::AsConfigured) {
        return t!("other_keys.accepted_not_known", locale = locale).into_owned();
    }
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

/// Why "only the chosen key" cannot be done for a host, in Mimir's words.
pub fn blocked_words(blocked: OnlyChosenBlocked, locale: &str) -> String {
    match blocked {
        OnlyChosenBlocked::SettingsUnread => t!("other_keys.blocked_unread", locale = locale),
        OnlyChosenBlocked::JumpInSettings => t!("other_keys.blocked_jump", locale = locale),
        OnlyChosenBlocked::NotCarried => t!("other_keys.blocked_not_carried", locale = locale),
        OnlyChosenBlocked::NoPlace => t!("other_keys.blocked_no_place", locale = locale),
    }
    .into_owned()
}

/// Which key got in where a login with a chosen key went as the user's
/// SSH settings say, in Mimir's words: the fingerprint, and the path where
/// `ssh` named a file (both checked by the core, and shown as data).
pub fn accepted_words(key: &AcceptedKey, locale: &str) -> String {
    match key {
        AcceptedKey::Key {
            fingerprint,
            path,
            chosen,
        } => {
            let fingerprint = crate::ai_page::as_data(fingerprint);
            match (chosen, path) {
                (true, _) => t!(
                    "other_keys.accepted_chosen",
                    fingerprint = fingerprint,
                    locale = locale
                ),
                (false, Some(path)) => t!(
                    "other_keys.accepted_file",
                    path = crate::ai_page::as_data(path),
                    fingerprint = fingerprint,
                    locale = locale
                ),
                (false, None) => t!(
                    "other_keys.accepted_agent",
                    fingerprint = fingerprint,
                    locale = locale
                ),
            }
        }
        AcceptedKey::NoKey => t!("other_keys.accepted_no_key", locale = locale),
        AcceptedKey::NotKnown => t!("other_keys.accepted_not_known", locale = locale),
    }
    .into_owned()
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
        ConnectFailure::HostKeyChanged { hop: Some(hop), .. } => (
            t!(
                "connect_failure.host_key_changed_hop",
                locale = locale,
                hop = crate::way::hop(hop, locale)
            ),
            t!("connect_failure.todo_host_key_changed", locale = locale),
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
            KeyLoginProblem::HandleOnDisk => (
                t!("connect_failure.key_handle_on_disk", locale = locale),
                t!("connect_failure.todo_key_handle_on_disk", locale = locale),
            ),
            KeyLoginProblem::Refused => (
                t!("connect_failure.key_refused", locale = locale),
                t!("connect_failure.todo_key_refused", locale = locale),
            ),
            KeyLoginProblem::ProfileUnconfirmed => (
                t!("connect_failure.key_profile_unconfirmed", locale = locale),
                t!(
                    "connect_failure.todo_key_profile_unconfirmed",
                    locale = locale
                ),
            ),
        },
        ConnectFailure::OtherKeys { .. } => (
            t!("connect_failure.other_keys", locale = locale),
            t!("connect_failure.todo_other_keys", locale = locale),
        ),
        // The question was about the file with the shell settings, not
        // about the way.
        ConnectFailure::UnconfirmedWay { way } if way.shell_settings.is_some() => (
            t!("connect_failure.shell_not_confirmed", locale = locale),
            t!("connect_failure.todo_shell_not_confirmed", locale = locale),
        ),
        ConnectFailure::UnconfirmedWay { .. } => (
            t!("connect_failure.unconfirmed_way", locale = locale),
            t!("connect_failure.todo_unconfirmed_way", locale = locale),
        ),
        ConnectFailure::SecretWithheld { hop, weakness } => (
            match hop {
                Some(hop) => t!(
                    "connect_failure.secret_withheld_jump",
                    locale = locale,
                    hop = crate::way::hop(hop, locale)
                ),
                None => t!("connect_failure.secret_withheld", locale = locale),
            },
            std::borrow::Cow::Owned(withheld_todo(*weakness, locale)),
        ),
        ConnectFailure::ConnectionNotOurs => (
            t!("connect_failure.connection_not_ours", locale = locale),
            t!("connect_failure.todo_connection_not_ours", locale = locale),
        ),
        ConnectFailure::ConnectionNotProved => (
            t!("connect_failure.connection_not_proved", locale = locale),
            t!(
                "connect_failure.todo_connection_not_proved",
                locale = locale
            ),
        ),
        ConnectFailure::ShellSettings { problem } => (
            t!("connect_failure.shell_settings", locale = locale),
            match problem {
                ShellSettingsProblem::Unreadable => {
                    t!("connect_failure.todo_shell_unreadable", locale = locale)
                }
                ShellSettingsProblem::TooLarge => {
                    t!("connect_failure.todo_shell_too_large", locale = locale)
                }
                ShellSettingsProblem::NotText => {
                    t!("connect_failure.todo_shell_not_text", locale = locale)
                }
                ShellSettingsProblem::Changed => {
                    t!("connect_failure.todo_shell_changed", locale = locale)
                }
                ShellSettingsProblem::NotTaken => {
                    t!("connect_failure.todo_shell_not_taken", locale = locale)
                }
            },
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
            told_by,
            ..
        } => {
            let fingerprint = fingerprint.as_str();
            let line = match told_by {
                KeyToldBy::Handed => t!(
                    "connect_failure.fingerprint",
                    locale = locale,
                    fingerprint = fingerprint
                ),
                KeyToldBy::Terminal => t!(
                    "connect_failure.fingerprint_by_terminal",
                    locale = locale,
                    fingerprint = fingerprint
                ),
            };
            Some(line.into_owned())
        }
        ConnectFailure::HostKeyChanged {
            fingerprint: None, ..
        } => Some(t!("connect_failure.no_fingerprint", locale = locale).into_owned()),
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

/// What to do where a stored secret was withheld because the host key is
/// not really checked: which setting it was, and how to change it.
fn withheld_todo(weakness: HostKeyWeakness, locale: &str) -> String {
    match weakness {
        HostKeyWeakness::SettingsUnread => {
            t!("connect_failure.todo_withheld_unread", locale = locale)
        }
        HostKeyWeakness::StrictOff => {
            t!("connect_failure.todo_withheld_strict_off", locale = locale)
        }
        HostKeyWeakness::AcceptNew => {
            t!("connect_failure.todo_withheld_accept_new", locale = locale)
        }
        HostKeyWeakness::LocalhostUnchecked => {
            t!("connect_failure.todo_withheld_localhost", locale = locale)
        }
        HostKeyWeakness::DnsTrusted => t!("connect_failure.todo_withheld_dns", locale = locale),
        HostKeyWeakness::NoKnownHosts => {
            t!(
                "connect_failure.todo_withheld_no_known_hosts",
                locale = locale
            )
        }
        HostKeyWeakness::KnownHostsCommand => {
            t!("connect_failure.todo_withheld_command", locale = locale)
        }
        HostKeyWeakness::GssapiKeyExchange => {
            t!("connect_failure.todo_withheld_gssapi", locale = locale)
        }
    }
    .into_owned()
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
