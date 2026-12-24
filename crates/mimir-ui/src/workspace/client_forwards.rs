//! Which port forwards an AI client opened, as the window saw it
//! (`docs/SPEC.md`, "Weiterleitungen beenden"; finding L3 of the audit of
//! the control interface, 24 December 2026).
//!
//! The gate lets a client end unasked only a forward it opened itself, and
//! asks the window whether the forward that stands on that port now is
//! still that one (`Ask::ForwardOfAClient`). A forward ends with its SSH
//! connection, and the user may open one on the same port afterwards:
//! that one is the user's. So the mark of a forward goes whenever the user
//! opens or ends one on its port, whenever a client's call ended it, and
//! whenever the core lists the forwards and it is not among them. A mark
//! that went too early only means a question; one that stayed too long
//! would let a client end the user's forward.

use mimir_proto::PortForward;

use super::Workspace;

impl Workspace {
    /// The core opened this forward for a client's `add_forward`.
    pub(super) fn client_forward_opened(&mut self, profile: &str, local_port: u16) {
        self.client_forwards
            .insert((profile.to_owned(), local_port));
    }

    /// Whatever stands on this port of the profile from now on is the
    /// user's: the user opens or ends a forward there, or a client's call
    /// ended the one it had opened.
    pub(super) fn forward_is_the_users(&mut self, profile: &str, local_port: u16) {
        self.client_forwards
            .remove(&(profile.to_owned(), local_port));
    }

    /// The core listed the forwards that stand: one that is not among them
    /// has ended, and what comes after it on its port is not a client's.
    pub(super) fn forwards_stand(&mut self, forwards: &[PortForward]) {
        self.client_forwards.retain(|(profile, local_port)| {
            forwards
                .iter()
                .any(|forward| forward.profile == *profile && forward.local_port == *local_port)
        });
    }

    /// `Ask::ForwardOfAClient`: whether the forward on this port of the
    /// profile is one a client opened and nobody has ended or replaced.
    pub(super) fn is_forward_of_a_client(&self, profile: &str, local_port: u16) -> bool {
        self.client_forwards
            .contains(&(profile.to_owned(), local_port))
    }
}
