//! The hardware key at a USB port: a FIDO2 key, spoken to over CTAP2.
//!
//! This is the one [`Authenticator`] that reaches a real device. It does as
//! little as it can: it finds the one key that is plugged in, asks it one
//! thing, and says what the key answered. Everything that keeps a key from
//! being locked is in the [`Guard`](crate::hardware_key::Guard), which is
//! the only caller; nothing here decides whether a PIN is sent, and nothing
//! here sends one a second time.
//!
//! - **One call, one try.** Making a credential and asking for the answer
//!   each hand the PIN to the key once (the library gets one PIN token for
//!   the call). A call that fails is over: nothing is repeated.
//! - **Asking for the tries costs none** and needs neither PIN nor touch.
//! - **Nothing is printed.** The library can write to the terminal while it
//!   waits for a touch; that is switched off. The window says "touch the
//!   key".
//! - **Nothing is kept.** The key is found anew for every call, so a key
//!   that was unplugged and plugged in again, or another key, is simply the
//!   key that is there now. No PIN, no token and no answer outlives a call.
//!   (The library copies the PIN while it works; those copies are not
//!   wiped by it. That is outside this module's hands.)
//! - **What the key says is data.** Its refusals come back as text of the
//!   library; they are read for the status code and passed on as one of
//!   the known kinds, or as "other" with that text for the guard to clean.
//!
//! A vault is opened by a key through the extension `hmac-secret`: the key
//! mixes a secret of the credential with the salt it is handed, and the 32
//! bytes that come out are what a way into the vault is made of. The
//! credential is not kept on the key (it is not "resident"): the vault
//! keeps it and hands it back with every question.
//!
//! **The PIN is bound into the credential where the key can do that**
//! (finding V-M2 of the audit of the vault, 25 December 2026). Mimir always
//! sends a PIN; but a key that speaks only CTAP 2.0 answers `hmac-secret`
//! with the same bytes whether a PIN came or not, so for such a key the PIN
//! protected nothing against whoever has the key and the files of the
//! vault. A new credential therefore asks for `credProtect` at level 3
//! (`userVerificationRequired`) where the key lists that extension, reads
//! back what the key granted, and reads the versions the key speaks
//! (`getInfo`, which costs no PIN and no touch). What came of it is said
//! with the credential ([`PinBound`]) and kept with the way.

use ctap_hid_fido2::fidokey::credential_management::credential_management_params::CredentialProtectionPolicy;
use ctap_hid_fido2::fidokey::get_assertion::Extension as AnswerExtension;
use ctap_hid_fido2::fidokey::make_credential::Extension as CredentialExtension;
use ctap_hid_fido2::fidokey::{GetAssertionArgsBuilder, MakeCredentialArgsBuilder};
use ctap_hid_fido2::public_key_credential_user_entity::PublicKeyCredentialUserEntity;
use ctap_hid_fido2::{Cfg, FidoKeyHid, FidoKeyHidFactory};

use crate::hardware_key::{Authenticator, KeyError, Made, PinBound, WithoutPin};
use crate::secrets::Secret;

/// What the credential is made for, as the key is told: every key answers
/// only for the credential and the name it was made with.
const USER_ID: &[u8] = b"mimir vault";
/// The challenge of a new credential. Nothing here checks the attestation
/// of a key (the vault trusts what opens it, not who made it), so the
/// challenge has nothing to protect.
const CHALLENGE: &[u8] = b"mimir vault: a new way in";
/// The extension that makes a credential answer only with the PIN, as a
/// key lists it in its `getInfo`.
const CRED_PROTECT: &str = "credProtect";
/// The version, in a key's `getInfo`, from which `hmac-secret` answers with
/// another secret with the PIN than without it.
const CTAP_2_1: &str = "FIDO_2_1";

/// The FIDO2 key that is plugged in.
pub struct UsbKey {
    settings: Cfg,
}

impl UsbKey {
    pub fn new() -> Self {
        let mut settings = Cfg::init();
        // Nothing of the talk with the key goes to the terminal: no traces,
        // and no line that asks for a touch.
        settings.enable_log = false;
        settings.enable_keep_alive_msg = false;
        settings.keep_alive_msg = String::new();
        Self { settings }
    }

    /// The key that is plugged in now.
    fn key(&self) -> Result<FidoKeyHid, KeyError> {
        FidoKeyHidFactory::create(&self.settings).map_err(|failure| refusal(&failure.to_string()))
    }
}

impl Default for UsbKey {
    fn default() -> Self {
        Self::new()
    }
}

impl Authenticator for UsbKey {
    fn pin_tries_left(&mut self) -> Result<u32, KeyError> {
        let left = self
            .key()?
            .get_pin_retries()
            .map_err(|failure| refusal(&failure.to_string()))?;
        // A count that is no count is not passed on as zero: zero would
        // mean "locked".
        u32::try_from(left).map_err(|_| KeyError::NotSupported)
    }

    fn make_credential(
        &mut self,
        pin: &Secret,
        relying_party: &str,
        name: &str,
    ) -> Result<Vec<u8>, KeyError> {
        // A credential as it always was: the key is not asked to bind its
        // PIN into it. Whoever needs a credential that answers without a
        // PIN (a touch as a "yes") comes this way, never the protected one.
        self.credential(pin, relying_party, name, Protect::No)
            .map(|made| made.credential)
    }

    fn make_protected_credential(
        &mut self,
        pin: &Secret,
        relying_party: &str,
        name: &str,
    ) -> Result<Made, KeyError> {
        self.credential(pin, relying_party, name, Protect::PinRequired)
    }

    fn answer_without_pin(
        &mut self,
        relying_party: &str,
        credential: &[u8],
        salt: &[u8; 32],
    ) -> WithoutPin {
        self.asked_without_pin(relying_party, credential, salt)
    }

    fn asks_without_pin(&self) -> bool {
        true
    }

    fn answer(
        &mut self,
        pin: &Secret,
        relying_party: &str,
        credential: &[u8],
        salt: &[u8; 32],
    ) -> Result<Secret, KeyError> {
        let pin = pin_text(pin)?;
        let key = self.key()?;
        let asked = GetAssertionArgsBuilder::new(relying_party, salt)
            .pin(pin)
            .credential_id(credential)
            .extensions(&[AnswerExtension::HmacSecret(Some(*salt))])
            .build();
        let answers = key
            .get_assertion_with_args(&asked)
            .map_err(|failure| refusal(&failure.to_string()))?;
        // The answer of the one credential that was named.
        let mut found = answers
            .into_iter()
            .flat_map(|answer| answer.extensions)
            .filter_map(|extension| match extension {
                AnswerExtension::HmacSecret(Some(output)) => Some(output),
                _ => None,
            });
        match (found.next(), found.next()) {
            (Some(output), None) => Ok(Secret::new(output.to_vec())),
            _ => Err(KeyError::NotSupported),
        }
    }
}

/// Whether a new credential is asked to answer only with the PIN.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Protect {
    /// `credProtect` level 3, where the key lists the extension: a way into
    /// the vault.
    PinRequired,
    /// Not asked for: a credential as before, and every credential that
    /// has to answer without a PIN.
    No,
}

/// The statuses of CTAP2 with which a key says "not without the PIN": no
/// credential is to be had without user verification (what `credProtect`
/// level 3 answers), and a PIN is required.
const NO_CREDENTIALS: u8 = 0x2E;
const PIN_REQUIRED: u8 = 0x36;
/// The status of CTAP2 for a credential the key did not make. Asked with
/// the PIN, [`NO_CREDENTIALS`] says the same.
const INVALID_CREDENTIAL: u8 = 0x22;

/// What an assertion without PIN that the library could not finish means.
/// A refusal only where the key's status is about the PIN
/// ([`NO_CREDENTIALS`], [`PIN_REQUIRED`]). Every other status says nothing
/// about it (the key was busy with a browser, an operation was denied, a
/// parameter was not liked, a vendor's own code), and so does no key, no
/// touch in time and a failure before the key answered: then it could not
/// be told, and a claim stays a claim (second review of 25 December 2026,
/// VH2-M1; before, any status counted as "refused" and was recorded as
/// proved).
fn without_pin_refused(words: &str) -> WithoutPin {
    match status_in(words) {
        Some(NO_CREDENTIALS | PIN_REQUIRED) => WithoutPin::Refused,
        Some(_) | None => WithoutPin::NotTold,
    }
}

/// What binds the PIN into a credential, from what the key granted and
/// the version it speaks. The granted protection counts first: it holds on
/// every key that grants it, whatever version the key names.
fn pin_bound(granted_level_3: bool, speaks_2_1: bool) -> PinBound {
    match (granted_level_3, speaks_2_1) {
        (true, _) => PinBound::Required,
        (false, true) => PinBound::ByVersion,
        (false, false) => PinBound::No,
    }
}

impl UsbKey {
    /// Makes a credential for `hmac-secret`. `protect` says whether the key
    /// is asked to bind its PIN into it (`credProtect` level 3): for a way
    /// into the vault yes; never for a credential that has to answer
    /// without a PIN, which such a key would refuse from then on (review of
    /// 25 December 2026, VH-M5). The parameter has no default: whoever
    /// makes a credential says which.
    fn credential(
        &mut self,
        pin: &Secret,
        relying_party: &str,
        name: &str,
        protect: Protect,
    ) -> Result<Made, KeyError> {
        let pin = pin_text(pin)?;
        let key = self.key()?;
        let mut extensions = vec![CredentialExtension::HmacSecret(Some(true))];
        let mut speaks_2_1 = false;
        if protect == Protect::PinRequired {
            // What the key says of itself, before the PIN goes anywhere:
            // this costs no try and no touch. A key that does not say is
            // not asked for a credential.
            let about = key
                .get_info()
                .map_err(|failure| refusal(&failure.to_string()))?;
            speaks_2_1 = about.versions.iter().any(|known| known == CTAP_2_1);
            // Asked for only where the key lists it: a key must pass over
            // an extension it does not know, but one that refused instead
            // would cost a second call with the PIN. (A key that lists it
            // and refuses it all the same is asked once more without it,
            // through the guard and only if no try was lost:
            // `Guard::protection_refused`.)
            if about.extensions.iter().any(|known| known == CRED_PROTECT) {
                extensions.push(CredentialExtension::CredProtect(Some(
                    CredentialProtectionPolicy::UserVerificationRequired,
                )));
            }
        }
        let user = PublicKeyCredentialUserEntity::new(Some(USER_ID), Some(name), Some(name));
        let wanted = MakeCredentialArgsBuilder::new(relying_party, CHALLENGE)
            .pin(pin)
            .user_entity(&user)
            .extensions(&extensions)
            .build();
        let made = key
            .make_credential_with_args(&wanted)
            .map_err(|failure| refusal(&failure.to_string()))?;
        // A key that made a credential without the extension cannot open a
        // vault with it.
        let answers = made
            .extensions
            .iter()
            .any(|extension| matches!(extension, CredentialExtension::HmacSecret(Some(true))));
        // What the key granted, read from what it signed: not what was
        // asked for.
        let granted = made.extensions.iter().any(|extension| {
            matches!(
                extension,
                CredentialExtension::CredProtect(Some(
                    CredentialProtectionPolicy::UserVerificationRequired
                ))
            )
        });
        let credential = made.credential_descriptor.id;
        if !answers || credential.is_empty() {
            return Err(KeyError::NotSupported);
        }
        Ok(Made {
            credential,
            pin: match protect {
                Protect::PinRequired => pin_bound(granted, speaks_2_1),
                Protect::No => PinBound::Unknown,
            },
        })
    }

    /// The assertion without PIN of [`Authenticator::answer_without_pin`].
    fn asked_without_pin(
        &mut self,
        relying_party: &str,
        credential: &[u8],
        salt: &[u8; 32],
    ) -> WithoutPin {
        let Ok(key) = self.key() else {
            return WithoutPin::NotTold;
        };
        // No PIN and no user verification: what anybody can ask who holds
        // the key and has read the credential and the salt from the head.
        let asked = GetAssertionArgsBuilder::new(relying_party, salt)
            .without_pin_and_uv()
            .credential_id(credential)
            .extensions(&[AnswerExtension::HmacSecret(Some(*salt))])
            .build();
        let answers = match key.get_assertion_with_args(&asked) {
            Ok(answers) => answers,
            Err(failure) => return without_pin_refused(&failure.to_string()),
        };
        let mut found = answers
            .into_iter()
            .flat_map(|answer| answer.extensions)
            .filter_map(|extension| match extension {
                AnswerExtension::HmacSecret(Some(output)) => Some(output),
                _ => None,
            });
        match (found.next(), found.next()) {
            (Some(output), None) => WithoutPin::Answered(Secret::new(output.to_vec())),
            // It answered without its part of the key, or with more than
            // one: that says nothing certain about the PIN.
            _ => WithoutPin::NotTold,
        }
    }
}

/// The PIN as the text the key is handed. The guard lets only text
/// through; a PIN that is none is refused here once more, without a word
/// to the key.
fn pin_text(pin: &Secret) -> Result<&str, KeyError> {
    std::str::from_utf8(pin.expose()).map_err(|_| KeyError::Other("the PIN is no text".to_owned()))
}

/// What a failure of the library means. The library says what the key
/// answered in words that start with the status code of CTAP2
/// (`response_status err = 0x31 …`), and has words of its own for a key
/// that is not there.
pub(crate) fn refusal(words: &str) -> KeyError {
    if let Some(status) = status_in(words) {
        return match status {
            // The PIN was wrong: one try is gone.
            0x31 => KeyError::WrongPin,
            // No tries are left.
            0x32 => KeyError::Locked,
            // Three wrong PINs in a row: no PIN until it is plugged in
            // again.
            0x34 => KeyError::NeedsReplug,
            // Nobody touched the key in time, or the wait was broken off.
            0x2D | 0x2F | 0x3A => KeyError::NotTouched,
            // The key has no PIN, or cannot do what was asked of it.
            0x01 | 0x16 | 0x26 | 0x2B | 0x2C | 0x35 | 0x3E => KeyError::NotSupported,
            // The credential that was named is none of this key's. (Every
            // call that asks for one sends the PIN, so this is not the "not
            // without the PIN" of `without_pin_refused`.)
            INVALID_CREDENTIAL | NO_CREDENTIALS => KeyError::NotThisKey,
            _ => KeyError::Other(words.to_owned()),
        };
    }
    if words.contains("FIDO device not found") || words.contains("Failed to open device") {
        return KeyError::NoKey;
    }
    KeyError::Other(words.to_owned())
}

/// The status code in the library's words for an answer of the key.
fn status_in(words: &str) -> Option<u8> {
    let after = words.split("response_status err = 0x").nth(1)?;
    let digits: String = after.chars().take_while(char::is_ascii_hexdigit).collect();
    // One or two digits: the library writes codes it has no words for
    // without a leading zero.
    if digits.is_empty() || digits.len() > 2 {
        return None;
    }
    u8::from_str_radix(&digits, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Nothing here talks to a key: these are the words of the library, as
    // its source writes them, and what they are read as.

    #[test]
    fn what_the_key_answers_is_read_by_its_status_code() {
        let said = |status: &str| refusal(&format!("response_status err = {status}"));
        assert_eq!(
            said("0x31 CTAP2_ERR_PIN_INVALID   PIN Invalid."),
            KeyError::WrongPin
        );
        assert_eq!(
            said("0x32 CTAP2_ERR_PIN_BLOCKED PIN Blocked."),
            KeyError::Locked
        );
        assert_eq!(
            said("0x34 CTAP2_ERR_PIN_AUTH_BLOCKED PIN authentication, pinAuth, blocked."),
            KeyError::NeedsReplug
        );
        for not_touched in [
            "0x2F CTAP2_ERR_USER_ACTION_TIMEOUT   Timeout waiting for user interaction.",
            "0x3A CTAP2_ERR_ACTION_TIMEOUT The current operation has timed out.",
            "0x2D CTAP2_ERR_KEEPALIVE_CANCEL  Pending keep alive was cancelled.",
        ] {
            assert_eq!(said(not_touched), KeyError::NotTouched, "{not_touched}");
        }
        for cannot in [
            "0x35 CTAP2_ERR_PIN_NOT_SET No PIN has been set.",
            "0x16 CTAP2_ERR_UNSUPPORTED_EXTENSION Unsupported extension.",
            "0x2B CTAP2_ERR_UNSUPPORTED_OPTION Unsupported option.",
            "0x01 CTAP1_ERR_INVALID_COMMAND The command is not a valid CTAP command.",
        ] {
            assert_eq!(said(cannot), KeyError::NotSupported, "{cannot}");
        }
    }

    // How a key says that another device made the credential: the words of
    // `get_status_message` in `ctapdef.rs` of the library (3.6.1), letter by
    // letter. Fails if `refusal` does not read 0x22 and 0x2E as
    // `NotThisKey`, or reads a wrong PIN as one.
    #[test]
    fn a_credential_of_another_key_is_told_from_a_wrong_pin() {
        let said = |status: &str| refusal(&format!("response_status err = {status}"));
        for not_mine in [
            "0x22 CTAP2_ERR_INVALID_CREDENTIAL    Credential not valid for the authenticator.",
            "0x2E CTAP2_ERR_NO_CREDENTIALS    No valid credentials provided.",
        ] {
            assert_eq!(said(not_mine), KeyError::NotThisKey, "{not_mine}");
        }
        for (other, read) in [
            ("0x31", KeyError::WrongPin),
            ("0x32", KeyError::Locked),
            ("0x34", KeyError::NeedsReplug),
            ("0x2F", KeyError::NotTouched),
        ] {
            assert_eq!(said(other), read, "{other}");
        }
        for unknown in ["0x27", "0x30", "0x33", "0x36", "0x02"] {
            assert!(matches!(said(unknown), KeyError::Other(_)), "{unknown}");
        }
    }

    #[test]
    fn a_refusal_that_only_looks_like_a_wrong_pin_is_not_one() {
        // A wrong PIN costs a try, and the guard counts it. Only the key's
        // own code for it is read as one: not a code that merely contains
        // it, not the pinAuth that did not verify, and not the word in a
        // text.
        for words in [
            "response_status err = 0x33 CTAP2_ERR_PIN_AUTH_INVALID PIN authentication failed.",
            "response_status err = 0x131",
            "response_status err = 0x3",
            "response_status err = 31",
            "CTAP2_ERR_PIN_INVALID",
            "PIN Invalid.",
            "",
        ] {
            assert!(
                matches!(refusal(words), KeyError::Other(_)),
                "{words:?} read as {:?}",
                refusal(words)
            );
        }
    }

    #[test]
    fn a_key_that_is_not_there_is_no_key_and_two_keys_are_something_else() {
        assert_eq!(refusal("FIDO device not found."), KeyError::NoKey);
        assert_eq!(refusal("Failed to open device."), KeyError::NoKey);
        // With two keys plugged in, Mimir does not choose one.
        assert!(matches!(
            refusal("Multiple FIDO devices found."),
            KeyError::Other(_)
        ));
    }

    #[test]
    fn a_code_the_library_has_no_words_for_is_passed_on_as_it_is() {
        match refusal("response_status err = 0xF2") {
            KeyError::Other(words) => assert!(words.contains("0xF2")),
            other => panic!("{other:?}"),
        }
    }

    // Finding V-M2. Fails if `pin_bound` calls a key that granted nothing
    // and speaks only CTAP 2.0 anything but `No` (so that the page would
    // not warn), or if the version counts for more than what was granted.
    #[test]
    fn what_binds_the_pin_is_what_the_key_granted_and_else_its_version() {
        assert_eq!(pin_bound(true, false), PinBound::Required);
        assert_eq!(pin_bound(true, true), PinBound::Required);
        assert_eq!(pin_bound(false, true), PinBound::ByVersion);
        assert_eq!(pin_bound(false, false), PinBound::No);
        assert!(PinBound::Required.holds() && PinBound::ByVersion.holds());
        assert!(!PinBound::No.holds() && !PinBound::Unknown.holds());
        // The words of the key's `getInfo`, as the library hands them on.
        assert_eq!(CRED_PROTECT, "credProtect");
        assert_eq!(CTAP_2_1, "FIDO_2_1");
    }

    // Review of 25 December 2026, VH-M1. Fails if a touch that did not
    // come, or a key that is gone, is read as "the key refused" (which
    // would be recorded as proved).
    #[test]
    fn only_an_answer_of_the_key_counts_as_a_refusal_without_pin() {
        let said = |words: &str| without_pin_refused(words);
        for refused in [
            "response_status err = 0x2E CTAP2_ERR_NO_CREDENTIALS",
            "response_status err = 0x36 CTAP2_ERR_PIN_REQUIRED",
        ] {
            assert!(matches!(said(refused), WithoutPin::Refused), "{refused}");
        }
        // Second review, VH2-M1: statuses that say nothing about the PIN.
        // Fails if any status of the key counts as a refusal again.
        for not_told in [
            "response_status err = 0x33 CTAP2_ERR_PIN_AUTH_INVALID",
            "response_status err = 0x06 CTAP1_ERR_CHANNEL_BUSY",
            "response_status err = 0x27 CTAP2_ERR_OPERATION_DENIED",
            "response_status err = 0x30 CTAP2_ERR_NOT_ALLOWED",
            "response_status err = 0x11 CTAP2_ERR_CBOR_UNEXPECTED_TYPE",
            "response_status err = 0x12 CTAP2_ERR_INVALID_CBOR",
            "response_status err = 0x14 CTAP2_ERR_MISSING_PARAMETER",
            "response_status err = 0x02 CTAP1_ERR_INVALID_PARAMETER",
            "response_status err = 0x7F CTAP1_ERR_OTHER",
            "response_status err = 0xF2",
            "response_status err = 0x35 CTAP2_ERR_PIN_NOT_SET",
            "response_status err = 0x2F CTAP2_ERR_USER_ACTION_TIMEOUT",
            "response_status err = 0x2D CTAP2_ERR_KEEPALIVE_CANCEL",
            "FIDO device not found.",
            "something the library says of itself",
            "",
        ] {
            assert!(matches!(said(not_told), WithoutPin::NotTold), "{not_told}");
        }
    }

    // Review of 25 December 2026, VH-M1. Fails if `pin_proved` lets the
    // claim of a key stand although the key gave the same answer without
    // the PIN, or calls a claim proved where nothing was tried.
    #[test]
    fn what_the_key_did_without_the_pin_counts_for_more_than_what_it_claims() {
        use crate::hardware_key::pin_proved;
        let with_pin = Secret::new(vec![7; 32]);
        let same = WithoutPin::Answered(Secret::new(vec![7; 32]));
        let other = WithoutPin::Answered(Secret::new(vec![8; 32]));
        for claimed in [
            PinBound::Required,
            PinBound::ByVersion,
            PinBound::No,
            PinBound::Unknown,
        ] {
            assert_eq!(pin_proved(claimed, &with_pin, &same), PinBound::No);
            assert_eq!(pin_proved(claimed, &with_pin, &other), PinBound::Proved);
            let refused = WithoutPin::Refused;
            assert_eq!(pin_proved(claimed, &with_pin, &refused), PinBound::Proved);
            let not_told = WithoutPin::NotTold;
            assert_eq!(pin_proved(claimed, &with_pin, &not_told), claimed);
        }
        assert!(PinBound::Proved.holds() && !PinBound::Proved.is_claim());
        assert!(PinBound::Required.is_claim() && PinBound::ByVersion.is_claim());
        assert_eq!(format!("{same:?}"), "Answered(..)");
    }

    // Fails if a wrong PIN, a touch that did not come, or a refusal after
    // which the tries could not be read is taken for "the key cannot do the
    // protection" (a second attempt would then follow a wrong PIN).
    #[test]
    fn only_a_plain_cannot_with_the_tries_read_is_tried_again_without_protection() {
        use crate::hardware_key::{protection_refused, Attempt, Held};
        let refused = |why, left| Attempt::<Made>::Refused { why, left };
        assert!(protection_refused(&refused(
            KeyError::NotSupported,
            Some(8)
        )));
        assert!(!protection_refused(&refused(KeyError::NotSupported, None)));
        assert!(!protection_refused(&refused(KeyError::WrongPin, Some(7))));
        assert!(!protection_refused(&refused(KeyError::NotTouched, Some(8))));
        assert!(!protection_refused(&refused(KeyError::NoKey, Some(8))));
        assert!(!protection_refused(&Attempt::<Made>::Held(Held::RunLimit)));
        let done = Attempt::Done(Made {
            credential: vec![1],
            pin: PinBound::Required,
        });
        assert!(!protection_refused(&done));
    }

    #[test]
    fn a_pin_that_is_no_text_reaches_no_key() {
        let pin = Secret::new(vec![0xff, 0xfe, 0x31, 0x32]);
        assert!(matches!(pin_text(&pin), Err(KeyError::Other(_))));
        let pin = Secret::new(b"not-a-real-pin".to_vec());
        assert_eq!(pin_text(&pin).ok(), Some("not-a-real-pin"));
    }
}
