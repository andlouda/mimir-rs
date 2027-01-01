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
//! In the same place and the same order stands the look at the isolation
//! of the pane (finding R5-M2 of the review of the earlier sessions): a
//! line that starts a session which resumes isolated goes only into a
//! pane the core was told is isolated (`SealRecord`, `KeepIsolation`), and
//! an isolation that was lifted before the core takes the line up has
//! been lifted, however late that came. The core decides this itself:
//! whoever asks for the line, a window with a mistake in it or the test
//! interface, cannot start such a session in a pane clients read.
//!
//! Nothing of what was typed is kept, only that something was.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use mimir_proto::{ErrorCode, PaneId, Request, Response};

use super::error;
use crate::input_latch::Stamp;

/// What is said where the line is not sent because the pane has taken
/// text before. Fixed words; nothing of what was typed.
pub(super) const TYPED_FIRST: &str =
    "something was typed into the pane before: the line was not sent";
/// What is said where the line is not sent because its session resumes
/// isolated and the pane is not one the core was told is isolated.
pub(super) const NOT_ISOLATED: &str =
    "this session resumes isolated, and the pane is not isolated: the line was not sent";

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
        | Request::TalkTo { pane, .. }
        | Request::UploadToPane { pane, .. } => Kind::Text(*pane),
        Request::SealRecord { pane, isolated, .. } | Request::KeepIsolation { pane, isolated } => {
            Kind::Isolation(*pane, *isolated)
        }
        Request::OpenPane { .. }
        | Request::OpenPaneIn { .. }
        | Request::SetPaneRuntime { .. }
        | Request::PaneRuntimes { .. }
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
        | Request::AgentInFront { .. }
        | Request::ShellPlace { .. }
        | Request::PaneOfProcess { .. }
        | Request::HeldCalls { .. }
        | Request::AnswerHeld { .. }
        | Request::AdmitEnter { .. }
        | Request::ListSessions { .. }
        | Request::ListSessionsWithoutPane { .. }
        | Request::DescribeSessionsWithoutPane { .. }
        | Request::EndSession { .. }
        | Request::ListHostSessions { .. }
        | Request::ListSessionsOnHost { .. }
        | Request::DescribeSessionsOnHost { .. }
        | Request::AgentSessions { .. }
        | Request::IsolatedPaneRecords { .. }
        | Request::FromIsolatedPane { .. }
        | Request::TypeResume { .. }
        | Request::HostConnected { .. }
        | Request::EndHostSession { .. }
        | Request::Host { .. }
        | Request::ListProfiles { .. }
        | Request::SaveProfile { .. }
        | Request::SaveProfileForm { .. }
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
        | Request::ProveForVaultKey { .. }
        | Request::ForgetVaultProof { .. }
        | Request::SetMasterByKey { .. }
        | Request::AddVaultKey { .. }
        | Request::RemoveVaultWay { .. }
        | Request::KeepOnlyVaultWays { .. }
        | Request::ChangeMasterPassword { .. }
        | Request::VaultHealth { .. }
        | Request::AnswerForNewVaultKey { .. }
        | Request::TakeOverVault { .. }
        | Request::DeleteVault { .. }
        | Request::ConfirmVaultGone { .. }
        | Request::OpenVaultUnprotected { .. }
        | Request::StartSealsAnew { .. }
        | Request::MakeRecordKeyAnew { .. }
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

    /// Whether the core was told that the pane is isolated, and not since
    /// that it is not any more.
    pub(super) fn is_isolated(&self, pane: PaneId) -> bool {
        self.noted().isolated.contains(&pane)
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

    /// Looks at a request as the core takes it up. `panes` are the panes
    /// there are: nothing is noted for a number that names none (finding
    /// R5-L7; whoever answers the request says that the pane is not there).
    ///
    /// Input that may leave text is noted for its pane, and what the core
    /// is told of an isolation is noted too. `Some` only for a line that
    /// may only be the first text of its pane ([`Stamp::first_line`]): the
    /// answer that refuses it, and the line is not sent. It is refused if
    /// it starts a session that resumes isolated and its pane is not
    /// isolated by what the core was told up to this moment, and if its
    /// pane has taken text before.
    pub(super) fn takes<Pane>(
        &self,
        request: &Request,
        stamp: Stamp,
        panes: &HashMap<PaneId, Pane>,
    ) -> Option<Response> {
        let mut noted = self.noted();
        let pane = match kind_of(request) {
            Kind::Text(pane) | Kind::Isolation(pane, _) if !panes.contains_key(&pane) => {
                return None;
            }
            Kind::Text(pane) => pane,
            Kind::Isolation(pane, true) => {
                noted.isolated.insert(pane);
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
        if first.must_be_isolated && !noted.isolated.contains(&pane) {
            return Some(error(ErrorCode::Invalid, NOT_ISOLATED));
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
