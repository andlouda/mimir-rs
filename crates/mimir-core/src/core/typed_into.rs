//! Which panes something was typed into, so that a line the core sends
//! with Enter never follows text that stands in the input of a pane
//! already (`docs/SPEC.md`, "Seite Sitzungen", "Nur in ein Pane, in das
//! noch nichts getippt wurde").
//!
//! The line that resumes a session is sent with Enter. A shell whose user
//! has typed half a line still "waits at its prompt", so that proof does
//! not say that the line is empty: `rm -rf ` typed by the user and then
//! the line of the core would run as one command. The core therefore
//! sends such a line only into a pane that has taken no text at all since
//! it was opened: none of the user, none of a client, none of the core
//! itself (so a line is never sent into the same pane twice either), and
//! never into a pane whose session was there before the pane
//! ([`TypedInto::existed_before`]).
//!
//! The decision is taken where the input is handled, in the order of the
//! core's own queue: what the user typed before the line counts, however
//! close the two came. The line says of itself what it is: its stamp
//! carries the word ([`crate::input_latch::FirstLine`]), so that every such
//! line is judged and no other input can be taken for one (finding R3-L1
//! of the review of 25 December 2026).
//!
//! In the same place and the same order stands the second look at the
//! isolation of a pane for a line typed for a client (finding R3-L2): an
//! isolation the core was told of before it takes the line up wins,
//! however late it came. And what a client may resume was looked at when
//! its request came in; any isolation since makes that look stale, and
//! the line is not sent.
//!
//! Nothing of what was typed is kept, only that something was.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use mimir_proto::{ErrorCode, PaneId, Request, Response};

use super::{error, unknown};
use crate::input_latch::Stamp;

/// What is said where the line is not sent because the pane has taken
/// text before. Fixed words; nothing of what was typed.
pub(super) const TYPED_FIRST: &str =
    "something was typed into the pane before: the line was not sent";
/// What is said where the line for a client is not sent because a pane was
/// isolated since its request came in: what it may resume has to be
/// looked at anew. Asking again does that.
pub(super) const ISOLATED_SINCE: &str =
    "a pane was isolated meanwhile: the line was not sent, ask again";

/// What a request is to this place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// It puts text into the input of this pane.
    Text(PaneId),
    /// It tells the core that this pane is isolated, or not any more.
    Isolation(PaneId, bool),
    /// Neither.
    Other,
}

/// What a request is to this place. Every request is named: one that is
/// new does not build until somebody has said whether it puts text into a
/// pane (point 5 of the review's notes on the merge with `main`). What the
/// core types itself for a request (the line of [`Request::TypeResume`],
/// the command of [`Request::InstallTmux`], the path after an upload)
/// comes through here again as its own [`Request::Input`] or
/// [`Request::Paste`] and is text then.
fn kind_of(request: &Request) -> Kind {
    match request {
        Request::Input { pane, .. }
        | Request::Paste { pane, .. }
        | Request::PasteAsText { pane, .. }
        | Request::UploadToPane { pane, .. } => Kind::Text(*pane),
        Request::SealRecord { pane, isolated } | Request::KeepIsolation { pane, isolated } => {
            Kind::Isolation(*pane, *isolated)
        }
        Request::OpenPane { .. }
        | Request::ReopenPane { .. }
        | Request::SessionDirectories { .. }
        | Request::SessionMade { .. }
        | Request::ClosePane { .. }
        | Request::DetachPane { .. }
        | Request::Resize { .. }
        | Request::ReadPane { .. }
        | Request::ListPanes { .. }
        | Request::Agent { .. }
        | Request::Agents { .. }
        | Request::PaneBranches { .. }
        | Request::PaneForegrounds { .. }
        | Request::PaneLoads { .. }
        | Request::PaneRemote { .. }
        | Request::ShellWaits { .. }
        | Request::ListSessions { .. }
        | Request::ListSessionsWithoutPane { .. }
        | Request::DescribeSessionsWithoutPane { .. }
        | Request::EndSession { .. }
        | Request::ListHostSessions { .. }
        | Request::ListSessionsOnHost { .. }
        | Request::DescribeSessionsOnHost { .. }
        | Request::AgentSessions { .. }
        | Request::LiftIsolatedMark { .. }
        | Request::IsolatedPaneRecords { .. }
        | Request::TypeResume { .. }
        | Request::HostConnected { .. }
        | Request::EndHostSession { .. }
        | Request::Host { .. }
        | Request::ListProfiles { .. }
        | Request::SaveProfile { .. }
        | Request::DeleteProfile { .. }
        | Request::ListKeys { .. }
        | Request::ImportGoProfiles { .. }
        | Request::CopyProductionProfiles { .. }
        | Request::ImportGoKnownHosts { .. }
        | Request::KnownHosts { .. }
        | Request::ConfirmKnownHosts { .. }
        | Request::ChangedHostKey { .. }
        | Request::RemoveHostKey { .. }
        | Request::Vault { .. }
        | Request::SetUpVault { .. }
        | Request::UnlockVault { .. }
        | Request::LockVault { .. }
        | Request::VaultLocking { .. }
        | Request::SetVaultAutoLock { .. }
        | Request::StoreSecret { .. }
        | Request::ForgetSecret { .. }
        | Request::VaultWays { .. }
        | Request::HardwareKey { .. }
        | Request::UnlockVaultWithKey { .. }
        | Request::AddVaultKey { .. }
        | Request::RemoveVaultWay { .. }
        | Request::ChangeMasterPassword { .. }
        | Request::VaultHealth { .. }
        | Request::AnswerForNewVaultKey { .. }
        | Request::TakeOverVault { .. }
        | Request::DeleteVault { .. }
        | Request::ConfirmVaultGone { .. }
        | Request::OpenVaultUnprotected { .. }
        | Request::StartSealsAnew { .. }
        | Request::ExportVault { .. }
        | Request::ReadVaultExport { .. }
        | Request::ImportVault { .. }
        | Request::SecretSources { .. }
        | Request::KeyringEntries { .. }
        | Request::OpenSshPane { .. }
        | Request::TestSshProfile { .. }
        | Request::AnswerOtherKeys { .. }
        | Request::ConnectUnconfirmed { .. }
        | Request::TmuxOffer { .. }
        | Request::InstallTmux { .. }
        | Request::ListHostHooks { .. }
        | Request::HostHooksFile { .. }
        | Request::PlanHostHooks { .. }
        | Request::ApplyHostHooks { .. }
        | Request::ListChecks { .. }
        | Request::ReadRecord { .. }
        | Request::DeleteRecord { .. }
        | Request::RecordStatus { .. }
        | Request::SealPlainRecord { .. }
        | Request::RemovePlainRecord { .. }
        | Request::SetLocalRecordLevel { .. }
        | Request::ListForwards { .. }
        | Request::AddForward { .. }
        | Request::RemoveForward { .. }
        | Request::ListSshKeys { .. }
        | Request::MakeVaultSshKey { .. }
        | Request::MakeHardwareSshKey { .. }
        | Request::DeleteSshKey { .. } => Kind::Other,
    }
}

#[derive(Default)]
struct Noted {
    /// The panes that have taken text, or whose session was there before
    /// them.
    typed: HashSet<PaneId>,
    /// The panes the core was told are isolated.
    isolated: HashSet<PaneId>,
    /// How many isolations the core was told of.
    isolations: u64,
}

/// Shared with the work that left the core to ask a host.
#[derive(Clone, Default)]
pub(super) struct TypedInto(Arc<Mutex<Noted>>);

impl TypedInto {
    fn noted(&self) -> MutexGuard<'_, Noted> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the pane has taken text.
    pub(super) fn holds(&self, pane: PaneId) -> bool {
        self.noted().typed.contains(&pane)
    }

    /// How many isolations the core was told of so far, for the stamp of a
    /// line whose request comes in now.
    pub(super) fn isolations(&self) -> u64 {
        self.noted().isolations
    }

    /// Notes for a pane that was just opened whether its session was there
    /// before it: a session that is taken up again may hold half a line
    /// of an earlier pane, of another Mimir or of a `tmux attach`, and
    /// counts as having taken text.
    pub(super) fn existed_before(&self, pane: PaneId, existed: bool) {
        if existed {
            self.noted().typed.insert(pane);
        }
    }

    /// Looks at a request as the core takes it up.
    ///
    /// Input that may leave text is noted for its pane, and what the core
    /// is told of an isolation is noted too. `Some` only for a line that
    /// may only be the first text of its pane ([`Stamp::first_line`]): the
    /// answer that refuses it, and the line is not sent. It is refused if
    /// its pane has taken text before, and, typed for a client, if its
    /// pane was isolated by then (the answer of a pane that is not there)
    /// or any pane was isolated since its request came in.
    pub(super) fn takes(&self, request: &Request, stamp: Stamp) -> Option<Response> {
        let mut noted = self.noted();
        let pane = match kind_of(request) {
            Kind::Text(pane) => pane,
            Kind::Isolation(pane, true) => {
                noted.isolated.insert(pane);
                noted.isolations += 1;
                return None;
            }
            Kind::Isolation(pane, false) => {
                noted.isolated.remove(&pane);
                return None;
            }
            Kind::Other => return None,
        };
        if !stamp.leaves_text() {
            return None;
        }
        // Noted also where the line is refused: whatever comes next into
        // this pane is not the first text there.
        let fresh = noted.typed.insert(pane);
        let first = stamp.first()?;
        if first.for_client && noted.isolated.contains(&pane) {
            return Some(unknown(pane));
        }
        if first.for_client && first.isolations != noted.isolations {
            return Some(error(ErrorCode::Unavailable, ISOLATED_SINCE));
        }
        (!fresh).then(|| error(ErrorCode::Invalid, TYPED_FIRST))
    }

    /// Forgets a pane that is gone.
    pub(super) fn forget(&self, pane: PaneId) {
        let mut noted = self.noted();
        noted.typed.remove(&pane);
        noted.isolated.remove(&pane);
    }
}

#[cfg(test)]
#[path = "typed_into_tests.rs"]
mod tests;
