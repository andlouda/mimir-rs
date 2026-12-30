//! Why a yes of the user's came to nothing (`docs/SPEC.md`, "Jede Ursache hat
//! ihre eigene Meldung und eine Zeile im Protokoll"; report of the owner of 30
//! December 2026: the switch "Write" was refused every time, and the window
//! named three causes and the wrong next step).
//!
//! Nothing here decides anything. Whatever refuses a yes says why with
//! [`Gate::yes_is_void`], and the first one to say so is the reason
//! (`super::held_up`). Whoever tells the user takes it from there with
//! [`Gate::take_void_or`].

use std::path::PathBuf;

use mimir_proto::control::{Level, Levels};

use super::at_click::Seen;
use super::machine::with_level;
use super::{Clicked, Gate, PaneSite};
use crate::audit::{AuditError, LogStep, VoidDetails};
use crate::limits::register::{Moment, Word};
use crate::limits::MachineItem;
use crate::seal::limits::Unsaid;
use crate::seal::{Reading, SealState};
use crate::store::StoreError;
use crate::trouble::{of_store, Trouble};

/// One list for the reasons, their words in the log and [`VoidReason::ALL`], so
/// that none can be missing in one of them.
macro_rules! reasons {
    ($($(#[$about:meta])* $reason:ident = $word:literal,)*) => {
        /// Why a yes came to nothing.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum VoidReason {
            $($(#[$about])* $reason,)*
        }

        impl VoidReason {
            pub const ALL: &'static [VoidReason] = &[$(VoidReason::$reason,)*];

            /// Its word in the log, and in the names of its texts.
            pub fn word(self) -> &'static str {
                match self {
                    $(VoidReason::$reason => $word,)*
                }
            }
        }
    };
}

reasons! {
    /// The gate was never asked with this ticket.
    QuestionUnknown = "question_unknown",
    /// The question was answered or withdrawn already, or others took its place.
    QuestionGone = "question_gone",
    /// The question stood longer than it may.
    QuestionTooOld = "question_too_old",
    /// The yes came before the question had stood long enough.
    TooEarly = "too_early",
    /// The change came and nobody had confirmed it.
    NotConfirmed = "not_confirmed",
    /// It was confirmed, and its turn came too late.
    ConfirmedTooLongAgo = "confirmed_too_long_ago",
    /// Somebody else had the log until the patience was over.
    LogHeld = "log_held",
    /// The log cannot be written.
    LogUnwritable = "log_unwritable",
    /// The log does not take such a line.
    LogRefused = "log_refused",
    /// Something was taken away in this window after the yes, or after the
    /// question where that was one for a list: by the user, or by the window,
    /// which isolates a pane by itself until it knows whose it is. Both are
    /// counted alike, so whoever says this names both.
    TakenHere = "taken_here",
    /// Another window left its mark of a "no" since then.
    TakenElsewhere = "taken_elsewhere",
    /// Another window restricted something in the register since then.
    TakenInRegister = "taken_in_register",
    /// Another window took something from the clients since then.
    ClientsTaken = "clients_taken",
    /// Another program holds the lock on the directory of the data.
    DataLock = "data_lock",
    /// The directory of the data takes no lock at all.
    NoLock = "no_lock",
    /// Another program holds the lock on the directory of the marks.
    MarksLock = "marks_lock",
    /// The mark of a "no" cannot be written or read.
    MarksUnwritable = "marks_unwritable",
    /// The mark is another one at every yes, or the draft of it is gone each
    /// time, and the user took nothing away in this window.
    MarksChange = "marks_change",
    /// The vault is locked.
    VaultLocked = "vault_locked",
    /// The vault was there and is gone.
    VaultGone = "vault_gone",
    /// The vault is open, and the seals in it do not read.
    SealsUnreadable = "seals_unreadable",
    /// The vault is open, and the register of what the user restricted does not
    /// read.
    RegisterUnreadable = "register_unreadable",
    /// The vault did not take the write of that register.
    RegisterNotWritten = "register_not_written",
    /// The vault did not make the seal, or did not let it go.
    SealNotMade = "seal_not_made",
    /// An entry could not be written, read or put in its place.
    EntryNotWritten = "entry_not_written",
    /// The draft of the yes was gone, or something else stood in its place.
    DraftGone = "draft_gone",
    /// What the yes is about says something else by now, or is gone.
    Changed = "changed",
    /// The pane is isolated, closed or kept from clients.
    PaneNotOpen = "pane_not_open",
    /// The pane is on a host, and the developer mode with SSH is off.
    HostNotFree = "host_not_free",
    /// As many sets are on in the pane as can be.
    SetsFull = "sets_full",
    /// The set has as many rules as it can.
    SetFull = "set_full",
    /// There is no place for data that can be used.
    NoPlace = "no_place",
    /// Nothing said why: a mistake in Mimir.
    Unknown = "unknown",
}

impl VoidReason {
    pub fn of_word(word: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|reason| reason.word() == word)
    }

    /// Whether the log is why: it took no entry, and takes none about it.
    pub fn is_the_log(self) -> bool {
        matches!(
            self,
            VoidReason::LogHeld | VoidReason::LogUnwritable | VoidReason::LogRefused
        )
    }

    /// For what can keep every yes from being written: how often in a row it may
    /// be there before the log hears of it. `None` for everything else.
    pub(super) fn may_be_in_a_row(self) -> Option<u32> {
        match self {
            VoidReason::DataLock
            | VoidReason::NoLock
            | VoidReason::MarksLock
            | VoidReason::MarksUnwritable => Some(1),
            // Once or twice it may well have been the user, who took something
            // away in another window.
            VoidReason::TakenElsewhere | VoidReason::DraftGone | VoidReason::MarksChange => Some(2),
            _ => None,
        }
    }

    /// What it is once it was there too often for that.
    pub(super) fn again(self) -> Self {
        match self {
            VoidReason::TakenElsewhere | VoidReason::DraftGone => VoidReason::MarksChange,
            reason => reason,
        }
    }
}

/// That a yes came to nothing, and why: for the window to say and for the log.
/// Directories of Mimir's own, numbers of the system and counters; never a key,
/// a content, a name or a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Void {
    pub reason: VoidReason,
    /// The directory or the file it is about.
    pub place: Option<PathBuf>,
    pub trouble: Option<Trouble>,
    /// The count or the time the yes went by, and the one there was.
    pub counts: Option<(u64, u64)>,
    /// Something keeps every yes from being written, and this is not the first
    /// in a row.
    pub again: bool,
}

impl From<VoidReason> for Void {
    fn from(reason: VoidReason) -> Self {
        Self {
            reason,
            place: None,
            trouble: None,
            counts: None,
            again: false,
        }
    }
}

impl Void {
    pub(super) fn counted(self, expected: u64, found: u64) -> Self {
        Self {
            counts: Some((expected, found)),
            ..self
        }
    }

    /// The log did not take the entry a yes needs first.
    pub(super) fn of_log(why: &AuditError) -> Self {
        let reason = match why.step {
            LogStep::Line => VoidReason::LogRefused,
            LogStep::Turn | LogStep::InUse => VoidReason::LogHeld,
            LogStep::File if why.trouble.is_some_and(Trouble::is_held) => VoidReason::LogHeld,
            LogStep::File => VoidReason::LogUnwritable,
        };
        Self {
            place: why.place.clone(),
            trouble: why.trouble,
            ..reason.into()
        }
    }

    /// The store did not take or give an entry.
    pub(super) fn of_store(why: &StoreError) -> Self {
        let (place, trouble) = of_store(why);
        Self {
            place,
            trouble,
            ..VoidReason::EntryNotWritten.into()
        }
    }

    /// What was taken away between the two, in the order in which it is told.
    /// `None` if nothing was.
    pub(super) fn between(seen: Seen, now: Seen) -> Option<Self> {
        if now.takes != seen.takes {
            return Some(Self::from(VoidReason::TakenHere).counted(seen.takes, now.takes));
        }
        if now.nos != seen.nos {
            return Some(Self::from(VoidReason::TakenElsewhere).counted(seen.nos, now.nos));
        }
        if now.clients != seen.clients {
            let void = Self::from(VoidReason::ClientsTaken);
            return Some(void.counted(seen.clients, now.clients));
        }
        (now.elsewhere != seen.elsewhere).then(|| VoidReason::TakenInRegister.into())
    }
}

/// Levels a yes would not switch on, and why ([`Gate::levels_wait`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LevelsWait {
    /// These, each marked as on.
    pub levels: Levels,
    pub why: VoidReason,
}

impl Gate {
    /// The yes is void for this. Always `false`, for whoever answers whether it
    /// was carried out.
    pub(super) fn no_yes(&self, why: impl Into<Void>) -> bool {
        self.yes_is_void(why);
        false
    }

    /// Why a right entry has to wait for the vault
    /// ([`Gate::rights_wait_for_vault`]); `None` where it does not.
    fn why_vault_is_waited_for(&self) -> Option<VoidReason> {
        let state = self.seal_state();
        if !state.waits_for_vault() {
            return None;
        }
        Some(match state {
            SealState::Gone => VoidReason::VaultGone,
            // The seals read, and what the user restricted does not.
            SealState::Unreadable if matches!(self.seals().reading(), Reading::Open(_)) => {
                VoidReason::RegisterUnreadable
            }
            SealState::Unreadable => VoidReason::SealsUnreadable,
            _ => VoidReason::VaultLocked,
        })
    }

    /// Whether a yes has to wait for the vault, and it is void then.
    pub(super) fn yes_waits_for_vault(&self) -> bool {
        let why = self.why_vault_is_waited_for();
        if let Some(why) = why {
            self.yes_is_void(why);
        }
        why.is_some()
    }

    /// The levels nothing the user says to the gate can switch on right now:
    /// for the page "AI" to say so before it asks. The gate decides it anew when
    /// a yes comes ([`Gate::set_settings_ticketed`]).
    ///
    /// Only those that are taken on the machine, or that nobody can tell of: one
    /// the register was read to leave alone goes on also after the vault locked
    /// itself.
    pub fn levels_wait(&self) -> Option<LevelsWait> {
        let why = if self.data_unusable() {
            VoidReason::NoPlace
        } else {
            self.why_vault_is_waited_for()?
        };
        let machine = self.machine_in_force();
        let mut levels = Levels {
            read: false,
            navigate: false,
            write: false,
            run: false,
        };
        for level in Level::ALL {
            if machine.is_taken(MachineItem::Level(level)) {
                levels = with_level(levels, level, true);
            }
        }
        Level::ALL
            .into_iter()
            .any(|level| levels.allows(level))
            .then_some(LevelsWait { levels, why })
    }

    /// Whether the log took the entry a yes needs first. Without it the yes is
    /// void.
    pub(super) fn is_logged(&self, said: Result<(), AuditError>) -> bool {
        match said {
            Ok(()) => true,
            Err(why) => {
                self.yes_is_void(Void::of_log(&why));
                false
            }
        }
    }

    /// What the store answered, with the yes void where it is an error.
    pub(super) fn stored<T>(&self, answer: Result<T, StoreError>) -> Option<T> {
        answer
            .map_err(|why| self.yes_is_void(Void::of_store(&why)))
            .ok()
    }

    /// The seal of an entry was not made, or did not go.
    pub(super) fn seal_is_missing(&self) {
        if self.yes_waits_for_vault() {
            return;
        }
        // Without a vault it is a note beside the entry.
        self.yes_is_void(match self.seals().reading() {
            Reading::Open(_) => VoidReason::SealNotMade,
            _ => VoidReason::EntryNotWritten,
        });
    }

    /// Says to the register words that lift something. `false`, and the yes is
    /// void, if they were not said.
    pub(super) fn yes_lifts(&self, words: &[Word], clicked: Moment) -> bool {
        let Err(unsaid) = self.seals().limits_lift(words, clicked) else {
            return true;
        };
        self.yes_is_void(match unsaid {
            Unsaid::Overtaken => VoidReason::TakenInRegister,
            Unsaid::Unreadable => VoidReason::RegisterUnreadable,
            Unsaid::Vault => VoidReason::RegisterNotWritten,
            Unsaid::Beside => VoidReason::EntryNotWritten,
        });
        false
    }

    /// Simple commands or a set cannot go on in this pane right now.
    pub(super) fn pane_refuses(&self, pane: u64, site: PaneSite) {
        let is_open = {
            let state = self.state();
            // A session that is known says itself where it runs.
            let of_session = state.sessions.get(&pane).map(super::PaneSession::site);
            let site = of_session.unwrap_or(site);
            site != PaneSite::Local
                && !state.isolated.contains(&pane)
                && !state.lacks(pane)
                && !state.closed.contains(&pane)
        };
        let is_open = is_open && !self.withheld_panes().contains(&pane);
        self.yes_is_void(if is_open {
            VoidReason::HostNotFree
        } else {
            VoidReason::PaneNotOpen
        });
    }

    /// Why the yes of `clicked` that this thread has just tried came to nothing.
    /// Where nothing said so it is looked at once more what can be told, and
    /// otherwise it is [`VoidReason::Unknown`].
    pub fn take_void_or(&self, clicked: Clicked) -> Void {
        if let Some(void) = self.take_void() {
            return void;
        }
        if self.data_unusable() {
            return VoidReason::NoPlace.into();
        }
        // It was carried out, and taken away again before anybody looked.
        let now = self.state().seen();
        Void::between(clicked.seen, now).unwrap_or(VoidReason::Unknown.into())
    }

    /// Writes the line about it. Where it cannot be written it is counted: the
    /// window has said it already. May wait for the log.
    pub fn note_void(&self, void: &Void) {
        let said = self
            .audit
            .record_void((self.clock)(), &VoidDetails::of(void));
        self.or_missing(said.is_ok());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether another window's "no" is told by its mark, by the list of clients
    /// or by the register: each alone has its reason, and one of this window goes
    /// before all of them.
    #[test]
    fn what_was_taken_is_told_by_where_it_is_seen() {
        let seen = Seen {
            takes: 0,
            elsewhere: Moment::default(),
            clients: 0,
            nos: 0,
        };
        let reason = |now: Seen| Void::between(seen, now).map(|void| void.reason);
        assert_eq!(reason(seen), None);
        let elsewhere = Seen {
            elsewhere: Moment::default().with_beside(1),
            ..seen
        };
        assert_eq!(reason(elsewhere), Some(VoidReason::TakenInRegister));
        let clients = Seen {
            clients: 1,
            ..elsewhere
        };
        assert_eq!(reason(clients), Some(VoidReason::ClientsTaken));
        let nos = Seen { nos: 1, ..clients };
        assert_eq!(reason(nos), Some(VoidReason::TakenElsewhere));
        let takes = Seen { takes: 1, ..nos };
        assert_eq!(reason(takes), Some(VoidReason::TakenHere));
    }
}
