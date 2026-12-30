//! Hardware keys: what keeps Mimir from ever locking one.
//!
//! The vault can be opened with a FIDO2 key. Such a key takes a PIN and
//! counts the wrong ones. It has eight tries; a wrong PIN takes one, and
//! the right PIN gives all eight back. After three wrong PINs in a row the
//! key takes none until it is unplugged and plugged in again. At zero it is
//! locked for good: then only a reset helps, and a reset wipes everything
//! on the key.
//!
//! Mimir must never be the reason for that. Every PIN on its way to a key
//! passes a [`Guard`], and the guard owns the key: nothing reaches it
//! around the guard. The guard has several safeguards, and each holds on
//! its own. Take one away and the others still stand.
//!
//! 1. **The count is read before every attempt**, from the key and at that
//!    moment. The guard keeps no count, so it sees what another program
//!    used up since it looked last.
//! 2. **The reserve.** With [`RESERVE`] tries or fewer nothing is sent. If
//!    the count cannot be read, or is one that no key has, nothing is sent
//!    either: no try is risked blind.
//! 3. **One call, one PIN.** A call sends the PIN it was handed at most
//!    once, byte for byte as it was typed. The guard borrows the PIN for
//!    the call and keeps nothing of it. It never repeats, and it never
//!    tries a second form: nothing is trimmed, nothing is put in another
//!    case or another encoding.
//! 4. **The limit of a run.** After [`WRONG_PER_RUN`] wrong PINs in one run
//!    of the program the guard sends no more, whatever the key's count says,
//!    and also to a key that is plugged in afterwards. A right PIN in
//!    between does not take a wrong one back.
//! 5. **What cannot be a PIN is not sent** and costs no try: nothing at
//!    all, fewer than four characters, more than 63 bytes, bytes that are
//!    no text, and text with a control character in it.
//! 6. **The user's extra yes.** Below [`ASK_BELOW`] tries nothing is sent
//!    unless the caller says that the user, with the number before their
//!    eyes, said "send it" for this very attempt. The guard does not
//!    remember a yes.
//! 7. **No way in for an AI client.** Nothing here is a message of the
//!    control interface or can be made from one: no tool starts an attempt
//!    and no tool carries a PIN. The only ways to a key are the two calls
//!    of the guard, and they take a PIN that somebody typed.
//! 8. **Never the third wrong PIN in a row.** The guard counts the wrong
//!    PINs it sent since the last right one and stops one before the key
//!    would ask to be plugged in again.
//!
//! The first seven are points 1 to 7 of the list in `docs/SPEC.md`
//! ("Ein Hardware-Schlüssel wird nie in die Sperre getrieben"). Point 8 of
//! that list, a vault that never hangs on one key alone, is held by the
//! vault and not here.
//!
//! # What counts as a wrong PIN
//!
//! The guard does not go by the key's word alone. After every refusal it
//! reads the count again, and a wrong PIN is any of these:
//!
//! - the key said so;
//! - a try is gone, whatever the key called its refusal (the third wrong
//!   PIN in a row comes back as "plug me in again", not as "wrong PIN");
//! - the key refused and the count cannot be read afterwards, so that
//!   nobody can say whether a try is gone.
//!
//! # What the guard cannot hold
//!
//! - Other programs send PINs to the same key. The guard sees what they
//!   used up, because it reads the count every time, but it cannot stop
//!   them. A key that another program locked is locked.
//! - Between reading the count and sending the PIN another program can
//!   take a try. That is one reason why the reserve is three tries and not
//!   one.
//! - The guard sees no wrong PIN that another program, or an earlier run
//!   of this one, sent since the key was plugged in. Its own wrong PIN can
//!   then be the third in a row. That costs one try and a replug; it locks
//!   nothing.
//! - The wrong PINs of a run are counted by the guard. Whoever makes a
//!   second guard in the same run starts that count anew: one guard for
//!   all keys, for as long as the program runs. Not one for each key: no
//!   key says which one it is before it was sent a PIN, and after a wrong
//!   one nobody knows which key refused it. The reserve holds for any
//!   number of guards and runs.

use std::fmt;

use zeroize::Zeroize;

use crate::secrets::Secret;

/// Never fewer tries than this are left on a key after Mimir used it.
pub const RESERVE: u32 = 3;
/// Below this many tries Mimir asks the user once more before it sends.
pub const ASK_BELOW: u32 = 5;
/// After this many wrong PINs in one run Mimir sends no more to any key.
pub const WRONG_PER_RUN: u32 = 2;

/// The tries of a key that was never wrong. FIDO2 gives a key no more, so
/// a higher count is a misreading.
const FULL: u32 = 8;
/// After this many wrong PINs in a row a key takes none until it is
/// plugged in again.
const REPLUG_AFTER: u32 = 3;
/// The fewest characters and the most bytes of a PIN, as FIDO2 sets them.
const MIN_PIN_CHARACTERS: usize = 4;
const MAX_PIN_BYTES: usize = 63;
/// The most characters of a key's own words that are passed on.
const MAX_WORDS: usize = 200;

// The numbers above lean on each other. Whoever changes one of them into
// something that takes a safeguard away is stopped here, before any test
// runs.
//
// A key that keeps the reserve is never locked.
const _: () = assert!(RESERVE >= 1);
// Above the reserve there are counts at which the user is asked first.
const _: () = assert!(RESERVE + 1 < ASK_BELOW);
// A full key is sent a PIN without a question.
const _: () = assert!(ASK_BELOW <= FULL);
// The wrong PINs of one run never make a key ask to be plugged in again.
const _: () = assert!(WRONG_PER_RUN < REPLUG_AFTER);

/// What makes the PIN of a key a part of what opens the vault, as the key
/// said when it made the credential of a way (finding V-M2 of the audit of
/// the vault, 25 December 2026).
///
/// Mimir always sends a PIN. Whether the key needs one is another matter:
/// under CTAP 2.0 the `hmac-secret` extension has one secret for each
/// credential ("CredRandom"; the only wording in the sources Mimir builds
/// with), and the answer of such a key is the same with and without the
/// PIN. Whoever has the files of the vault and the key then needs a touch
/// and no PIN.
///
/// What a key says of itself is a claim (`getInfo` is not signed, and the
/// extensions of a credential are not checked against an attestation). So
/// when a key is added Mimir asks it once more **without** the PIN, with
/// the same credential and salt ([`Authenticator::answer_without_pin`]),
/// and records what happened ([`pin_proved`]): that is knowledge. Only
/// where that could not be told (nobody touched the key a third time) the
/// claim is recorded, and the page says that it is one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinBound {
    /// Tried: asked without the PIN, the key refused or answered with
    /// other bytes. The PIN is part of what opens the vault.
    Proved,
    /// Not tried, the key says: it granted the extension `credProtect` at
    /// its level 3
    /// (`userVerificationRequired`): without the PIN the credential answers
    /// nothing at all.
    Required,
    /// Not tried, the key says: it did not grant that, and speaks CTAP 2.1
    /// (`FIDO_2_1` in its `getInfo`), which gives a credential two secrets:
    /// the answer with the PIN is another one than without.
    ByVersion,
    /// Tried: asked without the PIN, the key gave the same answer. Or not
    /// tried, and the key claims nothing. The PIN is not part of the answer.
    No,
    /// Not known: a way made before this was recorded, or a key that was
    /// not asked. Told like [`PinBound::No`].
    Unknown,
}

impl PinBound {
    /// Whether the PIN is part of what the key answers with, as far as the
    /// key said.
    pub fn holds(self) -> bool {
        matches!(
            self,
            PinBound::Proved | PinBound::Required | PinBound::ByVersion
        )
    }

    /// Whether that is only what the key says of itself: not tried.
    pub fn is_claim(self) -> bool {
        matches!(self, PinBound::Required | PinBound::ByVersion)
    }
}

/// What a key did when it was asked for its answer without the PIN.
pub enum WithoutPin {
    /// It answered: its key material for the salt, without any PIN.
    Answered(Secret),
    /// It refused, or answered without key material.
    Refused,
    /// It could not be told: nobody touched the key, the key is gone, or
    /// this is no key that can be asked so.
    NotTold,
}

impl fmt::Debug for WithoutPin {
    /// An answer is key material: never printed.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            WithoutPin::Answered(_) => "Answered(..)",
            WithoutPin::Refused => "Refused",
            WithoutPin::NotTold => "NotTold",
        })
    }
}

/// Whether a key refused to make a credential with the protection of its
/// PIN in a way that is worth one more attempt without it: the key said
/// "this I cannot do" (not "wrong PIN", not "nobody touched me"), and its
/// count of tries could be read afterwards, so that nobody guesses whether
/// a try is gone. Some keys list `credProtect` and refuse it for a
/// credential that is not kept on the key; such a key becomes a way in
/// without the protection, recorded and told as "not bound", instead of
/// failing with no reason.
pub fn protection_refused<T>(attempt: &Attempt<T>) -> bool {
    matches!(
        attempt,
        Attempt::Refused {
            why: KeyError::NotSupported,
            left: Some(_),
        }
    )
}

/// What binds the PIN of a key into its credential, from what the key
/// claimed and from what it did when it was asked without the PIN: the same
/// answer as with the PIN is "not bound", whatever the key claimed; a
/// refusal or another answer is proved; and where it could not be told, the
/// claim stands as a claim.
pub fn pin_proved(claimed: PinBound, with_pin: &Secret, without: &WithoutPin) -> PinBound {
    match without {
        WithoutPin::Answered(answer) if answer.expose() == with_pin.expose() => PinBound::No,
        WithoutPin::Answered(_) | WithoutPin::Refused => PinBound::Proved,
        WithoutPin::NotTold => claimed,
    }
}

/// A credential a key made for the vault, and what binds the PIN into it.
#[derive(Clone, PartialEq, Eq)]
pub struct Made {
    pub credential: Vec<u8>,
    pub pin: PinBound,
}

impl fmt::Debug for Made {
    /// A credential belongs in no log.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Made")
            .field("pin", &self.pin)
            .finish_non_exhaustive()
    }
}

/// A hardware key as Mimir asks it. The real one speaks CTAP2 over USB;
/// tests use a stand-in.
///
/// Whoever implements this sends each PIN it is handed once and as it is,
/// and keeps nothing of it. Everything that keeps a key from being locked
/// is in the [`Guard`], which is the only caller.
pub trait Authenticator: Send {
    /// How many PIN tries are left. Asking costs none.
    fn pin_tries_left(&mut self) -> Result<u32, KeyError>;

    /// Makes a credential for the vault. Takes one PIN try if the PIN is
    /// wrong.
    fn make_credential(
        &mut self,
        pin: &Secret,
        relying_party: &str,
        name: &str,
    ) -> Result<Vec<u8>, KeyError>;

    /// Makes a credential for the vault as [`Authenticator::make_credential`]
    /// does, asks the key to bind its PIN into it, and says what the key
    /// granted ([`PinBound`]). One call to the key with the PIN, as there.
    ///
    /// The default is for stand-ins that know nothing of this: it says
    /// [`PinBound::Unknown`], which is told as "not bound". The key at a
    /// USB port answers for real.
    fn make_protected_credential(
        &mut self,
        pin: &Secret,
        relying_party: &str,
        name: &str,
    ) -> Result<Made, KeyError> {
        self.make_credential(pin, relying_party, name)
            .map(|credential| Made {
                credential,
                pin: PinBound::Unknown,
            })
    }

    /// The key's answer for this credential and salt: 32 bytes of key
    /// material. Takes one PIN try if the PIN is wrong.
    fn answer(
        &mut self,
        pin: &Secret,
        relying_party: &str,
        credential: &[u8],
        salt: &[u8; 32],
    ) -> Result<Secret, KeyError>;

    /// Asks the key for the same answer with no PIN at all, to find out
    /// whether it gives one ([`pin_proved`]). No PIN is sent, so no try can
    /// be lost; the key wants a touch. The default is for stand-ins: it
    /// could not be told.
    fn answer_without_pin(
        &mut self,
        _relying_party: &str,
        _credential: &[u8],
        _salt: &[u8; 32],
    ) -> WithoutPin {
        WithoutPin::NotTold
    }

    /// Whether [`Authenticator::answer_without_pin`] really asks the key,
    /// which then waits for a touch: the window is told of a touch only
    /// where there is one. The default is for stand-ins, which ask nothing.
    fn asks_without_pin(&self) -> bool {
        false
    }
}

/// A key in a box is that key: the core holds the key of a run without
/// knowing of what kind it is, behind the one [`Guard`] of the run. Every
/// call goes on to the key as it came, once.
impl<A: Authenticator + ?Sized> Authenticator for Box<A> {
    fn pin_tries_left(&mut self) -> Result<u32, KeyError> {
        (**self).pin_tries_left()
    }

    fn make_credential(
        &mut self,
        pin: &Secret,
        relying_party: &str,
        name: &str,
    ) -> Result<Vec<u8>, KeyError> {
        (**self).make_credential(pin, relying_party, name)
    }

    // Passed on as well: the default would ask the key in the box for a
    // credential without the protection, and call it unknown.
    fn make_protected_credential(
        &mut self,
        pin: &Secret,
        relying_party: &str,
        name: &str,
    ) -> Result<Made, KeyError> {
        (**self).make_protected_credential(pin, relying_party, name)
    }

    fn answer_without_pin(
        &mut self,
        relying_party: &str,
        credential: &[u8],
        salt: &[u8; 32],
    ) -> WithoutPin {
        (**self).answer_without_pin(relying_party, credential, salt)
    }

    fn asks_without_pin(&self) -> bool {
        (**self).asks_without_pin()
    }

    fn answer(
        &mut self,
        pin: &Secret,
        relying_party: &str,
        credential: &[u8],
        salt: &[u8; 32],
    ) -> Result<Secret, KeyError> {
        (**self).answer(pin, relying_party, credential, salt)
    }
}

/// Why a key did not do what it was asked.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    /// No key is plugged in, or it went away.
    #[error("no hardware key is plugged in")]
    NoKey,
    /// The PIN was wrong; one try is gone.
    #[error("the PIN of the hardware key was wrong")]
    WrongPin,
    /// The key takes no PIN until it is plugged in again.
    #[error("the hardware key takes no PIN until it is plugged in again")]
    NeedsReplug,
    /// The key is locked for good.
    #[error("the hardware key is locked")]
    Locked,
    /// The user did not touch the key in time.
    #[error("the hardware key was not touched in time")]
    NotTouched,
    /// The key cannot do what the vault needs.
    #[error("the hardware key cannot do what the vault needs")]
    NotSupported,
    /// The key does not know the credential it was asked for: another
    /// device made it, or the key was reset since.
    #[error("the hardware key does not know this credential")]
    NotThisKey,
    /// Anything else, as one plain line that holds no secret.
    #[error("the hardware key failed: {0}")]
    Other(String),
}

/// Why Mimir did not send a PIN to the key. Nothing was sent, no try is
/// gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Held {
    /// The count of tries could not be read: nothing is risked blind.
    /// [`Guard::tries_left`] says why it could not.
    TriesUnknown,
    /// Only the reserve is left. `left` is zero for a key that is locked.
    Reserve { left: u32 },
    /// Too many wrong PINs in this run.
    RunLimit,
    /// What was typed cannot be a PIN (empty, shorter than four
    /// characters, longer than 63 bytes, no text, or text with a control
    /// character).
    NotAPin,
    /// Few tries are left and the user has not said "send it" for this
    /// very attempt.
    Unconfirmed { left: u32 },
}

/// What came of an attempt.
#[must_use]
pub enum Attempt<T> {
    Done(T),
    /// Not sent.
    Held(Held),
    /// Sent, and the key refused; `left` is the count read afterwards,
    /// `None` if it could not be read.
    Refused {
        why: KeyError,
        left: Option<u32>,
    },
}

impl<T> fmt::Debug for Attempt<T> {
    /// Says what came of the attempt and never what it brought: an answer
    /// is key material, and a credential belongs in no log either.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Attempt::Done(_) => formatter.write_str("Done(..)"),
            Attempt::Held(held) => formatter.debug_tuple("Held").field(held).finish(),
            Attempt::Refused { why, left } => formatter
                .debug_struct("Refused")
                .field("why", why)
                .field("left", left)
                .finish(),
        }
    }
}

/// Stands between Mimir and one key for one run of the program and lets
/// no call through that could lock the key.
///
/// The guard owns the key and hands it to nobody. It keeps two numbers and
/// nothing else: no PIN, no count of the key, no answer.
pub struct Guard<A: Authenticator> {
    key: A,
    /// The wrong PINs this guard sent in this run. Nothing takes one back.
    wrong: u32,
    /// The wrong PINs this guard sent in a row, since the last right one.
    in_a_row: u32,
    /// Who is told that a PIN goes to the key now, if anybody. It is told
    /// that and nothing else, and what it does decides nothing here.
    before_sending: Option<Box<dyn FnMut() + Send>>,
    /// Whether the last PIN this guard sent took a try, or cannot be shown
    /// to have taken none ([`Guard::protection_refused`]).
    took_a_try: bool,
}

impl<A: Authenticator> fmt::Debug for Guard<A> {
    /// The two numbers of the guard. The key is not printed: what a key
    /// would print of itself is not for the guard to decide.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Guard")
            .field("wrong", &self.wrong)
            .field("in_a_row", &self.in_a_row)
            .finish_non_exhaustive()
    }
}

impl<A: Authenticator> Guard<A> {
    /// The guard of this key for this run. Make one for each key and keep
    /// it for as long as the program runs: a second one for the same key
    /// would count the wrong PINs of the run anew.
    pub fn new(key: A) -> Self {
        Self {
            key,
            wrong: 0,
            in_a_row: 0,
            before_sending: None,
            took_a_try: false,
        }
    }

    /// Has the guard say so each time a PIN really goes to the key, right
    /// before it does: from then on the key waits to be touched. Nothing
    /// is said for an attempt that is held. What is said carries nothing
    /// of the PIN.
    pub fn tell_before_sending(&mut self, tell: Box<dyn FnMut() + Send>) {
        self.before_sending = Some(tell);
    }

    /// The tries that are left, read from the key now.
    ///
    /// A count above the eight that a key has is not believed: it comes
    /// back as [`KeyError::NotSupported`], and no PIN is sent on it.
    pub fn tries_left(&mut self) -> Result<u32, KeyError> {
        match self.key.pin_tries_left() {
            Ok(left) if left > FULL => Err(KeyError::NotSupported),
            Ok(left) => Ok(left),
            Err(why) => Err(passed_on(why, None)),
        }
    }

    /// Whether an attempt with this many tries left needs the user's
    /// extra yes. (With the reserve or less the yes does not help: nothing
    /// is sent at all.)
    pub fn asks_first(left: u32) -> bool {
        left < ASK_BELOW
    }

    /// Whether this guard sends no PIN to its key any more in this run:
    /// the run has had its wrong PINs (safeguard 4), or one more wrong PIN
    /// in a row would make the key ask to be plugged in again
    /// (safeguard 8). An attempt would come back as [`Held::RunLimit`].
    ///
    /// Only read: the key is asked nothing, and nothing of the guard
    /// changes. The two checks of an attempt do not ask here; they stand
    /// for themselves.
    pub fn run_is_over(&self) -> bool {
        self.wrong >= WRONG_PER_RUN || self.in_a_row.saturating_add(1) >= REPLUG_AFTER
    }

    /// One attempt with a PIN the user has just typed for it. `confirmed`
    /// is the user's extra yes for exactly this attempt.
    pub fn make_credential(
        &mut self,
        pin: &Secret,
        confirmed: bool,
        relying_party: &str,
        name: &str,
    ) -> Attempt<Vec<u8>> {
        self.attempt(pin, confirmed, |key| {
            key.make_credential(pin, relying_party, name)
        })
    }

    /// One attempt with a PIN the user has just typed for it, for a
    /// credential the key is asked to bind its PIN into
    /// ([`Authenticator::make_protected_credential`]). `confirmed` is the
    /// user's extra yes for exactly this attempt.
    pub fn make_protected_credential(
        &mut self,
        pin: &Secret,
        confirmed: bool,
        relying_party: &str,
        name: &str,
    ) -> Attempt<Made> {
        self.attempt(pin, confirmed, |key| {
            key.make_protected_credential(pin, relying_party, name)
        })
    }

    /// One attempt with a PIN the user has just typed for it. `confirmed`
    /// is the user's extra yes for exactly this attempt.
    pub fn answer(
        &mut self,
        pin: &Secret,
        confirmed: bool,
        relying_party: &str,
        credential: &[u8],
        salt: &[u8; 32],
    ) -> Attempt<Secret> {
        self.attempt(pin, confirmed, |key| {
            key.answer(pin, relying_party, credential, salt)
        })
    }

    /// Asks the key for its answer without a PIN
    /// ([`Authenticator::answer_without_pin`]). No PIN is on its way, so
    /// none of the safeguards of an attempt applies: nothing here can cost
    /// a try. Where the key is really asked it waits for a touch, and
    /// whoever listens is told so, as before every touch: the window counts
    /// what the key does (`docs/SPEC.md`, "Nach der Prüfung des Tresors").
    pub fn answer_without_pin(
        &mut self,
        relying_party: &str,
        credential: &[u8],
        salt: &[u8; 32],
    ) -> WithoutPin {
        if self.key.asks_without_pin() {
            if let Some(tell) = &mut self.before_sending {
                tell();
            }
        }
        self.key.answer_without_pin(relying_party, credential, salt)
    }

    /// Whether the key refused the attempt that just came back, a
    /// credential with the protection of its PIN, in a way that is worth
    /// one more attempt without the protection: [`protection_refused`], and
    /// the PIN that went with it took no try. "The count could be read"
    /// alone does not say that: a key that answers "this I cannot do" and
    /// counts a try all the same was sent a wrong PIN, and the same PIN
    /// does not go a second time (second review of 25 December 2026,
    /// VH2-L4).
    pub fn protection_refused<T>(&self, attempt: &Attempt<T>) -> bool {
        protection_refused(attempt) && !self.took_a_try
    }

    /// Whether the key answered the attempt that just came back with "this
    /// credential is not mine", and that is all that happened: its count
    /// could be read afterwards, and no try is gone. Only then is it known
    /// to be another key than the one that made the credential
    /// (`crate::secrets::Vault::tell_apart`); a refusal under the same name
    /// that cost a try may have been a wrong PIN.
    pub fn not_this_key<T>(&self, attempt: &Attempt<T>) -> bool {
        let said = matches!(
            attempt,
            Attempt::Refused {
                why: KeyError::NotThisKey,
                left: Some(_),
            }
        );
        said && !self.took_a_try
    }

    /// The one way to the key. Every safeguard is a check of its own that
    /// asks nothing of the others, and `send` is something that can be
    /// called once and no more.
    fn attempt<T>(
        &mut self,
        pin: &Secret,
        confirmed: bool,
        send: impl FnOnce(&mut A) -> Result<T, KeyError>,
    ) -> Attempt<T> {
        // Safeguard 5: what cannot be a PIN reaches no key. The key is not
        // even asked for its count.
        if !could_be_a_pin(pin) {
            return Attempt::Held(Held::NotAPin);
        }
        // Safeguard 4: the run has had its wrong PINs. The count of the
        // key is not looked at: nothing it says changes this.
        if self.wrong >= WRONG_PER_RUN {
            return Attempt::Held(Held::RunLimit);
        }
        // Safeguard 8: one more wrong PIN in a row, and the key would take
        // none until it is plugged in again. `WRONG_PER_RUN` gives this
        // already, since it is smaller than `REPLUG_AFTER` and a run of
        // wrong PINs is never longer than all wrong PINs together. It is
        // counted and checked by itself all the same, so that a later
        // change to the limit of a run cannot take it away unseen.
        if self.in_a_row.saturating_add(1) >= REPLUG_AFTER {
            return Attempt::Held(Held::RunLimit);
        }
        // Safeguard 1: the count comes from the key, now. Safeguard 2:
        // without a count nothing is sent, and with the reserve or less
        // nothing is sent.
        let Ok(left) = self.tries_left() else {
            return Attempt::Held(Held::TriesUnknown);
        };
        if left <= RESERVE {
            return Attempt::Held(Held::Reserve { left });
        }
        // Safeguard 6: few tries are left, and the user has not said yes
        // to this attempt.
        if Self::asks_first(left) && !confirmed {
            return Attempt::Held(Held::Unconfirmed { left });
        }
        // Every check is passed: the PIN goes now, and the key will wait
        // to be touched. Whoever listens is told that and nothing else.
        if let Some(tell) = &mut self.before_sending {
            tell();
        }
        // Safeguard 3: sent once. Whatever comes back, nothing is sent
        // again, and the PIN stays with the caller.
        match send(&mut self.key) {
            Ok(done) => {
                self.in_a_row = 0;
                self.took_a_try = false;
                Attempt::Done(done)
            }
            Err(why) => {
                let after = self.tries_left().ok();
                // A wrong PIN is what the key calls one, what took a try
                // under any other name, and what cannot be shown to have
                // taken none.
                let gone = after.is_none_or(|now| now < left);
                self.took_a_try = why == KeyError::WrongPin || gone;
                if why == KeyError::WrongPin || gone {
                    self.wrong = self.wrong.saturating_add(1);
                    self.in_a_row = self.in_a_row.saturating_add(1);
                }
                Attempt::Refused {
                    why: passed_on(why, Some(pin)),
                    left: after,
                }
            }
        }
    }
}

/// Whether what was typed could be the PIN of a key: text of at least four
/// characters and at most 63 bytes, without a control character.
///
/// A control character is a key that was pressed, not a character of a
/// PIN: an Enter that slipped in would cost a try for certain. A zero byte
/// would end the PIN on its way to the key, and another PIN would arrive
/// than the one that was typed.
fn could_be_a_pin(pin: &Secret) -> bool {
    let bytes = pin.expose();
    if bytes.len() > MAX_PIN_BYTES {
        return false;
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    text.chars().count() >= MIN_PIN_CHARACTERS && !text.chars().any(char::is_control)
}

/// A refusal as it is passed on. The key's own words are data from a
/// device and from the code that speaks to it: they are passed on as one
/// plain line of limited length. Words that repeat the PIN of the attempt
/// are not passed on at all. What came from the key is wiped either way.
fn passed_on(why: KeyError, pin: Option<&Secret>) -> KeyError {
    let mut words = match why {
        KeyError::Other(words) => words,
        other => return other,
    };
    let repeats_the_pin = pin.is_some_and(|pin| holds(words.as_bytes(), pin.expose()));
    let line = if repeats_the_pin {
        String::new()
    } else {
        one_line(&words)
    };
    words.zeroize();
    KeyError::Other(line)
}

/// Whether `part` stands somewhere in `whole`.
fn holds(whole: &[u8], part: &[u8]) -> bool {
    !part.is_empty() && whole.windows(part.len()).any(|window| window == part)
}

/// The first line of `words` without control characters and without
/// characters that turn the direction of writing or take no room, without
/// spaces around it, cut to `MAX_WORDS` characters.
fn one_line(words: &str) -> String {
    let line: String = words
        .chars()
        .take_while(|character| !breaks_line(*character))
        .filter(|character| !mimir_proto::hidden::is_hidden(*character))
        .take(MAX_WORDS)
        .collect();
    line.trim().to_owned()
}

/// A line break in any of its forms.
fn breaks_line(character: char) -> bool {
    matches!(
        character,
        '\n' | '\r' | '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}'
    )
}
