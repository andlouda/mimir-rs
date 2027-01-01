//! What a request reaches: a pane, the sessions panes are held in, the
//! record of more than one pane, or none of these (`docs/SPEC.md`,
//! "Isolation: was über ein Terminal hinaus gilt", finding I5 of the audit
//! of the isolation).
//!
//! Whoever lets requests in from outside the window (the test interface)
//! asked [`Request::pane`] alone, and a request that names no pane passed:
//! the record of every pane, a session whose isolated pane was detached.
//! Here every request is put into one of four kinds, **one by one and
//! with no arm for "the rest"**: a request that is added to the protocol
//! does not build until somebody has said what it reaches.

use crate::{PaneId, RecordScope, Request};

/// What a request reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// One pane, by its number.
    Pane(PaneId),
    /// Sessions panes are or were held in: it lists, describes, opens or
    /// ends them. One of them may be the session of an isolated pane.
    Sessions,
    /// The record of the agents of more than one pane: a host, or all.
    RecordOfMany,
    /// What the core tells the window alone: which panes ran isolated.
    /// Nobody who comes in from outside the window gets it.
    WindowOnly,
    /// None of these.
    Other,
}

impl Request {
    /// What the request reaches.
    pub fn reach(&self) -> Reach {
        match self {
            Request::ClosePane { pane }
            | Request::AnswerOtherKeys { pane, .. }
            | Request::ConnectUnconfirmed { pane, .. }
            | Request::DetachPane { pane }
            | Request::UploadToPane { pane, .. }
            | Request::Input { pane, .. }
            | Request::Paste { pane, .. }
            | Request::PasteAsText { pane, .. }
            | Request::Resize { pane, .. }
            | Request::ReadPane { pane, .. }
            | Request::Agent { pane, .. }
            | Request::PaneRemote { pane }
            | Request::SessionMade { pane }
            | Request::ChangedHostKey { pane }
            | Request::RemoveHostKey { pane, .. }
            | Request::ShellWaits { pane }
            | Request::AgentInFront { pane }
            | Request::TalkTo { pane, .. }
            | Request::ShellPlace { pane }
            | Request::TmuxOffer { pane }
            | Request::InstallTmux { pane }
            | Request::SealRecord { pane, .. }
            | Request::KeepIsolation { pane, .. }
            | Request::TypeResume { pane, .. }
            | Request::ReadRecord {
                scope: RecordScope::Pane { pane },
                ..
            }
            | Request::DeleteRecord {
                scope: RecordScope::Pane { pane },
            } => Reach::Pane(*pane),
            Request::ReadRecord {
                scope: RecordScope::Host { .. } | RecordScope::All {},
                ..
            }
            | Request::DeleteRecord {
                scope: RecordScope::Host { .. } | RecordScope::All {},
            } => Reach::RecordOfMany,
            // Whether a process runs in an isolated pane is asked by Mimir's
            // own look at its clients, and by nobody from outside.
            // Which panes ran isolated is the window's to know as well.
            // And what panes run in from now on is the user's to say, in the
            // window: a pane without a box reaches every other.
            // In which pane a process runs is Mimir's own question too.
            // And which calls of agents are held, and the answer to one: the
            // window's, and through it the gate's.
            Request::FromIsolatedPane { .. }
            | Request::PaneOfProcess { .. }
            | Request::HeldCalls {}
            | Request::AnswerHeld { .. }
            | Request::AdmitEnter { .. }
            | Request::IsolatedPaneRecords {}
            | Request::OpenPaneIn { .. }
            | Request::SetPaneRuntime { .. } => Reach::WindowOnly,
            Request::RecordStatus {}
            | Request::SealPlainRecord {}
            | Request::RemovePlainRecord {}
            | Request::SetLocalRecordLevel { .. } => Reach::Other,
            // A pane in a session that is named: the session may be one an
            // isolated pane was held in.
            Request::OpenPane {
                session: Some(_), ..
            }
            | Request::ReopenPane { .. }
            | Request::DescribeSessionsWithoutPane {}
            | Request::ListSessions {}
            | Request::ListSessionsWithoutPane {}
            | Request::EndSession { .. }
            | Request::ListHostSessions {}
            | Request::ListSessionsOnHost { .. }
            | Request::DescribeSessionsOnHost { .. }
            | Request::EndHostSession { .. }
            // The earlier sessions of an agent: one of them may have run in
            // an isolated pane.
            | Request::AgentSessions { .. }
            | Request::OpenSshPane {
                session: Some(_), ..
            } => Reach::Sessions,
            Request::OpenPane { .. }
            | Request::OpenSshPane { .. }
            | Request::PaneRuntimes {}
            | Request::SessionDirectories {}
            | Request::Agents {}
            | Request::PaneBranches {}
            | Request::PaneForegrounds {}
            | Request::PaneLoads {}
            | Request::HostConnected { .. }
            | Request::Host {}
            | Request::ListProfiles {}
            | Request::SaveProfile { .. }
            | Request::SaveProfileForm { .. }
            | Request::DeleteProfile { .. }
            | Request::ListKeys {}
            | Request::ImportGoProfiles {}
            | Request::CopyProductionProfiles {}
            | Request::ImportGoKnownHosts {}
            | Request::KnownHosts {}
            | Request::ConfirmKnownHosts { .. }
            | Request::Vault {}
            | Request::SetUpVault { .. }
            | Request::UnlockVault { .. }
            | Request::LockVault {}
            | Request::VaultLocking {}
            | Request::SetVaultAutoLock { .. }
            | Request::StoreSecret { .. }
            | Request::ForgetSecret { .. }
            | Request::VaultWays {}
            | Request::HardwareKey {}
            | Request::UnlockVaultWithKey { .. }
            | Request::ProveForVaultKey { .. }
            | Request::ForgetVaultProof {}
            | Request::SetMasterByKey { .. }
            | Request::AddVaultKey { .. }
            | Request::RemoveVaultWay { .. }
            | Request::KeepOnlyVaultWays { .. }
            | Request::ChangeMasterPassword { .. }
            | Request::VaultHealth {}
            | Request::AnswerForNewVaultKey { .. }
            | Request::TakeOverVault { .. }
            | Request::DeleteVault { .. }
            | Request::ConfirmVaultGone {}
            | Request::OpenVaultUnprotected {}
            | Request::StartSealsAnew { .. }
            | Request::MakeRecordKeyAnew { .. }
            | Request::ExportVault { .. }
            | Request::ReadVaultExport { .. }
            | Request::ImportVault { .. }
            | Request::SecretSources {}
            | Request::KeyringEntries {}
            | Request::TestSshProfile { .. }
            | Request::ListHostHooks {}
            | Request::HostHooksFile { .. }
            | Request::PlanHostHooks { .. }
            | Request::ApplyHostHooks { .. }
            | Request::ListChecks {}
            | Request::ListForwards {}
            | Request::AddForward { .. }
            | Request::RemoveForward { .. }
            | Request::ListSshKeys {}
            | Request::MakeVaultSshKey { .. }
            | Request::MakeHardwareSshKey { .. }
            | Request::DeleteSshKey { .. }
            | Request::ListPanes {} => Reach::Other,
        }
    }
}
