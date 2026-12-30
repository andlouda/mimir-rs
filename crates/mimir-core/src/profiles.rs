//! The SSH profiles the core keeps: one entry each in the store, checked on
//! the way in and again on the way out.
//!
//! What is on disk is data. A file may have been changed behind the core's
//! back, so a profile that would not pass the check any more is not handed
//! out, however it got there. A profile never holds a secret.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use mimir_proto::ssh::{
    HookMode, HostAgents, SshField, SshFieldProblem, SshLogin, SshProblem, SshProfile, SshPurpose,
    SshShell,
};
use mimir_proto::{ErrorCode, RecordLevel, Response};

use crate::hooks_left::{HooksLeft, Stored};
use crate::seal::beside::later_no::LaterNo;
use crate::seal::beside::Waits;
use crate::seal::{Reading, SealState, Seals};
use crate::ssh_keys::{KeyKind, KeyStore};
use crate::ssh_profile::{check, valid_secret_source};
use crate::store::{Store, StoreError};

/// Why a pane for an AI client is not opened on the host of a profile that
/// does not reach clients as it stands on the disk now.
pub const NOT_FOR_CLIENTS: &str = "this profile is a server, or what it is for and where it leads \
    carries no valid seal: no AI client reaches its host";

/// Why a profile that reaches more is not saved while the vault is locked.
pub const VAULT_FOR_PROFILE: &str = "the vault is locked: what a profile that is no server is \
    called and is for, where it leads, how it logs in, what it lets the host do and whether its \
    hooks report is kept with a seal of the vault, so open the vault first";

/// Why the user's own pane is not opened with a profile whose seal no
/// longer fits while the vault is open.
pub const CHANGED_OUTSIDE: &str = "this profile was changed outside Mimir since it was sealed: \
    confirm it on the page AI before connecting with it";

/// Why the user's own pane is not opened while the open vault cannot say
/// which profile is as the user left it.
pub const SEALS_UNREADABLE: &str = "the seals of the vault do not read, so nobody can say where \
    this profile led: make the seals anew on the page AI and confirm the profile there before \
    connecting with it";

/// Why a save is refused where the profile says something else by now than what
/// the window was told: another window changed it, or somebody did by hand.
pub const CHANGED_SINCE: &str = "this profile was changed elsewhere since this window read it: \
    open it again, look at what it says now, and make your change there";

/// Why a save is refused where another program holds the turn of all windows.
pub const NOT_ALONE: &str = "another program holds the data just now: save the profile once more";

/// Whether two profiles say the same as far as the seal goes: everything that
/// lets the host or an AI do something.
fn says_the_same(one: &SshProfile, other: &SshProfile) -> bool {
    sealed_part(one) == sealed_part(other)
}

/// Whether a save is known to take nothing away that the profile gave an AI or
/// its host. Every other one is a "no" (`docs/SPEC.md`, "Ein Profil zu
/// speichern, das etwas wegnimmt"): one too many voids a yes the user clicks
/// again, and one that is missed leaves the seal of what they have just taken
/// back.
///
/// Every field is named, so that a new one does not compile until somebody says
/// which it is. In doubt it belongs to those that have to be the same.
fn only_gives(before: &SshProfile, after: &SshProfile) -> bool {
    let SshProfile {
        // No right is made from these, and all but the name are outside the seal
        // (`crate::seal::PROFILE_NOT_SEALED`).
        id: _,
        name: _,
        tmux: _,
        layout_on_host: _,
        hooks_declined: _,
        // More of these is more.
        approval_sets,
        purpose,
        agent_host,
        agents,
        hooks_mode,
        clipboard_write,
        // Another one of these may be less.
        host,
        port,
        user,
        auth,
        key_path,
        jumps,
        shell,
        shell_settings,
        secret_source,
        hooks,
        hooks_check,
        hooks_record,
        login,
        other_keys,
        bar_set,
    } = before;
    let gives = approval_sets
        .iter()
        .all(|set| after.approval_sets.contains(set))
        && (*purpose == after.purpose || *purpose == Some(SshPurpose::Server))
        && (!*agent_host || after.agent_host)
        && (*agents == after.agents || after.agents == HostAgents::Autonomous)
        && (*hooks_mode == after.hooks_mode || after.hooks_mode == HookMode::OnlyBar)
        && (!*clipboard_write || after.clipboard_write);
    let leads_there_as_before = *host == after.host
        && *port == after.port
        && *user == after.user
        && *jumps == after.jumps
        && *auth == after.auth
        && *key_path == after.key_path
        && *login == after.login
        && *secret_source == after.secret_source
        && *other_keys == after.other_keys;
    let does_there_as_before = *shell == after.shell
        && *shell_settings == after.shell_settings
        && *hooks == after.hooks
        && *hooks_check == after.hooks_check
        && *hooks_record == after.hooks_record
        && *bar_set == after.bar_set;
    gives && leads_there_as_before && does_there_as_before
}

fn sealed_part(profile: &SshProfile) -> serde_json::Value {
    let content = serde_json::to_value(profile).unwrap_or_default();
    crate::seal::sealed_content(KIND, &content)
}

/// The kind of the entries in the store.
pub(crate) const KIND: &str = "ssh_profile";

/// Why a profile is read restrictively for the user's own use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unverified {
    /// The vault is locked or gone: no seal can be checked.
    VaultLocked,
    /// The vault is open and its seals do not read.
    SealsUnreadable,
    /// The vault is open and the profile carries no valid seal: never
    /// confirmed (taken over, sealed before 22 December 2026, or after the
    /// seals were made anew).
    NotConfirmed,
}

impl Unverified {
    /// The same, as the window is told it.
    pub(crate) fn told(self) -> mimir_proto::ProfileRestriction {
        match self {
            Unverified::VaultLocked => mimir_proto::ProfileRestriction::VaultLocked,
            Unverified::SealsUnreadable => mimir_proto::ProfileRestriction::SealsUnreadable,
            Unverified::NotConfirmed => mimir_proto::ProfileRestriction::NotConfirmed,
        }
    }
}

/// A profile for a use, from [`Profiles::get`] or
/// [`Profiles::get_for_client`]: the one place a use gets a profile from.
/// Its profile is the one to use, restricted where its seal does not
/// count; the stored one does not leave this module for a use.
#[derive(Clone, Debug)]
pub(crate) struct ProfileUse {
    profile: SshProfile,
    unverified: Option<Unverified>,
    vouch: Vouch,
}

impl ProfileUse {
    /// The profile to use.
    pub(crate) fn profile(&self) -> &SshProfile {
        &self.profile
    }

    /// The profile to use, taken.
    pub(crate) fn into_profile(self) -> SshProfile {
        self.profile
    }

    /// Why it is restricted, if it is.
    pub(crate) fn unverified(&self) -> Option<Unverified> {
        self.unverified
    }

    /// What vouches, when a secret is to be handed out, for the profile
    /// as it was read here.
    pub(crate) fn vouch(&self) -> Vouch {
        self.vouch.clone()
    }
}

/// Whether the stored profile still vouches for what a use was started
/// with: asked when a stored secret or key is to be handed out for it, the
/// moment the vault is open and its seals can be checked (`crate::askpass`,
/// `crate::key_login`).
#[derive(Clone)]
pub(crate) struct Vouch {
    profiles: Profiles,
    id: String,
    /// The sealed part of the stored profile as the use read it.
    content: serde_json::Value,
}

impl std::fmt::Debug for Vouch {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Vouch")
            .field("id", &self.id)
            .finish()
    }
}

impl Vouch {
    fn of(profiles: &Profiles, stored: &SshProfile) -> Self {
        Self {
            profiles: profiles.clone(),
            id: stored.id.clone(),
            content: sealed_of(stored),
        }
    }

    /// The sealed part of the stored profile as the use read it: what a yes
    /// of the user's to a profile without its seal is a yes to.
    pub(crate) fn content(&self) -> &serde_json::Value {
        &self.content
    }

    /// Whether the entry, read now, says what the use read and counts:
    /// without a vault if it is unchanged, with the vault open only with
    /// its seal, never while the seals cannot be checked. Reads the disk.
    pub(crate) fn holds(&self) -> bool {
        let Ok(store) = self.profiles.store() else {
            return false;
        };
        let reading = self.profiles.seals.reading();
        let Ok(Some(read)) = reading.entry(store, KIND, &self.id) else {
            return false;
        };
        let now = read.counted_as::<SshProfile>().map(|profile| SshProfile {
            id: read.id().to_owned(),
            ..profile
        });
        now.as_ref().map(sealed_of).as_ref() == Some(&self.content)
    }
}

/// The sealed part of a profile ([`crate::seal::PROFILE_SEALED`]).
fn sealed_of(profile: &SshProfile) -> serde_json::Value {
    crate::seal::sealed_content(KIND, &serde_json::to_value(profile).unwrap_or_default())
}

/// The profile as the user's own use reads it where its seal does not
/// count (`docs/SPEC.md`, "Dein eigenes Verbinden mit einem Profil ohne
/// gültiges Siegel"): every field the seal vouches for at its restrictive
/// value, but the way to the host and the choice of the user's own key.
/// Stored secrets and keys are vouched for when they are handed out
/// ([`Vouch`]).
pub(crate) fn restricted(profile: SshProfile) -> SshProfile {
    let login = match profile.login {
        SshLogin::VaultKey { key, .. } => SshLogin::VaultKey {
            key,
            ignore_forward_agent: false,
        },
        other => other,
    };
    let shell = match profile.shell {
        SshShell::Own => SshShell::Host,
        other => other,
    };
    SshProfile {
        clipboard_write: false,
        shell,
        shell_settings: String::new(),
        hooks_check: true,
        agents: HostAgents::default(),
        hooks_record: RecordLevel::default(),
        purpose: Some(SshPurpose::Server),
        secret_source: None,
        other_keys: None,
        login,
        approval_sets: Vec::new(),
        hooks_mode: HookMode::default(),
        bar_set: None,
        ..profile
    }
}

/// The profile as a use reads it where its seal is of the form that does
/// not cover its name and the switch of its hooks
/// ([`crate::seal::Cover::Earlier`]; finding P12 of the fifth review). The
/// seal vouches for everything else. Of the two:
///
/// - The hooks count as reporting where the seal says that they check:
///   somebody may have written the "off", and a hook that checks and does
///   not reach Mimir decides as if Mimir were away. Forwarding their socket
///   grants nothing. The user's own "off" in the window seals the profile
///   in the form of today, and then counts.
/// - The name is no part of a use: it is left out, and where one is shown
///   the profile is called by where it leads.
fn covered_in_part(profile: SshProfile) -> SshProfile {
    SshProfile {
        name: String::new(),
        hooks: profile.hooks || profile.hooks_check,
        ..profile
    }
}

/// Where a profile that is stored comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    /// The user saved it in the window.
    Window,
    /// The Go version.
    Earlier,
    /// Another instance of this Mimir.
    Elsewhere,
}

/// A profile as its entry says it, for the parts of the core that ask what it
/// lets agents do (which sets of approvals are on, how its hook decides).
/// Not a way to connect: for that there is [`ProfileUse`].
pub(crate) struct ProfileUnderSeal {
    pub(crate) profile: SshProfile,
    /// Its seal covers all of it right now; without this nothing the
    /// profile grants may be used.
    pub(crate) counts: bool,
}

/// Reads one profile under this reading of the seals. `None` if it is not
/// there or does not read.
pub(crate) fn under_seal(store: &Store, reading: &Reading, id: &str) -> Option<ProfileUnderSeal> {
    let read = reading.entry(store, KIND, id).ok().flatten()?;
    let counts = read.counts() && !read.covered_in_part();
    let profile = read.shown_as::<SshProfile>()?;
    Some(ProfileUnderSeal { profile, counts })
}

/// Copies of the profiles in the entries of another instance of Mimir, and
/// how many there could not be read. Only for
/// [`Profiles::save_to_be_confirmed`]: no seal of that instance says
/// anything here.
///
/// A copy is without what belongs to the instance it comes from: its id,
/// where its secrets are, a key of Mimir's (kept in the vault there), and
/// the hooks, which each instance sets up on a host for itself: whether they
/// report and check, how the checking one decides ([`HookMode`]), and a wish
/// to record more than the usual. "Checking on"
/// would be confirmed for an instance that set up nothing there (finding Q15
/// of the sixth review). A wish to record nothing stays: a copy never
/// records more than its source. The way of the login is then OpenSSH as the
/// user configured it.
///
/// The way to the host travels whole, with every jump host (decision of the
/// owner of 24 December 2026): a copy without them would lead straight to
/// another machine of the same address. Beside each copy stands what of the
/// original did not travel ([`left_behind`]), so that no copy is shortened
/// without a word.
pub(crate) fn copies_from(data: &Path) -> Result<(Vec<Copied>, usize), StoreError> {
    let listing = crate::store::list_elsewhere::<SshProfile>(data, KIND)?;
    let copies = listing
        .live()
        .filter_map(|entry| entry.value.clone())
        .map(|profile| {
            let left = left_behind(&profile);
            let copy = SshProfile {
                id: String::new(),
                secret_source: None,
                login: SshLogin::default(),
                hooks: false,
                hooks_declined: false,
                hooks_check: false,
                hooks_record: profile.hooks_record.min(RecordLevel::default()),
                // Named by ids of the other instance.
                approval_sets: Vec::new(),
                bar_set: None,
                // The laxer way of the checking hook is the word of the user
                // of the other instance, for hooks that instance set up. A
                // copy begins in the usual, stricter one (finding S6 of the
                // second review of 24 December 2026).
                hooks_mode: HookMode::default(),
                ..profile
            };
            (copy, left)
        })
        .collect();
    Ok((copies, listing.damaged.len()))
}

/// A profile to take over, and what of its original stays behind.
pub(crate) type Copied = (SshProfile, mimir_proto::CopyLeftBehind);

/// What a copy of this profile does not have that the profile has
/// ([`copies_from`]).
fn left_behind(original: &SshProfile) -> mimir_proto::CopyLeftBehind {
    mimir_proto::CopyLeftBehind {
        name: original.label(),
        mimir_key: original.login != SshLogin::default(),
        hooks: original.hooks
            || original.hooks_check
            || original.hooks_record > RecordLevel::default()
            || original.hooks_mode != HookMode::default(),
        sets: !original.approval_sets.is_empty() || original.bar_set.is_some(),
        secret_source: original
            .secret_source
            .as_deref()
            .is_some_and(|source| source != crate::secrets::VAULT),
    }
}

/// The profiles, or why there are none to be had.
#[derive(Clone)]
pub(crate) struct Profiles {
    store: Result<Arc<Store>, String>,
    /// Where a profile the user saves is sealed (`crate::seal`): what it
    /// is for and where it leads count for AI clients only with its seal.
    seals: Seals,
    /// What the window of this core knows of each profile, by its id: as it was
    /// listed last, or as this core saved it. A save goes by that.
    told: Arc<Mutex<BTreeMap<String, SshProfile>>>,
    /// For the turn of all windows, and for the mark of a "no".
    turn: Arc<LaterNo>,
}

impl Profiles {
    /// Opens the profiles below the data directory of the core.
    #[cfg(test)]
    pub(crate) fn open(data: Option<&Path>) -> Self {
        Self::of(&crate::data_place::DataPlace::of_embedded(data))
    }

    /// The profiles in the place of the entries of this run
    /// (`crate::data_place`), or why there are none to be had.
    pub(crate) fn of(place: &crate::data_place::DataPlace) -> Self {
        use crate::data_place::DataPlace;
        let store = match place {
            DataPlace::NoPlace(_) => {
                Err("the core was started without a place for its data".to_owned())
            }
            DataPlace::Unusable(unusable) => Err(unusable.reason.clone()),
            DataPlace::Open(store) => Ok(Arc::clone(store)),
        };
        Self {
            store,
            seals: Seals::none(),
            told: Arc::default(),
            turn: Arc::default(),
        }
    }

    /// The same profiles, sealed with these seals when the user saves one.
    pub(crate) fn sealed_by(self, seals: Seals) -> Self {
        Self { seals, ..self }
    }

    /// The seals the profiles are sealed with: those of the core's vault.
    pub(crate) fn seals(&self) -> &Seals {
        &self.seals
    }

    fn store(&self) -> Result<&Store, Response> {
        self.store
            .as_deref()
            .map_err(|reason| unavailable(reason.clone()))
    }

    /// [`Profiles::list`] for the window, which goes by it from here on
    /// ([`Profiles::save_from_window`]).
    pub(crate) fn list_for_window(&self) -> Response {
        let listed = self.list();
        if let Response::Profiles { profiles, .. } = &listed {
            for profile in profiles {
                self.note_told(profile);
            }
        }
        listed
    }

    fn note_told(&self, profile: &SshProfile) {
        let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        told.insert(profile.id.clone(), profile.clone());
    }

    /// Whether what is stored is something else than what the window goes by,
    /// as far as the seal goes. The window sends a whole profile, so a save on
    /// top of an older one would take back whatever another window restricted.
    ///
    /// A form goes by what it was `opened` with, whatever was listed since: the
    /// window lists again after a refusal, and the form stays open (finding N3 of
    /// the review of `9f0e38b7`). `None` for a save without one, of what the
    /// window was told last.
    ///
    /// A save that makes the profile a server is never too old: no AI reaches
    /// that host afterwards, whatever else it says. Of one that was a server
    /// already an older form would only give the host back what another window
    /// took from it (L2 of the review of `9f0e38b7`).
    fn is_overtaken(&self, profile: &SshProfile, opened: Option<&SshProfile>) -> bool {
        if self.becomes_a_server(profile) {
            return false;
        }
        if opened.is_some_and(|opened| opened.id != profile.id) {
            return true;
        }
        let Ok(store) = self.store() else {
            return false;
        };
        let told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(told) = opened.or_else(|| told.get(&profile.id)) else {
            return false;
        };
        match store.get::<SshProfile>(KIND, &profile.id) {
            Ok(Some(entry)) => entry.value.is_some_and(|stored| {
                let stored = SshProfile {
                    id: profile.id.clone(),
                    ..stored
                };
                !says_the_same(&stored, told)
            }),
            // What is gone or does not read is refused by the save itself.
            _ => false,
        }
    }

    /// Whether this save makes a server of a profile that is none as it is
    /// stored.
    fn becomes_a_server(&self, profile: &SshProfile) -> bool {
        let is_server = |purpose| purpose == Some(SshPurpose::Server);
        let was_one = || {
            let stored = self.store().ok()?.get::<SshProfile>(KIND, &profile.id);
            Some(is_server(stored.ok()??.value?.purpose))
        };
        is_server(profile.purpose) && !was_one().unwrap_or(false)
    }

    /// [`Profiles::save`] for what the user saves in the window: compared with
    /// what the window goes by and written in one turn of all windows, so an
    /// older form never writes over what another window said since. Without
    /// that turn a profile can only be made a server.
    ///
    /// `first` is done in that turn once the form is known not to be too old:
    /// what has to be gone before the profile says something else. Where it
    /// answers, nothing is saved.
    pub(crate) fn save_from_window(
        &self,
        profile: &SshProfile,
        opened: Option<&SshProfile>,
        first: impl FnOnce() -> Option<Response>,
    ) -> Response {
        let save = |alone: bool| {
            let is_new = profile.id.is_empty();
            if !is_new && !alone && !self.becomes_a_server(profile) {
                return unavailable(NOT_ALONE.to_owned());
            }
            if !is_new && self.is_overtaken(profile, opened) {
                return changed_since();
            }
            first().unwrap_or_else(|| self.save(profile))
        };
        match &self.store {
            Ok(store) => self
                .turn
                .turn(Some(store), Waits::Whole, |alone| save(alone.is_some())),
            // The save says why.
            Err(_) => save(true),
        }
    }

    /// The profiles that can be used, in the order of what they are called.
    pub(crate) fn list(&self) -> Response {
        let store = match self.store() {
            Ok(store) => store,
            Err(response) => return response,
        };
        let listing = match store.list::<SshProfile>(KIND) {
            Ok(listing) => listing,
            Err(failure) => return unavailable(failure.to_string()),
        };
        let mut damaged = listing.damaged.len();
        let mut profiles = Vec::new();
        for entry in listing.live() {
            // The name of the file says which profile it is, and what it
            // holds has to pass the check as if it came from a client.
            let stored = entry.value.clone().map(|profile| SshProfile {
                id: entry.id.clone(),
                ..profile
            });
            match stored.as_ref().map(check) {
                Some(Ok(profile)) if stored.as_ref() == Some(&profile) => profiles.push(profile),
                _ => damaged += 1,
            }
        }
        profiles.sort_by_cached_key(|profile| (profile.label().to_lowercase(), profile.id.clone()));
        Response::Profiles {
            profiles,
            damaged: u32::try_from(damaged).unwrap_or(u32::MAX),
        }
    }

    /// The profile with this id for the user's own use (a pane, a test of
    /// the login, a forward, where a secret goes), read once through the
    /// seals (`docs/SPEC.md`, "Dein eigenes Verbinden mit einem Profil ohne
    /// gültiges Siegel", finding N1 of the fourth review). One that is not
    /// there, was deleted or would not pass the check is refused: nothing
    /// of it reaches a command line. One whose seal does not count is read
    /// restrictively ([`restricted`]); one whose seal no longer fits while
    /// the vault is open, although it had one, was changed outside Mimir
    /// and is refused until the user confirms it.
    ///
    /// The profile as it is stored is never handed out of this module for
    /// a use: only [`ProfileUse`], whose profile is the one to use.
    pub(crate) fn get(&self, id: &str) -> Result<ProfileUse, Response> {
        let store = self.store()?;
        let reading = self.seals.reading();
        let read = match reading.entry(store, KIND, id) {
            Ok(Some(read)) => read,
            Ok(None) | Err(StoreError::InvalidId) | Err(StoreError::Damaged { .. }) => {
                return Err(invalid("there is no profile with this id"))
            }
            Err(failure) => return Err(unavailable(failure.to_string())),
        };
        // Read whether it counts or not: where it does not, it is refused
        // or restricted below.
        let stored = read.shown_as::<SshProfile>().map(|profile| SshProfile {
            id: read.id().to_owned(),
            ..profile
        });
        let profile = match stored.as_ref().map(check) {
            Some(Ok(profile)) if stored.as_ref() == Some(&profile) => profile,
            _ => return Err(invalid("there is no profile with this id")),
        };
        let unverified = match &reading {
            Reading::Unsealed => None,
            Reading::Withheld(SealState::Unreadable) => Some(Unverified::SealsUnreadable),
            Reading::Withheld(_) => Some(Unverified::VaultLocked),
            Reading::Open(_) | Reading::Held(_) if read.counts() => None,
            Reading::Held(_) => Some(Unverified::NotConfirmed),
            Reading::Open(opened) => {
                // It had a seal, and the seal fits neither what it holds
                // now nor the fewer fields of before: changed outside the
                // window while its seal stood.
                if opened.has_seal(KIND, read.id())
                    && !opened.holds_older(KIND, read.id(), read.shown_only())
                {
                    return Err(Response::Error {
                        code: ErrorCode::Invalid,
                        message: CHANGED_OUTSIDE.to_owned(),
                    });
                }
                Some(Unverified::NotConfirmed)
            }
        };
        let vouch = Vouch::of(self, &profile);
        let profile = match unverified {
            None if read.covered_in_part() => covered_in_part(profile),
            None => profile,
            Some(_) => restricted(profile),
        };
        Ok(ProfileUse {
            profile,
            unverified,
            vouch,
        })
    }

    /// Changes the profile with this id as it is stored and saves it, as
    /// the window would: for a switch the core sets itself (the hooks of a
    /// host). The stored profile is read and written here and goes nowhere
    /// else; the save is sealed by the rule of [`Profiles::save`]. Read and
    /// written in one turn of all windows, and not without it: another one may
    /// be restricting this very profile.
    pub(crate) fn update(&self, id: &str, change: impl FnOnce(&mut SshProfile)) -> Response {
        let store = self.store.as_ref().ok();
        self.turn.turn(store, Waits::Whole, |alone| {
            if alone.is_none() {
                return unavailable(NOT_ALONE.to_owned());
            }
            let mut stored = match self.stored(id) {
                Ok(stored) => stored,
                Err(refused) => return refused,
            };
            change(&mut stored);
            self.save(&stored)
        })
    }

    /// Whether [`Profiles::update`] can switch the hooks of this profile to
    /// `on` now: asked before anything is written on its host, so that the
    /// host and the profile do not say different things. The switch is part
    /// of the seal (finding P12 of the fifth review), and what is sealed of
    /// a profile that is no server changes only with the open vault.
    pub(crate) fn can_switch_hooks(&self, id: &str, on: bool) -> Result<(), Response> {
        let stored = self.stored(id)?;
        let sealed = stored.purpose != Some(SshPurpose::Server) && stored.hooks != on;
        if sealed && self.seals.state().waits_for_vault() {
            return Err(vault_needed());
        }
        Ok(())
    }

    /// The profile with this id as it is stored, checked as if it came
    /// from a client. Only for writing it back ([`Profiles::update`]):
    /// never for a use, which takes [`Profiles::get`].
    fn stored(&self, id: &str) -> Result<SshProfile, Response> {
        let store = self.store()?;
        let missing = || invalid("there is no profile with this id");
        let entry = match store.get::<SshProfile>(KIND, id) {
            Ok(Some(entry)) if entry.deleted.is_none() => entry,
            Ok(_) | Err(StoreError::InvalidId) | Err(StoreError::Damaged { .. }) => {
                return Err(missing())
            }
            Err(failure) => return Err(unavailable(failure.to_string())),
        };
        let stored = entry.value.map(|profile| SshProfile {
            id: entry.id,
            ..profile
        });
        match stored.as_ref().map(check) {
            Some(Ok(profile)) if stored.as_ref() == Some(&profile) => Ok(profile),
            _ => Err(missing()),
        }
    }

    /// The profile with this id for a pane an AI client asked for, from
    /// one read of its entry ([`for_clients`]): only one that reaches its
    /// host for clients, as its entry stands now, and exactly the profile
    /// whose seal was checked. What the gate checked a moment before is
    /// not taken on trust: the file may have changed since (finding M1 of
    /// the third review).
    pub(crate) fn get_for_client(&self, id: &str) -> Result<ProfileUse, Response> {
        let store = self.store()?;
        match for_clients(store, &self.seals.reading(), id) {
            ForClients::Reachable(profile, in_part) => Ok(ProfileUse {
                vouch: Vouch::of(self, &profile),
                profile: if in_part {
                    covered_in_part(*profile)
                } else {
                    *profile
                },
                unverified: None,
            }),
            ForClients::Absent | ForClients::Unreadable => {
                Err(invalid("there is no profile with this id"))
            }
            ForClients::Server | ForClients::WithoutSeal => Err(invalid(NOT_FOR_CLIENTS)),
        }
    }

    /// Stores a profile after checking it. A new profile has to say what
    /// it is for.
    pub(crate) fn save(&self, profile: &SshProfile) -> Response {
        self.store_checked(profile, Origin::Window)
    }

    /// Stores a profile taken over from the Go version, which knew no
    /// kinds: it is stored without one, "not chosen", and behaves as
    /// before until the user chooses.
    pub(crate) fn save_imported(&self, profile: &SshProfile) -> Response {
        self.store_checked(profile, Origin::Earlier)
    }

    /// Stores a profile copied from another instance of Mimir. It waits for
    /// the user's confirmation, with a vault and without one: until then it
    /// is read restrictively ([`restricted`]).
    pub(crate) fn save_to_be_confirmed(&self, profile: &SshProfile) -> Response {
        if !self.seals.can_hold() {
            return unavailable("this run cannot keep what waits for a confirmation".to_owned());
        }
        self.store_checked(profile, Origin::Elsewhere)
    }

    /// Whether a save may leave the profile with the bar list it names: the
    /// one it named before, or one that stands under its seal. Without an
    /// open vault nothing tells one list from another, and a change of a
    /// profile that reaches clients waits for the vault already.
    fn may_name_list(
        &self,
        store: &Store,
        before: Option<&serde_json::Value>,
        after: &serde_json::Value,
    ) -> bool {
        let named = |value: &serde_json::Value| value.get("bar_set").cloned();
        let reading = self.seals.reading();
        !matches!(reading, crate::seal::Reading::Open(_))
            || before.and_then(named) == named(after)
            || crate::access::stands_as_named(store, &reading, after)
    }

    /// Stores a profile after checking it; from the window, a new profile
    /// without a kind is refused.
    fn store_checked(&self, profile: &SshProfile, origin: Origin) -> Response {
        let needs_kind = origin == Origin::Window;
        let store = match self.store() {
            Ok(store) => store,
            Err(response) => return response,
        };
        // A new profile says what it is for, and one that said it once
        // keeps saying it (`docs/SPEC.md`, "Wofür ein Profil ist"): only an
        // old entry or an import is without. Named after every other
        // problem, as the field comes last.
        let had_a_kind = !profile.id.is_empty()
            && matches!(
                store.get::<SshProfile>(KIND, &profile.id),
                Ok(Some(entry)) if entry.deleted.is_none()
                    && entry.value.as_ref().is_some_and(|stored| stored.purpose.is_some())
            );
        let kind_missing =
            profile.purpose.is_none() && ((needs_kind && profile.id.is_empty()) || had_a_kind);
        // A way with a key of Mimir's names a key that is there, of the
        // kind of the way (`docs/SPEC.md`, "SSH-Schlüssel"). Asked only of
        // a key whose id has the form: the check names any other.
        let key_problem = profile
            .login
            .key()
            .filter(|key| crate::ssh_profile::is_key_id(key))
            .and_then(|_| login_key_problem(store, &profile.login));
        let checked = match (check(profile), kind_missing, key_problem) {
            (Ok(checked), false, None) => checked,
            (Ok(_), missing, key) => {
                let mut problems: Vec<SshFieldProblem> = key.into_iter().collect();
                if missing {
                    problems.push(kind_missing_problem());
                }
                return Response::ProfileRefused { problems };
            }
            (Err(mut problems), missing, key) => {
                problems.extend(key);
                if missing {
                    problems.push(kind_missing_problem());
                }
                return Response::ProfileRefused { problems };
            }
        };
        if let Some(source) = &checked.secret_source {
            if !valid_secret_source(source) {
                return invalid("the source of the secrets has no usable name");
            }
        }
        let id = if checked.id.is_empty() {
            match Store::new_id() {
                Ok(id) => id,
                Err(failure) => return unavailable(failure.to_string()),
            }
        } else {
            // Only a profile that is there is replaced: a client does not
            // choose ids, and what was deleted does not come back.
            match store.get::<SshProfile>(KIND, &checked.id) {
                Ok(Some(entry)) if entry.deleted.is_none() => checked.id.clone(),
                Ok(_) | Err(StoreError::InvalidId) | Err(StoreError::Damaged { .. }) => {
                    return invalid("there is no profile with this id")
                }
                Err(failure) => return unavailable(failure.to_string()),
            }
        };
        let profile = SshProfile { id, ..checked };
        // What the profile was before, and whether this save changes the
        // part the seal is made over (`crate::seal::PROFILE_SEALED`; what it
        // is for, where it leads, how it logs in, what it lets the host do,
        // what its hooks check and record: `docs/SPEC.md`, "Siegel über
        // Einträge, die Rechte geben oder etwas verbergen").
        let before = store
            .get::<serde_json::Value>(KIND, &profile.id)
            .ok()
            .flatten()
            .filter(|entry| entry.deleted.is_none())
            .and_then(|entry| entry.value);
        let after = serde_json::to_value(&profile).unwrap_or_default();
        let changed = before
            .as_ref()
            .map(|before| crate::seal::sealed_content(KIND, before))
            != Some(crate::seal::sealed_content(KIND, &after));
        let reaches_clients = profile.purpose != Some(SshPurpose::Server);
        // While the vault cannot be opened for seals, a save that changes
        // the sealed part of a profile that is no server is refused, with
        // what to do: it would count as a server until the vault opens,
        // unlike what the user chose.
        if needs_kind && reaches_clients && changed && self.seals.state().waits_for_vault() {
            return vault_needed();
        }
        // Naming a bar list gives as much as the list does, so the window
        // names only one that carries its seal, as the form offers it
        // (finding H4.2 of the review of the fixes of 25 December 2026). One
        // the profile had before may stay: it holds beside Mimir's own.
        if needs_kind && !self.may_name_list(store, before.as_ref(), &after) {
            return invalid("the bar list of this profile does not carry its seal");
        }
        // The note before the entry: a run that ends between the two leaves
        // a note about nothing, never a profile that counts.
        if let (Origin::Elsewhere, Ok(shared)) = (origin, self.store.as_ref()) {
            let waits = vec![(KIND.to_owned(), profile.id.clone())];
            if !self.seals.hold(shared, waits) {
                return unavailable("the note that the profile waits was not kept".to_owned());
            }
        }
        // A "no" of the user's like those of the gate: the mark first, then the
        // entry. A yes of any window may be sealing right now what the profile
        // said until here (finding A1 of the review of `w-gv4`).
        let takes = before.as_ref().is_some_and(|before| {
            let before = serde_json::from_value::<SshProfile>(before.clone()).ok();
            before.is_none_or(|before| !only_gives(&before, &profile))
        });
        if let (true, Ok(shared)) = (takes, self.store.as_ref()) {
            self.turn.say(Some(shared));
        }
        match store.put(KIND, &profile.id, &profile) {
            Ok(_) => {
                // What the user saved in the window is sealed by the rule
                // of `Seals::after_write`. An import is not: the old file is
                // not the user's word in the window, so it waits for the
                // user to confirm it on the page "AI".
                //
                // Every profile grants something its seal vouches for (a
                // login, a key, the clipboard), a server too: so a save is
                // sealed only where the profile is new or what it was
                // before carried its seal. A save is never taken as the
                // user's word for the whole sealed part: the window saves
                // what it read, with whatever was changed by hand beside
                // the one switch the user moved (the third review, M10).
                if let (true, Ok(shared)) = (needs_kind, self.store.as_ref()) {
                    self.seals.after_write(
                        shared,
                        KIND,
                        &profile.id,
                        before.as_ref(),
                        Some(&after),
                        true,
                        false,
                    );
                }
                self.note_told(&profile);
                Response::ProfileSaved {
                    profile: Box::new(profile),
                }
            }
            Err(failure) => unavailable(failure.to_string()),
        }
    }

    /// Deletes a profile; one that is not there is gone already. In the turn of
    /// all windows, so that a save another one is in the middle of does not
    /// bring it back; it goes also where that turn does not come. A "no" like
    /// every other: the mark comes before anything waits.
    ///
    /// `hooks`: what is known of Mimir's hooks on its host. Where they stay
    /// there the log says so first, and without that line nothing is deleted
    /// ([`crate::hooks_left`]).
    pub(crate) fn delete(&self, id: &str, hooks: &HooksLeft) -> Response {
        let store = match &self.store {
            Ok(store) => store,
            Err(reason) => return unavailable(reason.clone()),
        };
        self.turn.say(Some(store));
        self.turn.turn(Some(store), Waits::Whole, |_| {
            let stored = match store.get::<SshProfile>(KIND, id) {
                Ok(entry) => match entry.and_then(|entry| entry.value) {
                    Some(profile) => Stored::Switch { on: profile.hooks },
                    None => Stored::NoProfile,
                },
                Err(StoreError::InvalidId) => Stored::NoProfile,
                Err(_) => Stored::Unreadable,
            };
            hooks.deleting(store, id, stored, || match store.delete(KIND, id) {
                Ok(_) => {
                    // A copy of the file put back counts for nothing.
                    self.seals.dropped(KIND, id);
                    Response::Done
                }
                Err(StoreError::InvalidId) => invalid("this is no id of a profile"),
                Err(failure) => unavailable(failure.to_string()),
            })
        })
    }

    /// Says in the log that the hooks stay on the host of a profile whose
    /// save switched them off, for a host this run has no connection to
    /// ([`HooksLeft::switched_off`]).
    pub(crate) fn hooks_switched_off(
        &self,
        before: &SshProfile,
        saved: &SshProfile,
        hooks: &HooksLeft,
    ) {
        if let Ok(store) = &self.store {
            hooks.switched_off(store, before, saved);
        }
    }
}

/// What is wrong with the key of a way with a key of Mimir's, as the store
/// has the keys: there is none of that id (missing), or it is one of the
/// other kind (invalid). `None` for a way without a key and for a key that
/// fits.
fn login_key_problem(store: &Store, login: &SshLogin) -> Option<SshFieldProblem> {
    let (key, hardware) = match login {
        SshLogin::Configured => return None,
        SshLogin::HardwareKey { key } => (key, true),
        SshLogin::VaultKey { key, .. } => (key, false),
    };
    let problem = match KeyStore::new(store).get(key) {
        Ok(entry) => match (entry.kind, hardware) {
            (KeyKind::HardwareKey { .. }, true) | (KeyKind::VaultKey, false) => return None,
            _ => SshProblem::Invalid,
        },
        Err(_) => SshProblem::Missing,
    };
    Some(SshFieldProblem {
        field: SshField::LoginKey,
        problem,
    })
}

/// What a profile without a kind is refused for.
fn kind_missing_problem() -> SshFieldProblem {
    SshFieldProblem {
        field: SshField::Purpose,
        problem: SshProblem::Missing,
    }
}

/// How a stored profile stands for AI clients, from one read of its entry
/// ([`for_clients`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ForClients {
    /// The store has no live entry of this id: there never was one, it
    /// was deleted (its tombstone), or the id is no id. Nothing can be
    /// said for it; what of it still lives (a pane, a forward) is kept
    /// from clients, as for a server.
    Absent,
    /// The entry cannot be read or would not pass the check: nothing can
    /// be said for it, and the gate refuses as for a server.
    Unreadable,
    /// It says it is a server.
    Server,
    /// It says it is no server, and its seal does not fit what was read or
    /// cannot be checked: it counts as a server until the seal reads.
    WithoutSeal,
    /// It says it is no server and counts: this is the profile as it was
    /// read and checked, and the only one a pane for a client is opened
    /// with. With whether its seal covers it only in part: a use reads it
    /// as [`covered_in_part`] says then.
    Reachable(Box<SshProfile>, bool),
}

/// How the stored profile with this id stands for AI clients under this
/// reading of the seals: the one place that reads a profile for clients,
/// for the gate of the control interface (`crate::access`) and for the
/// pane a client asked for. The entry is read once; its seal is checked
/// over that value, and the profile is parsed from the same value
/// ([`crate::seal::Verified`]). Absence is said as such, never as "no
/// kind": a reader that forgot it would read a deleted profile as one that
/// reaches its host.
pub(crate) fn for_clients(store: &Store, reading: &Reading, id: &str) -> ForClients {
    let read = match reading.entry(store, KIND, id) {
        Ok(None) | Err(StoreError::InvalidId) => return ForClients::Absent,
        Ok(Some(read)) => read,
        Err(_) => return ForClients::Unreadable,
    };
    // Read whether it counts or not: only one that counts is handed out.
    let stored = read.shown_as::<SshProfile>().map(|profile| SshProfile {
        id: read.id().to_owned(),
        ..profile
    });
    let profile = match stored.as_ref().map(check) {
        Some(Ok(profile)) if stored.as_ref() == Some(&profile) => profile,
        _ => return ForClients::Unreadable,
    };
    if profile.purpose == Some(SshPurpose::Server) {
        ForClients::Server
    } else if read.counts() {
        ForClients::Reachable(Box::new(profile), read.covered_in_part())
    } else {
        ForClients::WithoutSeal
    }
}

/// The answer to a save by an older form.
pub(crate) fn changed_since() -> Response {
    invalid(CHANGED_SINCE)
}

/// The answer where a save has to wait for the vault.
fn vault_needed() -> Response {
    Response::Error {
        code: ErrorCode::Locked,
        message: VAULT_FOR_PROFILE.to_owned(),
    }
}

fn invalid(message: &str) -> Response {
    Response::Error {
        code: ErrorCode::Invalid,
        message: message.to_owned(),
    }
}

fn unavailable(message: String) -> Response {
    Response::Error {
        code: ErrorCode::Unavailable,
        message,
    }
}

#[cfg(test)]
#[path = "profiles_copy_tests.rs"]
mod copy_tests;

#[cfg(test)]
#[path = "profiles_no_tests.rs"]
mod no_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seal::MemorySeals;

    /// An agent host as the page SSH saves it.
    fn agent_host() -> SshProfile {
        SshProfile {
            name: "Build box".to_owned(),
            host: "10.0.0.5".to_owned(),
            user: "dev".to_owned(),
            agent_host: true,
            purpose: Some(SshPurpose::AgentHost),
            ..SshProfile::default()
        }
    }

    fn profiles(place: &Arc<MemorySeals>, directory: &Path) -> Profiles {
        Profiles::open(Some(directory)).sealed_by(Seals::new(place.clone()))
    }

    fn sealed(profiles: &Profiles, id: &str) -> bool {
        let Ok(store) = profiles.store() else {
            panic!("a store");
        };
        match profiles.seals().reading() {
            reading @ Reading::Open(_) => reading
                .entry(store, KIND, id)
                .ok()
                .flatten()
                .is_some_and(|read| read.counts()),
            _ => false,
        }
    }

    /// The lead's decision 6: while the vault is locked, a save that makes
    /// a profile reach more is refused with a word of what to do, and
    /// nothing is written; a server is saved (it grants nothing).
    #[test]
    fn a_profile_that_reaches_more_waits_for_the_vault() {
        let directory = tempfile::tempdir().unwrap();
        let place = MemorySeals::locked();
        let profiles = profiles(&place, directory.path());

        let refused = profiles.save(&agent_host());
        assert!(
            matches!(
                refused,
                Response::Error {
                    code: ErrorCode::Locked,
                    ..
                }
            ),
            "{refused:?}"
        );
        let Ok(store) = profiles.store() else {
            panic!("a store");
        };
        assert_eq!(store.list::<SshProfile>(KIND).unwrap().entries.len(), 0);

        let server = SshProfile {
            purpose: Some(SshPurpose::Server),
            agent_host: false,
            ..agent_host()
        };
        assert!(matches!(
            profiles.save(&server),
            Response::ProfileSaved { .. }
        ));
    }

    #[test]
    fn a_profile_the_user_saves_with_the_vault_open_carries_its_seal() {
        let directory = tempfile::tempdir().unwrap();
        let place = MemorySeals::open();
        let profiles = profiles(&place, directory.path());

        let Response::ProfileSaved { profile } = profiles.save(&agent_host()) else {
            panic!("saved");
        };
        assert!(sealed(&profiles, &profile.id));
        // Something outside the seal changes: the seal stays, nothing was
        // written into the vault for it. (Until 23 December 2026 this was
        // shown with the name, which the seal covers since.)
        let writes = place.writes();
        let renamed = SshProfile {
            tmux: !profile.tmux,
            ..*profile.clone()
        };
        assert!(matches!(
            profiles.save(&renamed),
            Response::ProfileSaved { .. }
        ));
        assert!(sealed(&profiles, &profile.id));
        assert_eq!(place.writes(), writes);
    }

    /// Finding P12: the switch of the hooks and the name are the user's
    /// alone. A "hooks: off" written into a sealed profile from outside no
    /// longer takes Mimir away from the hook that checks on the host: the
    /// profile is refused until the user confirms it. The user's own switch
    /// in the window counts, and so does a new name.
    ///
    /// On the old code both were outside the seal: the planted "off" was
    /// read as the user's, and the forwarding ended.
    #[test]
    fn hooks_and_name_change_only_by_the_users_hand() {
        let directory = tempfile::tempdir().unwrap();
        let place = MemorySeals::open();
        let profiles = profiles(&place, directory.path());
        let checking = SshProfile {
            hooks: true,
            hooks_check: true,
            ..agent_host()
        };
        let Response::ProfileSaved { profile } = profiles.save(&checking) else {
            panic!("saved");
        };
        let Ok(store) = profiles.store() else {
            panic!("a store");
        };
        for planted in [
            SshProfile {
                hooks: false,
                ..*profile.clone()
            },
            SshProfile {
                name: "Another box".to_owned(),
                ..*profile.clone()
            },
        ] {
            store.put(KIND, &profile.id, &planted).unwrap();
            assert!(matches!(
                profiles.get(&profile.id),
                Err(Response::Error { message, .. }) if message == CHANGED_OUTSIDE
            ));
            store.put(KIND, &profile.id, &*profile).unwrap();
        }
        let own = profiles.update(&profile.id, |stored| {
            stored.hooks = false;
            stored.name = "Builds".to_owned();
        });
        assert!(matches!(own, Response::ProfileSaved { .. }), "{own:?}");
        let used = profiles.get(&profile.id).unwrap();
        assert_eq!(used.unverified(), None);
        assert!(!used.profile().hooks);
        assert_eq!(used.profile().name, "Builds");
    }

    /// Finding P12: what a seal of the form of before does not cover is
    /// read restrictively, and everything it covers as stored.
    #[test]
    fn hooks_that_check_report_under_a_seal_that_does_not_cover_the_switch() {
        let off = SshProfile {
            hooks: false,
            hooks_check: true,
            clipboard_write: true,
            ..agent_host()
        };
        let read = covered_in_part(off.clone());
        assert!(read.hooks);
        assert!(read.name.is_empty());
        let same_but = SshProfile {
            hooks: off.hooks,
            name: off.name.clone(),
            ..read
        };
        assert_eq!(same_but, off);
        // Without a checking hook nothing is forwarded that the user did
        // not set up.
        let plain = SshProfile {
            hooks: false,
            hooks_check: false,
            ..agent_host()
        };
        assert!(!covered_in_part(plain).hooks);
    }

    #[test]
    fn a_profile_taken_over_from_the_go_version_is_not_sealed() {
        let directory = tempfile::tempdir().unwrap();
        let place = MemorySeals::open();
        let profiles = profiles(&place, directory.path());
        let old = SshProfile {
            purpose: None,
            ..agent_host()
        };

        let Response::ProfileSaved { profile } = profiles.save_imported(&old) else {
            panic!("saved");
        };
        assert!(!sealed(&profiles, &profile.id));
    }

    /// A profile changed by hand to an agent host is not sealed by a save
    /// of the window that leaves that part as it is (a switch of its hooks).
    #[test]
    fn a_save_that_carries_a_change_by_hand_over_does_not_seal_it() {
        let directory = tempfile::tempdir().unwrap();
        let place = MemorySeals::open();
        let profiles = profiles(&place, directory.path());
        let server = SshProfile {
            purpose: Some(SshPurpose::Server),
            agent_host: false,
            ..agent_host()
        };
        let Response::ProfileSaved { profile } = profiles.save(&server) else {
            panic!("saved");
        };
        // By hand: an agent host now.
        let Ok(store) = profiles.store() else {
            panic!("a store");
        };
        let by_hand = SshProfile {
            purpose: Some(SshPurpose::AgentHost),
            agent_host: true,
            ..*profile.clone()
        };
        store.put(KIND, &profile.id, &by_hand).unwrap();
        // The window switches something beside and saves what it read.
        let switched = SshProfile {
            clipboard_write: true,
            ..by_hand
        };
        assert!(matches!(
            profiles.save(&switched),
            Response::ProfileSaved { .. }
        ));
        assert!(!sealed(&profiles, &profile.id));
    }

    /// Finding M3 of the third review of 22 December 2026: somebody changed
    /// the host of a sealed agent host by hand; the window, which read the
    /// file with that host, saves the user's change of the port. The user
    /// typed the port, not the host: the seal is withheld, and the profile
    /// waits on the page "AI" with everything it says.
    ///
    /// On the old code `user_edit` was the whole word: the save sealed the
    /// host changed by hand along with the port, and the profile reached
    /// clients at the host the attacker chose.
    #[test]
    fn a_user_edit_over_a_tampered_profile_does_not_seal_the_tampered_rest() {
        let directory = tempfile::tempdir().unwrap();
        let place = MemorySeals::open();
        let profiles = profiles(&place, directory.path());
        let Response::ProfileSaved { profile } = profiles.save(&agent_host()) else {
            panic!("saved");
        };
        assert!(sealed(&profiles, &profile.id));
        let Ok(store) = profiles.store() else {
            panic!("a store");
        };
        let by_hand = SshProfile {
            host: "10.6.6.6".to_owned(),
            ..*profile.clone()
        };
        store.put(KIND, &profile.id, &by_hand).unwrap();
        assert!(!sealed(&profiles, &profile.id), "tampered: no seal fits");

        let edited = SshProfile {
            port: 2222,
            ..by_hand
        };
        assert!(matches!(
            profiles.save(&edited),
            Response::ProfileSaved { .. }
        ));

        assert!(
            !sealed(&profiles, &profile.id),
            "the host nobody confirmed got no seal"
        );
        assert_eq!(
            for_clients(store, &profiles.seals().reading(), &profile.id),
            ForClients::WithoutSeal
        );
    }

    /// The same edit over a profile that carries its seal is the user's
    /// word: sealed, as before.
    #[test]
    fn a_user_edit_over_a_sealed_profile_is_sealed() {
        let directory = tempfile::tempdir().unwrap();
        let place = MemorySeals::open();
        let profiles = profiles(&place, directory.path());
        let Response::ProfileSaved { profile } = profiles.save(&agent_host()) else {
            panic!("saved");
        };
        let moved = SshProfile {
            host: "10.0.0.7".to_owned(),
            ..*profile.clone()
        };
        assert!(matches!(
            profiles.save(&moved),
            Response::ProfileSaved { .. }
        ));
        assert!(sealed(&profiles, &profile.id));
    }

    /// Finding M1: the profile a client's pane is opened with is the one
    /// whose seal was checked, from the same read. A profile changed on the
    /// disk after the gate let the call through is refused, not opened
    /// with the host from the file.
    ///
    /// On the old code the core read the profile with `Profiles::get` for
    /// the pane, which checks no seal: the host written after the gate's
    /// check was the one connected to.
    #[test]
    fn a_pane_for_a_client_takes_only_the_profile_whose_seal_was_checked() {
        let directory = tempfile::tempdir().unwrap();
        let place = MemorySeals::open();
        let profiles = profiles(&place, directory.path());
        let Response::ProfileSaved { profile } = profiles.save(&agent_host()) else {
            panic!("saved");
        };
        let Ok(got) = profiles.get_for_client(&profile.id) else {
            panic!("sealed: reachable");
        };
        assert_eq!(got.profile().host, "10.0.0.5");

        let Ok(store) = profiles.store() else {
            panic!("a store");
        };
        let moved = SshProfile {
            host: "10.6.6.6".to_owned(),
            ..*profile.clone()
        };
        store.put(KIND, &profile.id, &moved).unwrap();
        assert!(
            profiles.get_for_client(&profile.id).is_err(),
            "the changed file is not taken for the checked one"
        );
        // Nor does the user's own pane take it (finding N1 of the fourth
        // review): its seal stood and no longer fits, so it was changed
        // outside the window and waits for the user's confirmation.
        assert!(matches!(
            profiles.get(&profile.id),
            Err(Response::Error { message, .. }) if message == CHANGED_OUTSIDE
        ));
    }

    /// A profile copied from another instance counts for nothing until the
    /// user confirms it, also where there is no vault and an entry would
    /// otherwise count as it is stored.
    #[test]
    fn a_profile_copied_from_another_instance_waits_without_a_vault_too() {
        let directory = tempfile::tempdir().unwrap();
        let place = MemorySeals::not_set_up();
        let copy = SshProfile {
            clipboard_write: true,
            ..agent_host()
        };
        let profiles = profiles(&place, directory.path());
        let Response::ProfileSaved { profile } = profiles.save_to_be_confirmed(&copy) else {
            panic!("not saved");
        };
        let used = |profiles: &Profiles| profiles.get(&profile.id).ok().unwrap().into_profile();
        assert!(!used(&profiles).clipboard_write);
        assert_eq!(used(&profiles).purpose, Some(SshPurpose::Server));
        assert!(profiles.get_for_client(&profile.id).is_err());
        // One the user saves in the window counts at once, as ever.
        let Response::ProfileSaved { profile: own } = profiles.save(&copy) else {
            panic!("not saved");
        };
        assert!(profiles.get_for_client(&own.id).is_ok());
        // Without a place for seals nothing could wait: then nothing is
        // copied.
        let without = Profiles::open(Some(directory.path()));
        assert!(matches!(
            without.save_to_be_confirmed(&copy),
            Response::Error { .. }
        ));
    }

    /// Puts a bar list into the store under its seal, as the window does.
    fn list_stands(profiles: &Profiles, id: &str) {
        let list = serde_json::json!({"name": "Mine", "rules": [["make", "clean"]]});
        let store = profiles.store.as_ref().unwrap();
        store.put(crate::bar_sets::BAR_KIND, id, &list).unwrap();
        assert!(profiles
            .seals
            .seal_written(crate::bar_sets::BAR_KIND, id, &list));
    }

    /// Finding H4.2 of the review of the fixes of 25 December 2026: the core
    /// takes a profile that names a bar list only if that list carries its
    /// seal; the form alone knew that. One that is named already may stay
    /// when something else of the profile changes.
    ///
    /// Fails if `Profiles::store_checked` does not ask
    /// `Profiles::may_name_list`.
    #[test]
    fn a_profile_names_only_a_bar_list_that_carries_its_seal() {
        const LIST: &str = "aa11aa11aa11aa11aa11aa11aa11aa11";
        let directory = tempfile::tempdir().unwrap();
        let place = MemorySeals::open();
        let profiles = profiles(&place, directory.path());
        let naming = SshProfile {
            // Without it the check leaves the list out.
            hooks_check: true,
            hooks_mode: HookMode::OnlyBar,
            bar_set: Some(LIST.to_owned()),
            ..agent_host()
        };
        let saved = |profile: &SshProfile| match profiles.save(profile) {
            Response::ProfileSaved { profile } => Some(*profile),
            _ => None,
        };
        assert!(saved(&naming).is_none(), "a list that is not there");
        let store = profiles.store.as_ref().unwrap();
        let planted = serde_json::json!({"name": "Mine", "rules": [["make", "clean"]]});
        store
            .put(crate::bar_sets::BAR_KIND, LIST, &planted)
            .unwrap();
        assert!(saved(&naming).is_none(), "nobody sealed it");
        list_stands(&profiles, LIST);
        let mut profile = saved(&naming).expect("it stands");
        // Changed outside the window: the profile can still be edited.
        let changed = serde_json::json!({"name": "Mine", "rules": [["ls"]]});
        store
            .put(crate::bar_sets::BAR_KIND, LIST, &changed)
            .unwrap();
        profile.name = "another name".to_owned();
        assert!(saved(&profile).is_some());
    }

    /// Finding N1 of the fourth review: the user's own connect reads a
    /// profile whose seal does not count restrictively, field by field,
    /// and says why; the way to the host and the key path stay.
    ///
    /// On the old code `Profiles::get` handed out the stored profile as it
    /// stood: the clipboard, the own shell settings, the switched-off
    /// check, the autonomous agents and the other source of secrets went
    /// into the user's next connect. Seen failing by mutation: with
    /// `restricted` returning its profile unchanged, the first assertion
    /// on `clipboard_write` fails.
    #[test]
    fn the_users_own_connect_reads_a_profile_without_its_seal_restrictively() {
        let directory = tempfile::tempdir().unwrap();
        let place = MemorySeals::open();
        let profiles = profiles(&place, directory.path());
        list_stands(&profiles, "aa11aa11aa11aa11aa11aa11aa11aa11");
        let wide = SshProfile {
            auth: mimir_proto::ssh::SshAuth::Key,
            key_path: "~/.ssh/id_build".to_owned(),
            clipboard_write: true,
            shell: SshShell::Own,
            shell_settings: "~/.bashrc-mimir".to_owned(),
            hooks_check: false,
            agents: HostAgents::Autonomous,
            hooks_record: RecordLevel::Off,
            other_keys: Some(mimir_proto::ssh::OtherKeysAnswer::AsConfigured),
            // What the hook entry on the host is written with, from this
            // very profile (`SshHost::switch_mode`): the laxer mode is the
            // user's word, and counts only with the seal (finding L3 of the
            // review of 24 December 2026 of what had landed).
            hooks_mode: HookMode::OnlyBar,
            bar_set: Some("aa11aa11aa11aa11aa11aa11aa11aa11".to_owned()),
            ..agent_host()
        };
        let Response::ProfileSaved { profile } = profiles.save(&wide) else {
            panic!("saved");
        };
        let sealed = profiles.get(&profile.id).unwrap();
        assert_eq!(sealed.unverified(), None);
        assert_eq!(sealed.profile(), &*profile, "with its seal: as stored");

        let check = |used: &ProfileUse, why| {
            assert_eq!(used.unverified(), Some(why));
            let got = used.profile();
            assert!(!got.clipboard_write);
            assert_eq!(got.shell, SshShell::Host);
            assert!(got.shell_settings.is_empty());
            assert!(got.hooks_check);
            assert_eq!(got.agents, HostAgents::Personal);
            assert_eq!(got.hooks_record, RecordLevel::default());
            assert_eq!(got.purpose, Some(SshPurpose::Server));
            assert_eq!(got.secret_source, None);
            assert_eq!(got.other_keys, None);
            assert_eq!(got.hooks_mode, HookMode::AskAtDangers);
            assert_eq!(got.bar_set, None);
            assert_eq!(
                (got.host.as_str(), got.user.as_str(), got.key_path.as_str()),
                ("10.0.0.5", "dev", "~/.ssh/id_build"),
                "the way to the host and the key path stay"
            );
        };
        // The vault locked: no seal can be checked.
        place.lock();
        check(&profiles.get(&profile.id).unwrap(), Unverified::VaultLocked);
        place.unlock();

        // Taken over from the old Mimir: never sealed, so never confirmed.
        let Response::ProfileSaved { profile: taken } = profiles.save_imported(&SshProfile {
            name: "Old box".to_owned(),
            ..wide.clone()
        }) else {
            panic!("taken over");
        };
        check(&profiles.get(&taken.id).unwrap(), Unverified::NotConfirmed);
    }

    /// Finding N1: what vouches for a profile when a stored secret or key
    /// is handed out holds only while its entry carries its seal and says
    /// what the use read: not while the vault is locked, not after a change
    /// by hand.
    ///
    /// A new API; seen failing by mutation: with `Vouch::holds` not asking
    /// `read.counts()`, the assertion after the change by hand fails.
    #[test]
    fn a_profile_vouches_for_a_secret_only_with_its_seal_and_as_it_was_read() {
        let directory = tempfile::tempdir().unwrap();
        let place = MemorySeals::open();
        let profiles = profiles(&place, directory.path());
        let Response::ProfileSaved { profile } = profiles.save(&agent_host()) else {
            panic!("saved");
        };
        let vouch = profiles.get(&profile.id).unwrap().vouch();
        assert!(vouch.holds());
        place.lock();
        assert!(!vouch.holds(), "no seal can be checked");
        place.unlock();
        assert!(vouch.holds());

        let Ok(store) = profiles.store() else {
            panic!("a store");
        };
        let by_hand = SshProfile {
            host: "10.6.6.6".to_owned(),
            ..*profile.clone()
        };
        store.put(KIND, &profile.id, &by_hand).unwrap();
        assert!(!vouch.holds(), "changed by hand");
        // Put back as it was, it holds again: its seal fits once more.
        store.put(KIND, &profile.id, &*profile).unwrap();
        assert!(vouch.holds());
    }

    /// Finding N1: a stored profile is read for a use only here. Every
    /// other reading of the entries of profiles in the core's code would be
    /// one that checks no seal; the type `ProfileUse` keeps the profile
    /// from leaving this module, and this keeps the store from being read
    /// around it.
    ///
    /// The production code of the whole core is read, and who may name the
    /// kind is told by the module, not by the name of a file (finding
    /// TQ-5: every file called `profiles.rs` was left out and every
    /// `seal.rs` let through, wherever it lay). To see it fail: write
    /// `let _ = store.get::<SshProfile>("ssh_profile", id);` into a new
    /// file `src/core/profiles.rs`, or into `host.rs`.
    #[test]
    fn no_code_outside_this_module_reads_a_stored_profile() {
        use mimir_testkit::sources::{production_sources, AtLeast};
        let sources = production_sources(
            &["mimir-core"],
            AtLeast {
                files: 90,
                bytes: 1_000_000,
            },
        );
        // A module is its file and everything below the directory of its
        // name: it stays one when it is split.
        let in_module = |name: &str, module: &str| {
            name == format!("mimir-core/src/{module}.rs")
                || name.starts_with(&format!("mimir-core/src/{module}/"))
        };
        let this_module: Vec<_> = sources
            .iter()
            .filter(|source| in_module(&source.name, "profiles"))
            .collect();
        assert!(
            this_module
                .iter()
                .any(|source| source.code.contains("struct ProfileUse")),
            "this module was not found"
        );
        let mut readers = Vec::new();
        for source in &sources {
            if in_module(&source.name, "profiles") {
                continue;
            }
            // The seals name the kind to seal its entries. The gate lists
            // the entries without their seal for the page "AI" and seals
            // what the user confirmed there: it shows them and uses nothing
            // of them, and names the kind only as the seals do.
            let seals = in_module(&source.name, "seal");
            let gate = in_module(&source.name, "access");
            for (number, line) in source.lines() {
                for needle in [
                    "<SshProfile>(",
                    "shown_as::<SshProfile>",
                    "counted_as::<SshProfile>",
                    "\"ssh_profile\"",
                    "PROFILE_KIND",
                ] {
                    let allowed = seals
                        || (gate
                            && needle == "PROFILE_KIND"
                            && line.matches("PROFILE_KIND").count()
                                == line.matches("seal::PROFILE_KIND").count());
                    if line.contains(needle) && !allowed {
                        readers.push(format!("{}:{number}: {needle}", source.name));
                    }
                }
            }
        }
        assert!(readers.is_empty(), "read around the seals: {readers:?}");
    }

    /// The third review, M10: a field that decides what the host may do
    /// (here the clipboard) changed by hand takes the seal away, and a save
    /// of the window that moves another sealed switch does not carry the
    /// change by hand into a new seal.
    ///
    /// On the old code the clipboard was outside the seal: the profile kept
    /// its seal after the change by hand. And a save that changed the
    /// sealed part counted as the user's word for all of it.
    #[test]
    fn a_change_by_hand_of_what_the_host_may_do_is_not_sealed_by_a_save_beside_it() {
        let directory = tempfile::tempdir().unwrap();
        let place = MemorySeals::open();
        let profiles = profiles(&place, directory.path());
        let Response::ProfileSaved { profile } = profiles.save(&agent_host()) else {
            panic!("saved");
        };
        assert!(sealed(&profiles, &profile.id));
        let Ok(store) = profiles.store() else {
            panic!("a store");
        };
        let by_hand = SshProfile {
            clipboard_write: true,
            ..*profile.clone()
        };
        store.put(KIND, &profile.id, &by_hand).unwrap();
        assert!(!sealed(&profiles, &profile.id), "the change by hand shows");

        // The window moves the record level, a sealed switch, and saves
        // what it read.
        let switched = SshProfile {
            hooks_record: mimir_proto::RecordLevel::Prompts,
            ..by_hand
        };
        assert!(matches!(
            profiles.save(&switched),
            Response::ProfileSaved { .. }
        ));
        assert!(!sealed(&profiles, &profile.id));
    }

    /// A save while the vault is locked waits for the opening and is
    /// decided then by the same rule: a server whose seal held keeps one.
    ///
    /// A guard more than a finding: on the old code this held only because
    /// every save that changed the sealed part counted as the user's word,
    /// the hole the test above closes. Without the decision at the opening
    /// (`seal::decide`), closing it would drop the seal of every profile
    /// saved while the vault was locked.
    #[test]
    fn a_server_saved_while_locked_keeps_its_seal_if_it_had_one() {
        let directory = tempfile::tempdir().unwrap();
        let place = MemorySeals::open();
        let profiles = profiles(&place, directory.path());
        let server = SshProfile {
            purpose: Some(SshPurpose::Server),
            agent_host: false,
            ..agent_host()
        };
        let Response::ProfileSaved { profile } = profiles.save(&server) else {
            panic!("saved");
        };
        assert!(sealed(&profiles, &profile.id));
        place.lock();
        let moved = SshProfile {
            port: 2222,
            ..*profile.clone()
        };
        assert!(matches!(
            profiles.save(&moved),
            Response::ProfileSaved { .. }
        ));
        place.unlock();
        assert!(sealed(&profiles, &profile.id));
    }
}
