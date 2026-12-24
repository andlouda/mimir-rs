//! What a failed call to the bus or the keyring means: only its kind, and
//! nothing of what was said ([`crate::keyring_system`], "Nothing secret is
//! said").

use crate::keyring::KeyringError;

/// What the keyring says when an item or collection is locked.
const IS_LOCKED: &str = "org.freedesktop.Secret.Error.IsLocked";
/// What it says when an item or collection does not exist.
const NO_SUCH_OBJECT: &str = "org.freedesktop.Secret.Error.NoSuchObject";

/// Why a call to an object came to nothing.
#[derive(Debug, Clone, Copy)]
pub(super) struct Failed {
    pub(super) kind: KeyringError,
    /// The object it was made to is not there: the one failure that says
    /// something about the object and not about the keyring.
    pub(super) gone: bool,
}

impl Failed {
    pub(super) fn of(error: &zbus::Error) -> Self {
        Self {
            kind: kind_of(error),
            gone: is_gone(error),
        }
    }
}

impl From<KeyringError> for Failed {
    fn from(kind: KeyringError) -> Self {
        Self { kind, gone: false }
    }
}

impl From<Failed> for KeyringError {
    fn from(failed: Failed) -> Self {
        failed.kind
    }
}

/// Whether an error says that the object of the call does not exist: in the
/// words of D-Bus, or in those of the Secret Service API.
fn is_gone(error: &zbus::Error) -> bool {
    use zbus::DBusError;
    match error {
        zbus::Error::MethodError(name, _, _) => is_gone_name(name.as_str()),
        zbus::Error::FDO(said) => is_gone_name(said.name().as_str()),
        _ => false,
    }
}

/// Whether an error reply of this name says that.
pub(super) fn is_gone_name(name: &str) -> bool {
    matches!(
        name,
        "org.freedesktop.DBus.Error.UnknownObject"
            | "org.freedesktop.DBus.Error.UnknownMethod"
            | NO_SUCH_OBJECT
    )
}

/// The kind of a failure, and nothing the keyring or the bus said.
///
/// An error reply is judged by its name, in whichever of its two shapes
/// zbus hands it over: which names it knows itself (`Error::FDO`) and which
/// it leaves as they came (`Error::MethodError`) has changed between its
/// versions.
pub(super) fn kind_of(error: &zbus::Error) -> KeyringError {
    use zbus::DBusError;
    match error {
        zbus::Error::MethodError(name, _, _) => kind_of_name(name.as_str()),
        zbus::Error::FDO(said) => kind_of_name(said.name().as_str()),
        zbus::Error::InputOutput(failed) if failed.kind() == std::io::ErrorKind::TimedOut => {
            KeyringError::Slow
        }
        zbus::Error::InputOutput(_) | zbus::Error::Address(_) | zbus::Error::Handshake(_) => {
            KeyringError::Missing
        }
        _ => KeyringError::Refused,
    }
}

/// The kind of an error reply of this name.
///
/// `NoReply` is what the bus says when the one that was asked left before
/// it answered: the keyring is gone, not slow. (Mimir's own waits are over
/// long before the bus gives up on a call.) A service the bus could not
/// start is a keyring that is not there.
pub(super) fn kind_of_name(name: &str) -> KeyringError {
    if name == IS_LOCKED {
        return KeyringError::Locked;
    }
    let Some(word) = name.strip_prefix("org.freedesktop.DBus.Error.") else {
        return KeyringError::Refused;
    };
    match word {
        "ServiceUnknown" | "NameHasNoOwner" | "NoReply" | "NoServer" | "Disconnected"
        | "IOError" => KeyringError::Missing,
        "Timeout" | "TimedOut" => KeyringError::Slow,
        word if word.starts_with("Spawn.") => KeyringError::Missing,
        _ => KeyringError::Refused,
    }
}
