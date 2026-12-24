//! Whether the shell of a pane on a host runs with the profile's own
//! settings or as a clean shell (`docs/SPEC.md`, "Eigene
//! Shell-Einstellungen am Pane").
//!
//! What counts is how the shell started, not what the profile says now: the
//! window takes the start of the profile once the pane has a new session or
//! a shell without one, and keeps it for the life of the pane. A pane that
//! took up a session that was there has no tag: the session keeps its
//! shell, and Mimir does not know how that one started.
//!
//! The tag stands in the header alone, after those of the server, the
//! agent, tmux and the host: it gives way before them, and before the name
//! with "(isolated)". No tool of the control interface is told it.

use mimir_proto::ssh::SshShell;
use mimir_proto::PaneId;
use rust_i18n::t;

use super::Workspace;
use crate::tags;

impl Workspace {
    /// The shell of the pane started anew in this run: what its profile
    /// says of the start is taken now, or as soon as the window knows the
    /// profile of the pane.
    pub(super) fn shell_started(&mut self, pane: PaneId) {
        self.fresh_shells.insert(pane);
        self.note_shell_start(pane);
    }

    /// Takes how the shell of a pane started from its profile, once: only
    /// for a pane whose shell started anew and whose profile is known.
    pub(super) fn note_shell_start(&mut self, pane: PaneId) {
        if !self.fresh_shells.contains(&pane) || self.shell_starts.contains_key(&pane) {
            return;
        }
        let Some(id) = self.pane_profiles.get(&pane) else {
            return;
        };
        let Some(profile) = self.profiles.iter().find(|profile| profile.id == *id) else {
            return;
        };
        self.shell_starts.insert(pane, profile.shell);
        // The shell of a pane that begins isolated is started without a
        // history file. Where it reads the settings of the host, one of them
        // may name a file again, and Mimir cannot promise it (finding R27 of
        // the seventh review). Said once for a profile, and never over
        // something the window says already.
        let isolated = profile.is_server() || self.isolated.contains(&pane);
        if isolated
            && profile.shell == SshShell::Host
            && self.note.is_none()
            && !self.history_told.contains(id)
        {
            self.history_told.insert(id.clone());
            self.note = Some(t!("notice.history_not_promised", pane = pane.0).into_owned());
        }
    }

    /// Takes the start of every shell that started anew and has none yet.
    pub(super) fn note_shell_starts(&mut self) {
        let fresh: Vec<PaneId> = self.fresh_shells.iter().copied().collect();
        for pane in fresh {
            self.note_shell_start(pane);
        }
    }

    /// Forgets the start of the shell of a pane that is gone.
    pub(super) fn forget_shell_start(&mut self, pane: PaneId) {
        self.fresh_shells.remove(&pane);
        self.shell_starts.remove(&pane);
    }

    /// The tag of the header that says how the shell of the pane started,
    /// if it started with the profile's own settings or as a clean shell.
    pub(super) fn shell_start_tag(&self, pane: PaneId) -> Option<tags::Tag> {
        self.shell_starts
            .get(&pane)
            .copied()
            .and_then(tags::shell_tag)
    }
}
