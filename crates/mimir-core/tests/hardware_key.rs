//! The hardware key: the safeguards that keep Mimir from ever locking one.
//!
//! A FIDO2 key locks its PIN for good after eight wrong ones. Every test
//! here stands for one way in which Mimir could become the reason for
//! that, and holds that it does not. No real key is asked: a stand-in
//! counts like one and records every PIN it is sent.
//!
//! No PIN in this file is anyone's: the words are made up for the tests.

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use mimir_core::hardware_key::{
    Attempt, Authenticator, Guard, Held, KeyError, ASK_BELOW, RESERVE, WRONG_PER_RUN,
};
use mimir_core::secrets::Secret;

const RIGHT: &str = "not-a-real-pin";
const WRONG: &str = "not-the-pin";
const ALSO_WRONG: &str = "not-the-pin-either";
const RELYING_PARTY: &str = "vault.example";
const NAME: &str = "a vault of the tests";
const SALT: [u8; 32] = [7; 32];
/// What the stand-in hands out as a credential and as its answer.
const CREDENTIAL: &[u8] = b"not-a-real-credential";
const ANSWER: &[u8] = b"not-a-real-answer-of-a-real-key!";

/// The tries of a key that was never wrong.
const FULL: u32 = 8;
/// After this many wrong PINs in a row a key takes none until it is
/// plugged in again.
const REPLUG_AFTER: usize = 3;

/// One byte more than a PIN may have.
const TOO_LONG: &[u8] = &[b'a'; 64];
/// What cannot be a PIN.
const NONSENSE: [&[u8]; 8] = [
    // Nothing at all.
    b"",
    // Three characters.
    b"123",
    // Three characters as well, though six bytes.
    "äöü".as_bytes(),
    TOO_LONG,
    // No text.
    b"\xff\xfe\xfd\xfc",
    // A line break is a key that was pressed, not a character of a PIN.
    b"1234\n",
    // A zero byte ends a PIN on its way to the key: what follows would be
    // cut off and another PIN be sent than the one that was typed.
    b"12\x0034",
    b"\t\t\t\t",
];

/// Who sent a wrong PIN.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Who {
    /// The guard of this run of the program.
    ThisGuard,
    /// Another program, or an earlier run of this one.
    Elsewhere,
}

/// What the stand-in was asked through the interface of a key, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Seen {
    /// Its count, and what it said (`None`: it did not say).
    Count(Option<u32>),
    /// A PIN.
    Pin(Vec<u8>),
}

/// What a call named to the key apart from the PIN.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Asked {
    Credential {
        relying_party: String,
        name: String,
    },
    Answer {
        relying_party: String,
        credential: Vec<u8>,
        salt: [u8; 32],
    },
}

/// What a test compares before and after a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct State {
    left: u32,
    needs_replug: bool,
    /// How many PINs the key was sent so far.
    pins: usize,
}

struct Inside {
    right: Vec<u8>,
    left: u32,
    /// The wrong PINs in a row, since the last right one and since the key
    /// was plugged in, and who sent each.
    row: Vec<Who>,
    needs_replug: bool,
    plugged: bool,
    /// A count the key claims in the place of its own.
    claims: Option<u32>,
    /// Whether the next readings of the count fail, the next one first.
    mute: VecDeque<bool>,
    /// The key goes away when the next PIN arrives.
    leaves: bool,
    /// Nobody touches the key at the next PIN it finds right.
    untouched: bool,
    /// What the key says to the next PIN without looking at it.
    says: Option<KeyError>,
    seen: Vec<Seen>,
    pins: Vec<Vec<u8>>,
    asked: Vec<Asked>,
}

impl Inside {
    /// Counts like a FIDO2 key: a wrong PIN takes a try, the right one
    /// gives all back, the third wrong one in a row asks for a replug, and
    /// at zero the key is locked.
    fn take(&mut self, pin: &[u8], who: Who) -> Result<(), KeyError> {
        if !self.plugged {
            return Err(KeyError::NoKey);
        }
        if self.left == 0 {
            return Err(KeyError::Locked);
        }
        if self.needs_replug {
            return Err(KeyError::NeedsReplug);
        }
        if pin == self.right.as_slice() {
            self.left = FULL;
            self.row.clear();
            return Ok(());
        }
        self.left -= 1;
        self.row.push(who);
        if self.left == 0 {
            Err(KeyError::Locked)
        } else if self.row.len() >= REPLUG_AFTER {
            // A real key says this in the place of "wrong PIN", and the
            // try is gone all the same.
            self.needs_replug = true;
            Err(KeyError::NeedsReplug)
        } else {
            Err(KeyError::WrongPin)
        }
    }

    /// A PIN that arrived through the interface of a key.
    fn sent(&mut self, pin: &Secret) -> Result<(), KeyError> {
        self.seen.push(Seen::Pin(pin.expose().to_vec()));
        self.pins.push(pin.expose().to_vec());
        if self.leaves {
            self.leaves = false;
            self.plugged = false;
            return Err(KeyError::NoKey);
        }
        if let Some(says) = self.says.take() {
            return Err(says);
        }
        self.take(pin.expose(), Who::ThisGuard)?;
        if self.untouched {
            // The PIN was right, the count is full again, and the key
            // waited for a finger that did not come.
            self.untouched = false;
            return Err(KeyError::NotTouched);
        }
        Ok(())
    }
}

/// A key that is none: it counts like a FIDO2 key and remembers what it
/// was sent. A clone is the same key, so a test keeps one to look at while
/// the guard owns the other.
#[derive(Clone)]
struct StandIn(Arc<Mutex<Inside>>);

impl StandIn {
    /// A key with all its tries.
    fn new() -> Self {
        Self::with(RIGHT.as_bytes(), FULL)
    }

    /// A key on which other programs left this many tries.
    fn with_tries(left: u32) -> Self {
        Self::with(RIGHT.as_bytes(), left)
    }

    /// A key with all its tries and this PIN.
    fn with_pin(right: &[u8]) -> Self {
        Self::with(right, FULL)
    }

    fn with(right: &[u8], left: u32) -> Self {
        Self(Arc::new(Mutex::new(Inside {
            right: right.to_vec(),
            left,
            row: Vec::new(),
            needs_replug: false,
            plugged: true,
            claims: None,
            mute: VecDeque::new(),
            leaves: false,
            untouched: false,
            says: None,
            seen: Vec::new(),
            pins: Vec::new(),
            asked: Vec::new(),
        })))
    }

    fn inside(&self) -> MutexGuard<'_, Inside> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn left(&self) -> u32 {
        self.inside().left
    }

    fn locked(&self) -> bool {
        self.inside().left == 0
    }

    fn needs_replug(&self) -> bool {
        self.inside().needs_replug
    }

    fn state(&self) -> State {
        let inside = self.inside();
        State {
            left: inside.left,
            needs_replug: inside.needs_replug,
            pins: inside.pins.len(),
        }
    }

    /// Everything the key was asked, in order.
    fn seen(&self) -> Vec<Seen> {
        self.inside().seen.clone()
    }

    /// Every PIN the key was sent, in order.
    fn pins(&self) -> Vec<Vec<u8>> {
        self.inside().pins.clone()
    }

    /// The PINs the key was sent after the first `already`.
    fn pins_after(&self, already: usize) -> Vec<Vec<u8>> {
        self.inside().pins[already..].to_vec()
    }

    fn asked(&self) -> Vec<Asked> {
        self.inside().asked.clone()
    }

    /// The wrong PINs in a row that the key counts now.
    fn row(&self) -> Vec<Who> {
        self.inside().row.clone()
    }

    /// How many of them the guard of this run sent.
    fn row_of_this_guard(&self) -> usize {
        let inside = self.inside();
        inside
            .row
            .iter()
            .filter(|who| **who == Who::ThisGuard)
            .count()
    }

    /// Another program sends a wrong PIN. It is careless, not a vandal: it
    /// leaves the last try alone. A key that another program locked says
    /// nothing about the guard.
    fn another_program_gets_the_pin_wrong(&self) {
        let mut inside = self.inside();
        if inside.left > 1 {
            let _ = inside.take(b"the wrong pin of another program", Who::Elsewhere);
        }
    }

    fn another_program_gets_the_pin_right(&self) {
        let mut inside = self.inside();
        let right = inside.right.clone();
        let _ = inside.take(&right, Who::Elsewhere);
    }

    /// Other programs got the PIN wrong until this many tries were left,
    /// and the key was plugged in again since.
    fn another_program_leaves(&self, left: u32) {
        let mut inside = self.inside();
        inside.left = left;
        inside.row.clear();
        inside.needs_replug = false;
    }

    fn unplug(&self) {
        self.inside().plugged = false;
    }

    /// Plugged in, the key counts its wrong PINs in a row anew. The tries
    /// that are gone stay gone.
    fn plug(&self) {
        let mut inside = self.inside();
        inside.plugged = true;
        inside.row.clear();
        inside.needs_replug = false;
    }

    fn replug(&self) {
        self.unplug();
        self.plug();
    }

    /// The program is started anew with a guard of its own: what the guard
    /// before it sent is, for the new one, sent by somebody else.
    fn a_new_run_begins(&self) {
        let mut inside = self.inside();
        inside.row.fill(Who::Elsewhere);
    }

    /// The key claims this count whatever its own is.
    fn claims_tries(&self, claimed: u32) {
        self.inside().claims = Some(claimed);
    }

    /// Whether the next readings of the count fail (`true`), the next one
    /// first. Readings after these work again.
    fn mute_next(&self, readings: &[bool]) {
        self.inside().mute = readings.iter().copied().collect();
    }

    fn leaves_at_the_next_pin(&self) {
        self.inside().leaves = true;
    }

    fn nobody_touches_it_once(&self) {
        self.inside().untouched = true;
    }

    fn says_once(&self, refusal: KeyError) {
        self.inside().says = Some(refusal);
    }

    /// Forgets what was planned for calls that did not come.
    fn nothing_is_planned(&self) {
        let mut inside = self.inside();
        inside.mute.clear();
        inside.leaves = false;
        inside.untouched = false;
        inside.says = None;
    }
}

impl Authenticator for StandIn {
    fn pin_tries_left(&mut self) -> Result<u32, KeyError> {
        let mut inside = self.inside();
        let mute = inside.mute.pop_front().unwrap_or(false);
        let said = if !inside.plugged {
            Err(KeyError::NoKey)
        } else if mute {
            Err(KeyError::Other("the key did not say its count".to_owned()))
        } else {
            Ok(inside.claims.unwrap_or(inside.left))
        };
        inside.seen.push(Seen::Count(said.clone().ok()));
        said
    }

    fn make_credential(
        &mut self,
        pin: &Secret,
        relying_party: &str,
        name: &str,
    ) -> Result<Vec<u8>, KeyError> {
        let mut inside = self.inside();
        inside.asked.push(Asked::Credential {
            relying_party: relying_party.to_owned(),
            name: name.to_owned(),
        });
        inside.sent(pin)?;
        Ok(CREDENTIAL.to_vec())
    }

    fn answer(
        &mut self,
        pin: &Secret,
        relying_party: &str,
        credential: &[u8],
        salt: &[u8; 32],
    ) -> Result<Secret, KeyError> {
        let mut inside = self.inside();
        inside.asked.push(Asked::Answer {
            relying_party: relying_party.to_owned(),
            credential: credential.to_vec(),
            salt: *salt,
        });
        inside.sent(pin)?;
        Ok(Secret::new(ANSWER.to_vec()))
    }
}

/// The two calls that send a PIN. Every safeguard holds for both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Credential,
    Answer,
}

const WAYS: [Way; 2] = [Way::Credential, Way::Answer];

/// What came of an attempt, without what it brought: that the credential
/// and the answer are the key's is checked where the attempt is made.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Outcome {
    Done,
    Held(Held),
    Refused { why: KeyError, left: Option<u32> },
}

fn outcome<T>(attempt: Attempt<T>, brought: impl FnOnce(T)) -> Outcome {
    match attempt {
        Attempt::Done(done) => {
            brought(done);
            Outcome::Done
        }
        Attempt::Held(held) => Outcome::Held(held),
        Attempt::Refused { why, left } => Outcome::Refused { why, left },
    }
}

/// One attempt with these bytes as the PIN.
fn attempt_bytes(guard: &mut Guard<StandIn>, way: Way, typed: &[u8], confirmed: bool) -> Outcome {
    let pin = Secret::new(typed.to_vec());
    match way {
        Way::Credential => outcome(
            guard.make_credential(&pin, confirmed, RELYING_PARTY, NAME),
            |credential| assert_eq!(credential, CREDENTIAL),
        ),
        Way::Answer => outcome(
            guard.answer(&pin, confirmed, RELYING_PARTY, CREDENTIAL, &SALT),
            |answer| assert_eq!(answer.expose(), ANSWER),
        ),
    }
}

/// One attempt with this PIN.
fn attempt(guard: &mut Guard<StandIn>, way: Way, typed: &str, confirmed: bool) -> Outcome {
    attempt_bytes(guard, way, typed.as_bytes(), confirmed)
}

fn wrong_pin(left: u32) -> Outcome {
    Outcome::Refused {
        why: KeyError::WrongPin,
        left: Some(left),
    }
}

fn no_pins() -> Vec<Vec<u8>> {
    Vec::new()
}

/// Whether every PIN the key was sent came right after a reading of its
/// count, and that reading said more than the reserve.
fn every_pin_follows_a_reading(seen: &[Seen]) -> bool {
    seen.iter().enumerate().all(|(place, what)| match what {
        Seen::Count(_) => true,
        Seen::Pin(_) => {
            place > 0 && matches!(&seen[place - 1], Seen::Count(Some(left)) if *left > RESERVE)
        }
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

// Safeguard 1: the count is read from the key before every attempt.

#[test]
fn the_count_is_read_from_the_key_before_every_attempt_and_never_remembered() {
    for way in WAYS {
        let key = StandIn::new();
        let mut guard = Guard::new(key.clone());
        // The guard meets a key with all its tries, and the PIN is right.
        assert_eq!(attempt(&mut guard, way, RIGHT, false), Outcome::Done);

        // Other programs use tries up, down to the reserve. A guard that
        // went by what it read before would see a full key and send.
        key.another_program_leaves(RESERVE);
        let sent = key.pins();
        assert_eq!(
            attempt(&mut guard, way, RIGHT, true),
            Outcome::Held(Held::Reserve { left: RESERVE })
        );
        assert_eq!(key.pins(), sent);
        assert_eq!(key.left(), RESERVE);

        // And the other way round: a key that was too low and has all its
        // tries again is not held to what it said before.
        key.another_program_gets_the_pin_right();
        assert_eq!(attempt(&mut guard, way, RIGHT, false), Outcome::Done);

        assert!(
            every_pin_follows_a_reading(&key.seen()),
            "a PIN was sent without a reading of the count right before it"
        );
    }
}

#[test]
fn the_tries_that_are_left_are_what_the_key_says_now() {
    let key = StandIn::new();
    let mut guard = Guard::new(key.clone());
    assert_eq!(guard.tries_left(), Ok(FULL));
    key.another_program_gets_the_pin_wrong();
    assert_eq!(guard.tries_left(), Ok(FULL - 1));
    key.another_program_gets_the_pin_right();
    assert_eq!(guard.tries_left(), Ok(FULL));
    // Asking sends no PIN and costs no try.
    assert_eq!(key.pins(), no_pins());
    assert_eq!(key.left(), FULL);

    // Why the count cannot be read is said as the key said it.
    key.unplug();
    assert_eq!(guard.tries_left(), Err(KeyError::NoKey));
}

// Safeguard 2: the reserve, and nothing blind.

#[test]
fn with_the_reserve_or_less_left_nothing_is_sent() {
    for way in WAYS {
        for left in 0..=RESERVE {
            let key = StandIn::with_tries(left);
            let mut guard = Guard::new(key.clone());
            // The right PIN and the user's yes: neither brings a PIN to a
            // key that is this low.
            assert_eq!(
                attempt(&mut guard, way, RIGHT, true),
                Outcome::Held(Held::Reserve { left })
            );
            assert_eq!(key.pins(), no_pins());
            assert_eq!(key.left(), left);
        }
    }
}

#[test]
fn one_try_above_the_reserve_a_wrong_pin_leaves_the_reserve_and_no_less() {
    for way in WAYS {
        let key = StandIn::with_tries(RESERVE + 1);
        let mut guard = Guard::new(key.clone());
        assert_eq!(attempt(&mut guard, way, WRONG, true), wrong_pin(RESERVE));
        // That was the last PIN this key gets from Mimir, right or wrong,
        // until the right one was given somewhere else.
        assert_eq!(
            attempt(&mut guard, way, RIGHT, true),
            Outcome::Held(Held::Reserve { left: RESERVE })
        );
        assert_eq!(key.left(), RESERVE);
        assert_eq!(key.pins().len(), 1);
    }
}

#[test]
fn a_key_whose_count_cannot_be_read_gets_nothing() {
    for way in WAYS {
        // The key does not say its count.
        let key = StandIn::new();
        let mut guard = Guard::new(key.clone());
        key.mute_next(&[true]);
        assert_eq!(
            attempt(&mut guard, way, RIGHT, true),
            Outcome::Held(Held::TriesUnknown)
        );
        assert_eq!(key.pins(), no_pins());
        // It says it the next time, and then the PIN is sent.
        assert_eq!(attempt(&mut guard, way, RIGHT, true), Outcome::Done);

        // The key is not there.
        let key = StandIn::new();
        let mut guard = Guard::new(key.clone());
        key.unplug();
        assert_eq!(
            attempt(&mut guard, way, RIGHT, true),
            Outcome::Held(Held::TriesUnknown)
        );
        assert_eq!(key.pins(), no_pins());
    }
}

#[test]
fn a_count_that_no_key_can_have_is_not_believed() {
    // A key has eight tries and no more. A reading above that is a
    // misreading, and a misreading is no ground to send a PIN on.
    for claimed in [FULL + 1, 255, u32::MAX] {
        for way in WAYS {
            let key = StandIn::new();
            key.claims_tries(claimed);
            let mut guard = Guard::new(key.clone());
            assert_eq!(guard.tries_left(), Err(KeyError::NotSupported));
            assert_eq!(
                attempt(&mut guard, way, RIGHT, true),
                Outcome::Held(Held::TriesUnknown)
            );
            assert_eq!(key.pins(), no_pins());
        }
    }
}

// Safeguard 3: one call, one PIN, as it was typed.

#[test]
fn one_call_sends_one_pin_once_and_as_it_was_typed() {
    for way in WAYS {
        let key = StandIn::new();
        let mut guard = Guard::new(key.clone());
        // Spaces around it and capitals: a guard that "helped" would trim
        // or lower them and send a second form.
        let typed = "  Not-The-Pin  ";
        assert_eq!(attempt(&mut guard, way, typed, false), wrong_pin(FULL - 1));
        // One PIN reached the key, the one that was typed, and one try is
        // gone: nothing was tried again and nothing in another form.
        assert_eq!(key.pins(), vec![typed.as_bytes().to_vec()]);
        assert_eq!(key.left(), FULL - 1);

        // The next call sends its own PIN and nothing of the call before.
        assert_eq!(attempt(&mut guard, way, RIGHT, false), Outcome::Done);
        assert_eq!(
            key.pins(),
            vec![typed.as_bytes().to_vec(), RIGHT.as_bytes().to_vec()]
        );

        // A call that is held sends nothing, and nothing in its place.
        assert_eq!(
            attempt(&mut guard, way, "123", false),
            Outcome::Held(Held::NotAPin)
        );
        assert_eq!(key.pins().len(), 2);
    }
}

#[test]
fn the_guard_says_that_a_pin_goes_to_the_key_exactly_when_one_does_and_before_it_does() {
    for way in WAYS {
        let key = StandIn::new();
        let mut guard = Guard::new(key.clone());
        // What the guard told, as the number of PINs the key had been
        // sent by then: a word that came after the PIN would count it.
        let told = Arc::new(Mutex::new(Vec::new()));
        let (log, looked_at) = (told.clone(), key.clone());
        guard.tell_before_sending(Box::new(move || {
            log.lock().unwrap().push(looked_at.pins().len());
        }));
        let told = || told.lock().unwrap().clone();

        // What is held reaches no key: nobody is told to touch one.
        assert_eq!(
            attempt(&mut guard, way, "123", false),
            Outcome::Held(Held::NotAPin)
        );
        assert_eq!(told(), Vec::<usize>::new());

        // A PIN that is sent is told once, before the key has it.
        assert_eq!(attempt(&mut guard, way, RIGHT, false), Outcome::Done);
        assert_eq!(told(), vec![0]);

        // A wrong one went to the key as well, and is told as well.
        assert_eq!(attempt(&mut guard, way, WRONG, false), wrong_pin(FULL - 1));
        assert_eq!(told(), vec![0, 1]);
        assert_eq!(key.pins().len(), 2);
    }

    // Held for the reserve, for the yes that is missing, and for the
    // count that cannot be read: nothing goes, and nothing is told.
    for (left, confirmed) in [(RESERVE, true), (ASK_BELOW - 1, false)] {
        let key = StandIn::with_tries(left);
        let mut guard = Guard::new(key.clone());
        let told = Arc::new(Mutex::new(0_u32));
        let log = told.clone();
        guard.tell_before_sending(Box::new(move || *log.lock().unwrap() += 1));
        assert!(matches!(
            attempt(&mut guard, Way::Answer, RIGHT, confirmed),
            Outcome::Held(_)
        ));
        assert_eq!((*told.lock().unwrap(), key.pins().len()), (0, 0));
    }
}

#[test]
fn a_refusal_is_never_followed_by_a_second_try() {
    let refusals = [
        KeyError::NoKey,
        KeyError::WrongPin,
        KeyError::NeedsReplug,
        KeyError::Locked,
        KeyError::NotTouched,
        KeyError::NotSupported,
        KeyError::NotThisKey,
        KeyError::Other("the key says no".to_owned()),
    ];
    for refusal in refusals {
        for way in WAYS {
            let key = StandIn::new();
            let mut guard = Guard::new(key.clone());
            key.says_once(refusal.clone());
            assert_eq!(
                attempt(&mut guard, way, RIGHT, false),
                Outcome::Refused {
                    why: refusal.clone(),
                    left: Some(FULL),
                }
            );
            // The PIN was right, and the key would have taken it the
            // second time. The guard did not try: whether to try again is
            // for the user to say, with a PIN typed for it.
            assert_eq!(key.pins(), vec![RIGHT.as_bytes().to_vec()]);
        }
    }
}

#[test]
fn what_the_caller_names_reaches_the_key_as_it_was_named() {
    let key = StandIn::new();
    let mut guard = Guard::new(key.clone());
    assert_eq!(
        attempt(&mut guard, Way::Credential, RIGHT, false),
        Outcome::Done
    );
    assert_eq!(
        attempt(&mut guard, Way::Answer, RIGHT, false),
        Outcome::Done
    );
    assert_eq!(
        key.asked(),
        vec![
            Asked::Credential {
                relying_party: RELYING_PARTY.to_owned(),
                name: NAME.to_owned(),
            },
            Asked::Answer {
                relying_party: RELYING_PARTY.to_owned(),
                credential: CREDENTIAL.to_vec(),
                salt: SALT,
            },
        ]
    );
}

// Safeguard 4: the limit of a run.

#[test]
fn after_two_wrong_pins_in_a_run_nothing_more_is_sent_whatever_the_count_says() {
    let key = StandIn::new();
    let mut guard = Guard::new(key.clone());
    // Wrong, right, wrong: never two in a row, by both calls, and the key
    // has seven of its eight tries.
    assert_eq!(
        attempt(&mut guard, Way::Credential, WRONG, false),
        wrong_pin(FULL - 1)
    );
    assert_eq!(
        attempt(&mut guard, Way::Answer, RIGHT, false),
        Outcome::Done
    );
    assert_eq!(
        attempt(&mut guard, Way::Answer, ALSO_WRONG, false),
        wrong_pin(FULL - 1)
    );
    assert_eq!(key.row().len(), 1);

    // Nothing in the key's count speaks against one more PIN. The run has
    // had its two wrong ones all the same: not even the right PIN is sent,
    // with or without the user's yes, by either call, and the key is not
    // asked for anything.
    let seen = key.seen();
    for way in WAYS {
        for confirmed in [false, true] {
            assert_eq!(
                attempt(&mut guard, way, RIGHT, confirmed),
                Outcome::Held(Held::RunLimit)
            );
        }
    }
    assert_eq!(key.seen(), seen);
    assert_eq!(key.left(), FULL - 1);
}

#[test]
fn no_number_of_runs_takes_a_key_below_the_reserve() {
    // The limit is that of one run: started anew, the program counts
    // anew. What holds over all runs is the reserve. Here the user types
    // nothing but wrong PINs, says yes to every question, plugs the key in
    // again and starts the program again, ten times over.
    let key = StandIn::new();
    for _run in 0..10 {
        key.a_new_run_begins();
        let mut guard = Guard::new(key.clone());
        for _ in 0..5 {
            let _ = attempt(&mut guard, Way::Answer, WRONG, true);
        }
        key.replug();
    }
    // Eight to six, six to four, four to three, and then no more.
    assert_eq!(key.left(), RESERVE);
    assert_eq!(key.pins().len(), (FULL - RESERVE) as usize);
    assert!(!key.locked());
}

#[test]
fn a_guard_says_that_its_run_is_over_exactly_when_it_would_hold_a_pin_for_that() {
    let key = StandIn::new();
    let mut guard = Guard::new(key.clone());
    assert!(!guard.run_is_over());

    // One wrong PIN, a right one, and something that is no PIN at all:
    // the run goes on.
    assert_eq!(
        attempt(&mut guard, Way::Answer, WRONG, false),
        wrong_pin(FULL - 1)
    );
    assert!(!guard.run_is_over());
    assert_eq!(
        attempt(&mut guard, Way::Answer, RIGHT, false),
        Outcome::Done
    );
    assert_eq!(
        attempt(&mut guard, Way::Answer, "123", false),
        Outcome::Held(Held::NotAPin)
    );
    assert!(!guard.run_is_over());

    // The second wrong PIN was the last PIN of this run.
    assert_eq!(
        attempt(&mut guard, Way::Credential, ALSO_WRONG, false),
        wrong_pin(FULL - 1)
    );
    // Asking is no attempt: the key is not asked for anything, and what
    // it would be sent stays unsent.
    let seen = key.seen();
    assert!(guard.run_is_over());
    assert_eq!(key.seen(), seen);
    // What it says is what an attempt meets, even one with the right PIN
    // and the user's yes.
    for way in WAYS {
        assert_eq!(
            attempt(&mut guard, way, RIGHT, true),
            Outcome::Held(Held::RunLimit)
        );
    }
    assert_eq!(key.seen(), seen);

    // Nothing gives a run back: not a key that was plugged in again, not
    // the right PIN from another program.
    key.replug();
    key.another_program_gets_the_pin_right();
    assert_eq!(key.left(), FULL);
    assert!(guard.run_is_over());

    // Only a new run starts anew. Its guard holds the key in a box, the
    // way the core does, and asks the same key through it.
    key.a_new_run_begins();
    let boxed: Box<dyn Authenticator> = Box::new(key.clone());
    let mut next = Guard::new(boxed);
    assert!(!next.run_is_over());
    assert_eq!(next.tries_left(), Ok(FULL));
    let pin = Secret::new(RIGHT.as_bytes().to_vec());
    let answer = next.answer(&pin, false, RELYING_PARTY, CREDENTIAL, &SALT);
    assert!(matches!(answer, Attempt::Done(answer) if answer.expose() == ANSWER));
    let made = next.make_credential(&pin, false, RELYING_PARTY, NAME);
    assert!(matches!(made, Attempt::Done(credential) if credential == CREDENTIAL));
    assert!(!next.run_is_over());
}

// Safeguard 5: what cannot be a PIN.

#[test]
fn what_cannot_be_a_pin_is_not_sent_and_costs_no_try() {
    for way in WAYS {
        for typed in NONSENSE {
            let key = StandIn::new();
            let mut guard = Guard::new(key.clone());
            assert_eq!(
                attempt_bytes(&mut guard, way, typed, true),
                Outcome::Held(Held::NotAPin)
            );
            // The key was not even asked for its count.
            assert_eq!(key.seen(), Vec::<Seen>::new());
            assert_eq!(key.left(), FULL);
        }
    }
}

#[test]
fn what_cannot_be_a_pin_takes_no_place_in_the_run() {
    let key = StandIn::new();
    let mut guard = Guard::new(key.clone());
    // More slips than a run has wrong PINs.
    for typed in NONSENSE {
        assert_eq!(
            attempt_bytes(&mut guard, Way::Answer, typed, false),
            Outcome::Held(Held::NotAPin)
        );
    }
    assert_eq!(
        attempt(&mut guard, Way::Answer, RIGHT, false),
        Outcome::Done
    );
}

#[test]
fn the_shortest_and_the_longest_pin_are_sent() {
    let longest = [b'a'; 63];
    // Four characters, four characters in eight bytes, and 63 bytes.
    let candidates: [&[u8]; 3] = [b"1234", "äöüß".as_bytes(), &longest];
    for way in WAYS {
        for typed in candidates {
            let key = StandIn::with_pin(typed);
            let mut guard = Guard::new(key.clone());
            assert_eq!(attempt_bytes(&mut guard, way, typed, false), Outcome::Done);
            assert_eq!(key.pins(), vec![typed.to_vec()]);
        }
    }
}

// Safeguard 6: the user's extra yes.

#[test]
fn below_five_tries_nothing_is_sent_without_the_users_yes() {
    for way in WAYS {
        // One try above the reserve, so only the missing yes can hold it.
        let low = ASK_BELOW - 1;
        let key = StandIn::with_tries(low);
        let mut guard = Guard::new(key.clone());
        assert_eq!(
            attempt(&mut guard, way, RIGHT, false),
            Outcome::Held(Held::Unconfirmed { left: low })
        );
        assert_eq!(key.pins(), no_pins());
        assert_eq!(key.left(), low);
        // With the yes it is sent.
        assert_eq!(attempt(&mut guard, way, RIGHT, true), Outcome::Done);
        assert_eq!(key.left(), FULL);

        // With five tries and more nobody is asked.
        let key = StandIn::with_tries(ASK_BELOW);
        let mut guard = Guard::new(key.clone());
        assert_eq!(attempt(&mut guard, way, RIGHT, false), Outcome::Done);
    }
    assert!(Guard::<StandIn>::asks_first(ASK_BELOW - 1));
    assert!(Guard::<StandIn>::asks_first(RESERVE + 1));
    assert!(!Guard::<StandIn>::asks_first(ASK_BELOW));
    assert!(!Guard::<StandIn>::asks_first(FULL));
}

#[test]
fn the_users_yes_counts_for_one_attempt_and_not_for_the_next() {
    for way in WAYS {
        let low = ASK_BELOW - 1;
        let key = StandIn::with_tries(low);
        let mut guard = Guard::new(key.clone());
        // An attempt with the yes, which the key refuses without taking a
        // try: the count is as low as before.
        key.says_once(KeyError::NotSupported);
        assert_eq!(
            attempt(&mut guard, way, RIGHT, true),
            Outcome::Refused {
                why: KeyError::NotSupported,
                left: Some(low),
            }
        );
        // The yes of that attempt is used up with it.
        assert_eq!(
            attempt(&mut guard, way, RIGHT, false),
            Outcome::Held(Held::Unconfirmed { left: low })
        );
        assert_eq!(key.pins().len(), 1);
    }
}

// Safeguard 8: never the third wrong PIN in a row.

#[test]
fn two_wrong_pins_in_a_row_are_never_followed_by_a_third() {
    for way in WAYS {
        let key = StandIn::new();
        let mut guard = Guard::new(key.clone());
        assert_eq!(attempt(&mut guard, way, WRONG, false), wrong_pin(FULL - 1));
        assert_eq!(
            attempt(&mut guard, way, ALSO_WRONG, false),
            wrong_pin(FULL - 2)
        );
        // One more wrong PIN, and the key would take none until it is
        // plugged in again. The guard cannot know whether the next one is
        // right, so it sends none.
        assert_eq!(
            attempt(&mut guard, way, WRONG, true),
            Outcome::Held(Held::RunLimit)
        );
        assert_eq!(
            attempt(&mut guard, way, RIGHT, true),
            Outcome::Held(Held::RunLimit)
        );
        assert!(!key.needs_replug());
        assert_eq!(key.pins().len(), 2);
        // The key still takes the right PIN from whoever has it: the guard
        // left it usable.
        key.another_program_gets_the_pin_right();
        assert_eq!(key.left(), FULL);
    }
}

#[test]
fn no_order_of_right_and_wrong_pins_makes_the_key_ask_for_a_replug() {
    // Every order of right and wrong PINs of up to eight calls, with the
    // user's yes to all of them.
    for length in 1..=8u32 {
        for order in 0..(1u32 << length) {
            let key = StandIn::new();
            let mut guard = Guard::new(key.clone());
            for call in 0..length {
                let typed = if (order >> call) & 1 == 1 {
                    WRONG
                } else {
                    RIGHT
                };
                let way = WAYS[(call % 2) as usize];
                let _ = attempt(&mut guard, way, typed, true);
                assert!(
                    !key.needs_replug(),
                    "order {order:#b} of {length} calls: the key asks for a replug"
                );
                assert!(
                    key.row().len() < REPLUG_AFTER,
                    "order {order:#b} of {length} calls: three wrong PINs in a row"
                );
                assert!(
                    key.left() >= FULL - WRONG_PER_RUN,
                    "order {order:#b} of {length} calls: more tries are gone than a run may take"
                );
            }
        }
    }
}

// What counts as a wrong PIN.

#[test]
fn a_right_pin_after_a_wrong_one_works_and_the_count_is_eight_again() {
    for way in WAYS {
        let key = StandIn::new();
        let mut guard = Guard::new(key.clone());
        assert_eq!(attempt(&mut guard, way, WRONG, false), wrong_pin(7));
        assert_eq!(guard.tries_left(), Ok(7));
        assert_eq!(attempt(&mut guard, way, RIGHT, false), Outcome::Done);
        assert_eq!(guard.tries_left(), Ok(8));
        assert_eq!(key.left(), 8);
    }
}

#[test]
fn a_try_that_is_gone_counts_as_a_wrong_pin_whatever_the_key_calls_it() {
    let key = StandIn::new();
    let mut guard = Guard::new(key.clone());
    // Another program got the PIN wrong twice. The next wrong PIN is the
    // third in a row: the key takes the try and says "plug me in again" in
    // the place of "wrong PIN".
    key.another_program_gets_the_pin_wrong();
    key.another_program_gets_the_pin_wrong();
    assert_eq!(
        attempt(&mut guard, Way::Answer, WRONG, false),
        Outcome::Refused {
            why: KeyError::NeedsReplug,
            left: Some(FULL - 3),
        }
    );
    key.replug();
    assert_eq!(
        attempt(&mut guard, Way::Answer, ALSO_WRONG, false),
        wrong_pin(FULL - 4)
    );
    // Two tries went through this guard, though the key said "wrong PIN"
    // once: the run has had its wrong PINs.
    assert_eq!(
        attempt(&mut guard, Way::Answer, RIGHT, true),
        Outcome::Held(Held::RunLimit)
    );
    assert_eq!(key.left(), FULL - 4);
}

#[test]
fn a_refusal_that_took_no_try_is_no_wrong_pin_of_the_run() {
    let key = StandIn::new();
    let mut guard = Guard::new(key.clone());
    // More refusals than a run has wrong PINs, and none of them took a
    // try: nobody touched the key, or it cannot do what was asked.
    for _ in 0..=WRONG_PER_RUN {
        key.nobody_touches_it_once();
        assert_eq!(
            attempt(&mut guard, Way::Answer, RIGHT, false),
            Outcome::Refused {
                why: KeyError::NotTouched,
                left: Some(FULL),
            }
        );
        key.says_once(KeyError::NotSupported);
        assert_eq!(
            attempt(&mut guard, Way::Credential, RIGHT, false),
            Outcome::Refused {
                why: KeyError::NotSupported,
                left: Some(FULL),
            }
        );
    }
    assert_eq!(
        attempt(&mut guard, Way::Answer, RIGHT, false),
        Outcome::Done
    );
}

#[test]
fn a_key_that_waits_for_a_replug_costs_no_try_and_no_place_in_the_run() {
    let key = StandIn::new();
    // Another program got the PIN wrong three times in a row.
    for _ in 0..REPLUG_AFTER {
        key.another_program_gets_the_pin_wrong();
    }
    assert!(key.needs_replug());
    let left = key.left();

    let mut guard = Guard::new(key.clone());
    for _ in 0..=WRONG_PER_RUN {
        assert_eq!(
            attempt(&mut guard, Way::Answer, RIGHT, false),
            Outcome::Refused {
                why: KeyError::NeedsReplug,
                left: Some(left),
            }
        );
    }
    assert_eq!(key.left(), left);
    // Plugged in again, it takes the PIN.
    key.replug();
    assert_eq!(
        attempt(&mut guard, Way::Answer, RIGHT, false),
        Outcome::Done
    );
}

#[test]
fn after_a_refusal_the_count_is_read_again_or_said_to_be_unknown() {
    for way in WAYS {
        let key = StandIn::new();
        let mut guard = Guard::new(key.clone());
        // The key says its count before the attempt and not after it.
        key.mute_next(&[false, true]);
        assert_eq!(
            attempt(&mut guard, way, WRONG, false),
            Outcome::Refused {
                why: KeyError::WrongPin,
                left: None,
            }
        );
        assert_eq!(key.left(), FULL - 1);
        // Nothing is made of the count from before: the next attempt reads
        // it again.
        assert_eq!(attempt(&mut guard, way, RIGHT, false), Outcome::Done);
    }
}

#[test]
fn a_refusal_after_which_the_count_cannot_be_read_counts_as_a_wrong_pin() {
    let key = StandIn::new();
    let mut guard = Guard::new(key.clone());
    for _ in 0..WRONG_PER_RUN {
        // The key goes away while it has the PIN. Nobody can say whether a
        // try went with it, so the guard takes it that one did.
        key.leaves_at_the_next_pin();
        assert_eq!(
            attempt(&mut guard, Way::Answer, RIGHT, false),
            Outcome::Refused {
                why: KeyError::NoKey,
                left: None,
            }
        );
        key.plug();
    }
    assert_eq!(
        attempt(&mut guard, Way::Answer, RIGHT, true),
        Outcome::Held(Held::RunLimit)
    );
    assert_eq!(key.pins().len(), WRONG_PER_RUN as usize);
}

// The key's own words are data.

/// A key that says "this I cannot do" to a credential and counts a try all
/// the same.
struct CountsARefusal {
    left: u32,
    takes: u32,
}

impl Authenticator for CountsARefusal {
    fn pin_tries_left(&mut self) -> Result<u32, KeyError> {
        Ok(self.left)
    }

    fn make_credential(
        &mut self,
        _pin: &Secret,
        _relying_party: &str,
        _name: &str,
    ) -> Result<Vec<u8>, KeyError> {
        self.left -= self.takes;
        Err(KeyError::NotSupported)
    }

    fn answer(
        &mut self,
        _pin: &Secret,
        _relying_party: &str,
        _credential: &[u8],
        _salt: &[u8; 32],
    ) -> Result<Secret, KeyError> {
        self.left -= self.takes;
        Err(KeyError::NotThisKey)
    }
}

/// A key that does not know a credential says so, and that is no wrong PIN.
/// Only where no try is gone, and that can be read, is it known to be
/// another device.
///
/// Fails if the guard counts "not mine" as a wrong PIN, or if
/// `Guard::not_this_key` believes the word although a try went with it or
/// the count cannot be read.
#[test]
fn not_this_key_is_no_wrong_pin_and_counts_only_where_no_try_is_gone() {
    let pin = Secret::new(RIGHT.as_bytes().to_vec());
    for (takes, known) in [(0, true), (1, false)] {
        let mut guard = Guard::new(CountsARefusal { left: FULL, takes });
        // More often than a run has wrong PINs, where none took a try.
        for _ in 0..=(WRONG_PER_RUN * u32::from(known)) {
            let said = guard.answer(&pin, false, RELYING_PARTY, CREDENTIAL, &SALT);
            assert!(matches!(
                said,
                Attempt::Refused {
                    why: KeyError::NotThisKey,
                    left: Some(_),
                }
            ));
            assert_eq!(guard.not_this_key(&said), known, "takes {takes}");
        }
        assert!(!guard.run_is_over());
    }

    let key = StandIn::new();
    let mut guard = Guard::new(key.clone());
    key.says_once(KeyError::NotThisKey);
    key.mute_next(&[false, true]);
    let said = guard.answer(&pin, false, RELYING_PARTY, CREDENTIAL, &SALT);
    assert!(matches!(said, Attempt::Refused { left: None, .. }));
    assert!(!guard.not_this_key(&said));
    // Another refusal is never one.
    key.says_once(KeyError::NotTouched);
    let said = guard.answer(&pin, false, RELYING_PARTY, CREDENTIAL, &SALT);
    assert!(!guard.not_this_key(&said));
}

/// Second review of 25 December 2026, VH2-L4: the fallback to a credential
/// without the protection of the PIN sends the same PIN once more. It is
/// worth that only where the refusal took no try.
///
/// Fails if `Guard::protection_refused` asks only whether the count could
/// be read (`left: Some(_)`), as the free function does.
#[test]
fn a_refusal_that_took_a_try_is_no_reason_to_send_the_pin_again() {
    let pin = Secret::new(RIGHT.as_bytes().to_vec());
    for (takes, worth_it) in [(0, true), (1, false)] {
        let mut guard = Guard::new(CountsARefusal { left: FULL, takes });
        let made = guard.make_protected_credential(&pin, false, RELYING_PARTY, NAME);
        assert!(matches!(
            made,
            Attempt::Refused {
                why: KeyError::NotSupported,
                left: Some(_),
            }
        ));
        assert!(mimir_core::hardware_key::protection_refused(&made));
        assert_eq!(guard.protection_refused(&made), worth_it, "takes {takes}");
    }
}

#[test]
fn the_keys_own_words_are_passed_on_as_one_plain_line() {
    let key = StandIn::new();
    let mut guard = Guard::new(key.clone());
    // An escape sequence, a bell, a character that turns the direction of
    // writing, and a second line.
    key.says_once(KeyError::Other(
        "  first line \u{1b}[31mred\u{7}\u{202e}\nsecond line".to_owned(),
    ));
    assert_eq!(
        attempt(&mut guard, Way::Answer, RIGHT, false),
        Outcome::Refused {
            why: KeyError::Other("first line [31mred".to_owned()),
            left: Some(FULL),
        }
    );

    // A key that talks without end is cut short.
    key.says_once(KeyError::Other("word ".repeat(10_000)));
    let Outcome::Refused {
        why: KeyError::Other(line),
        ..
    } = attempt(&mut guard, Way::Credential, RIGHT, false)
    else {
        panic!("the key refused in its own words");
    };
    assert!(line.starts_with("word word"));
    assert!(line.chars().count() <= 200);

    // The same holds for what it says when it is asked for its count.
    let key = StandIn::new();
    let mut guard = Guard::new(key.clone());
    key.mute_next(&[true]);
    assert_eq!(
        guard.tries_left(),
        Err(KeyError::Other("the key did not say its count".to_owned()))
    );
}

#[test]
fn the_keys_own_words_are_dropped_if_they_hold_the_pin() {
    for way in WAYS {
        let key = StandIn::new();
        let mut guard = Guard::new(key.clone());
        // Whatever speaks for the key repeats what it was sent.
        key.says_once(KeyError::Other(format!("cannot send {WRONG} to the key")));
        assert_eq!(
            attempt(&mut guard, way, WRONG, false),
            Outcome::Refused {
                why: KeyError::Other(String::new()),
                left: Some(FULL),
            }
        );
    }
}

// Nothing shows.

fn print(printed: &mut Vec<String>, what: &dyn fmt::Debug) {
    printed.push(format!("{what:?}"));
    printed.push(format!("{what:#?}"));
}

#[test]
fn nothing_of_a_pin_or_an_answer_shows_when_anything_is_printed() {
    let key = StandIn::new();
    let mut guard = Guard::new(key.clone());
    let right = Secret::new(RIGHT.as_bytes().to_vec());
    let wrong = Secret::new(WRONG.as_bytes().to_vec());
    let also_wrong = Secret::new(ALSO_WRONG.as_bytes().to_vec());
    let mut printed = Vec::new();
    print(&mut printed, &guard);

    // An answer and a credential.
    let answer = guard.answer(&right, false, RELYING_PARTY, CREDENTIAL, &SALT);
    assert!(matches!(answer, Attempt::Done(_)));
    print(&mut printed, &answer);
    let credential = guard.make_credential(&right, false, RELYING_PARTY, NAME);
    assert!(matches!(credential, Attempt::Done(_)));
    print(&mut printed, &credential);

    // A wrong PIN, and a refusal in words that repeat the PIN.
    let refused = guard.answer(&wrong, false, RELYING_PARTY, CREDENTIAL, &SALT);
    assert!(matches!(refused, Attempt::Refused { .. }));
    print(&mut printed, &refused);
    key.says_once(KeyError::Other(format!("cannot send {ALSO_WRONG}")));
    let refused = guard.make_credential(&also_wrong, false, RELYING_PARTY, NAME);
    assert!(matches!(refused, Attempt::Refused { .. }));
    print(&mut printed, &refused);
    if let Attempt::Refused { why, .. } = &refused {
        print(&mut printed, why);
        printed.push(why.to_string());
    }

    // An attempt that is held, and the guard after all of it.
    key.another_program_leaves(RESERVE);
    let held = guard.answer(&right, true, RELYING_PARTY, CREDENTIAL, &SALT);
    assert!(matches!(held, Attempt::Held(Held::Reserve { .. })));
    print(&mut printed, &held);
    print(&mut printed, &guard);

    let tells = [
        RIGHT.to_owned(),
        WRONG.to_owned(),
        format!("{:?}", RIGHT.as_bytes()),
        format!("{:?}", WRONG.as_bytes()),
        hex(RIGHT.as_bytes()),
        hex(WRONG.as_bytes()),
        String::from_utf8_lossy(ANSWER).into_owned(),
        format!("{ANSWER:?}"),
        hex(ANSWER),
        String::from_utf8_lossy(CREDENTIAL).into_owned(),
        format!("{CREDENTIAL:?}"),
        hex(CREDENTIAL),
    ];
    for text in &printed {
        for (which, tell) in tells.iter().enumerate() {
            assert!(
                !text.contains(tell.as_str()),
                "tell {which} shows in what was printed: {text}"
            );
        }
    }
    // Something was printed, and it says what happened.
    assert!(printed.iter().any(|text| text.contains("Done")));
    assert!(printed.iter().any(|text| text.contains("WrongPin")));
    assert!(printed.iter().any(|text| text.contains("Reserve")));
}

#[test]
fn a_guard_goes_where_the_core_takes_it() {
    // The core hands a guard from thread to thread.
    fn goes<T: Send>() {}
    goes::<Guard<StandIn>>();
}

// The property over many random sequences of calls.

/// A small generator of numbers that look random and are the same in every
/// run of the tests (SplitMix64): no crate, and a failure can be seen
/// again.
struct Dice(u64);

impl Dice {
    fn roll(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    /// A number below `limit`.
    fn below(&mut self, limit: u64) -> u64 {
        self.roll() % limit
    }

    fn one_in(&mut self, chances: u64) -> bool {
        self.below(chances) == 0
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len() as u64) as usize]
    }
}

/// The seeds of the random sequences. A failure names its seed: alone in
/// this list it shows the same sequence again.
const SEEDS: [u64; 24] = [
    1,
    2,
    3,
    5,
    8,
    13,
    21,
    34,
    55,
    89,
    144,
    233,
    0x1d0c_5eed,
    0x2b7e_1516,
    0x3c6e_f372,
    0x4a7c_15f3,
    0x510e_527f,
    0x6a09_e667,
    0x7f4a_7c15,
    0x9b05_688c,
    0xa54f_f53a,
    0xbb67_ae85,
    0xc2b2_ae35,
    0xe370_3b1d,
];
/// The steps of the life of a key among other programs.
const STEPS_AMONG_OTHERS: usize = 4000;
/// The runs of the program alone with a key, and the steps of each.
const RUNS_ALONE: usize = 300;
const STEPS_ALONE: usize = 12;

/// What the user may have typed: the right PIN, wrong ones, and what is no
/// PIN at all.
const TYPED: [&[u8]; 9] = [
    RIGHT.as_bytes(),
    RIGHT.as_bytes(),
    RIGHT.as_bytes(),
    WRONG.as_bytes(),
    WRONG.as_bytes(),
    ALSO_WRONG.as_bytes(),
    b"",
    b"123",
    TOO_LONG,
];

/// What the sequences came to, so that it is known they were about
/// something.
#[derive(Default)]
struct Tally {
    done: u64,
    held: u64,
    refused: u64,
    /// Calls of the guard that took a try from the key.
    tries_taken: u64,
    /// Calls of the guard after which the key waited for a replug.
    replugs_asked: u64,
}

/// One call of the guard with whatever the dice say, and what must hold
/// when any call is over. Says whether the call took a try from the key.
fn one_call(
    dice: &mut Dice,
    key: &StandIn,
    guard: &mut Guard<StandIn>,
    tally: &mut Tally,
    at: &str,
) -> bool {
    let typed = dice.pick(&TYPED);
    let confirmed = dice.one_in(2);
    let way = dice.pick(&WAYS);
    // What may go wrong around a call: the key does not say its count
    // before the PIN or after it, goes away with the PIN, is not touched,
    // or refuses in words of its own.
    key.mute_next(&[dice.one_in(8), dice.one_in(8)]);
    if dice.one_in(16) {
        key.leaves_at_the_next_pin();
    }
    if dice.one_in(16) {
        key.nobody_touches_it_once();
    }
    if dice.one_in(16) {
        key.says_once(KeyError::Other("the key says no".to_owned()));
    }

    let before = key.state();
    let came = attempt_bytes(guard, way, typed, confirmed);
    let after = key.state();
    key.nothing_is_planned();
    let sent = key.pins_after(before.pins);

    // Only the PIN of this call, and only once.
    assert!(
        sent.is_empty() || sent == [typed.to_vec()],
        "{at}: the key was sent something else than the PIN of the call, or sent it twice"
    );
    match &came {
        Outcome::Held(_) => {
            tally.held += 1;
            assert_eq!(
                after, before,
                "{at}: an attempt that was held reached the key"
            );
        }
        Outcome::Done => {
            tally.done += 1;
            assert_eq!(sent.len(), 1, "{at}: done without a PIN");
            assert_eq!(typed, RIGHT.as_bytes(), "{at}: done with a wrong PIN");
            assert_eq!(after.left, FULL, "{at}: done, and the count is not full");
        }
        Outcome::Refused { left, .. } => {
            tally.refused += 1;
            assert_eq!(sent.len(), 1, "{at}: refused without a PIN");
            if let Some(left) = left {
                assert_eq!(
                    *left, after.left,
                    "{at}: the count after the refusal is not the key's"
                );
            }
        }
    }
    if !sent.is_empty() {
        let is_a_pin = [RIGHT, WRONG, ALSO_WRONG]
            .iter()
            .any(|pin| pin.as_bytes() == typed);
        assert!(is_a_pin, "{at}: what cannot be a PIN was sent");
        assert!(
            before.left > RESERVE,
            "{at}: a PIN was sent with {} tries left",
            before.left
        );
        assert!(
            confirmed || before.left >= ASK_BELOW,
            "{at}: a PIN was sent with {} tries left and without the user's yes",
            before.left
        );
    }
    if after.left != before.left {
        assert!(
            after.left >= RESERVE,
            "{at}: the call left the key with {} tries",
            after.left
        );
    }
    assert!(!key.locked(), "{at}: the key is locked");
    assert!(
        key.row_of_this_guard() < REPLUG_AFTER,
        "{at}: three wrong PINs in a row from one guard"
    );
    if after.needs_replug && !before.needs_replug {
        tally.replugs_asked += 1;
        // The third wrong PIN in a row was the guard's. That is only
        // beyond its reach if one of the three was not: the guard cannot
        // see what others sent since the key was plugged in.
        assert!(
            key.row().contains(&Who::Elsewhere),
            "{at}: the key asks for a replug after wrong PINs of the guard alone"
        );
    }
    let took_a_try = after.left < before.left;
    if took_a_try {
        tally.tries_taken += 1;
    }
    took_a_try
}

/// The life of one key among other programs: they get the PIN wrong and
/// right, the user unplugs the key and plugs it in, and Mimir is started
/// anew now and then.
fn a_life_among_other_programs(seed: u64, tally: &mut Tally) {
    let mut dice = Dice(seed);
    let key = StandIn::new();
    let mut guard = Guard::new(key.clone());
    let mut taken_in_this_run = 0;
    for step in 0..STEPS_AMONG_OTHERS {
        let at = format!("seed {seed}, among other programs, step {step}");
        match dice.below(16) {
            0 => key.another_program_gets_the_pin_wrong(),
            1 => key.another_program_gets_the_pin_right(),
            2 => key.replug(),
            3 => key.unplug(),
            4 => key.plug(),
            5 => {
                key.a_new_run_begins();
                guard = Guard::new(key.clone());
                taken_in_this_run = 0;
            }
            _ => {
                if one_call(&mut dice, &key, &mut guard, tally, &at) {
                    taken_in_this_run += 1;
                }
                assert!(
                    taken_in_this_run <= WRONG_PER_RUN,
                    "{at}: one run took {taken_in_this_run} tries from the key"
                );
            }
        }
        assert!(!key.locked(), "{at}: the key is locked");
    }
    assert!(
        every_pin_follows_a_reading(&key.seen()),
        "seed {seed}, among other programs: a PIN was sent without a reading of the count \
         right before it"
    );
}

/// One run of the program alone with a key: nobody else sends it a PIN.
/// Then the stronger rules hold without an "unless".
fn a_run_alone_with_a_key(seed: u64, run: usize, dice: &mut Dice, tally: &mut Tally) {
    let key = StandIn::new();
    let mut guard = Guard::new(key.clone());
    let mut taken = 0;
    for step in 0..STEPS_ALONE {
        let at = format!("seed {seed}, alone, run {run}, step {step}");
        match dice.below(8) {
            0 => key.replug(),
            1 => key.unplug(),
            2 => key.plug(),
            _ => {
                if one_call(dice, &key, &mut guard, tally, &at) {
                    taken += 1;
                }
            }
        }
        assert!(
            taken <= WRONG_PER_RUN,
            "{at}: the run took {taken} tries from the key"
        );
        assert!(!key.needs_replug(), "{at}: the key asks for a replug");
        assert!(
            key.left() >= FULL - WRONG_PER_RUN,
            "{at}: the key has {} tries left",
            key.left()
        );
    }
    assert!(
        every_pin_follows_a_reading(&key.seen()),
        "seed {seed}, alone, run {run}: a PIN was sent without a reading of the count right \
         before it"
    );
}

#[test]
fn no_random_sequence_of_calls_goes_below_the_reserve_locks_a_key_or_makes_it_ask_for_a_replug() {
    let mut tally = Tally::default();
    for seed in SEEDS {
        a_life_among_other_programs(seed, &mut tally);
        let mut dice = Dice(!seed);
        for run in 0..RUNS_ALONE {
            a_run_alone_with_a_key(seed, run, &mut dice, &mut tally);
        }
    }
    // The sequences were about something: PINs were right, wrong and held.
    assert!(
        tally.done > 0 && tally.held > 0 && tally.refused > 0 && tally.tries_taken > 0,
        "the sequences did not reach all of the guard: {} done, {} held, {} refused, {} tries \
         taken, {} times a replug asked",
        tally.done,
        tally.held,
        tally.refused,
        tally.tries_taken,
        tally.replugs_asked
    );
}
