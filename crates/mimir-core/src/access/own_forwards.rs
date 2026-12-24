//! Which port forwards a client opened itself, for `remove_forward`
//! (`docs/SPEC.md`, "Weiterleitungen beenden"; finding L3 of the audit of
//! the control interface, 24 December 2026).
//!
//! `remove_forward` is a tool of level 2 and asked nobody: a client ended
//! any forward of a profile that is no server, also one the user made, and
//! a local process could then listen on the freed port in its place. Now a
//! client ends unasked only what it opened itself, over the connection it
//! opened it on; everything else is the user's, and the user is asked.
//!
//! "Itself" is the connection, not the name: any process of the user can
//! take any name. And the gate's word is not enough: a forward ends with
//! its SSH connection, and the user may have opened one on the same port
//! since. So the window is asked as well whether the forward that stands
//! there now is the one a client opened ([`Executor::forward_of_a_client`]);
//! a window that cannot tell says no, and the user is asked.

use std::collections::BTreeMap;

use tokio::time::timeout;

use super::{Gate, Record};
use mimir_proto::control::Tool;

/// The forwards clients opened, by profile and port on this machine: the
/// connection each was opened over.
#[derive(Debug, Default)]
pub(super) struct OwnForwards(BTreeMap<(String, u16), u64>);

impl OwnForwards {
    /// A call over this connection opened the forward. A call that came
    /// over no connection (Mimir itself, a test) owns nothing.
    fn opened(&mut self, connection: u64, profile: &str, local_port: u16) {
        let key = (profile.to_owned(), local_port);
        if connection == 0 {
            self.0.remove(&key);
        } else {
            self.0.insert(key, connection);
        }
    }

    /// The forward was ended, by whomever.
    fn ended(&mut self, profile: &str, local_port: u16) {
        self.0.remove(&(profile.to_owned(), local_port));
    }

    fn is_of(&self, connection: u64, profile: &str, local_port: u16) -> bool {
        connection != 0 && self.0.get(&(profile.to_owned(), local_port)) == Some(&connection)
    }

    /// The connection has ended: what it opened is nobody's to end unasked.
    pub(super) fn left(&mut self, connection: u64) {
        self.0.retain(|_, opener| *opener != connection);
    }
}

impl Gate {
    /// Whether the user is asked before this call ends a forward: always,
    /// unless the client opened that forward itself over this connection
    /// and the window says that it is still that one. `false` for every
    /// other tool.
    pub(super) async fn ends_a_forward_of_the_users(&self, record: &Record, tool: &Tool) -> bool {
        let Tool::RemoveForward {
            profile,
            local_port,
        } = tool
        else {
            return false;
        };
        let (own, patience) = {
            let state = self.state();
            (
                state
                    .own_forwards
                    .is_of(record.connection, profile, *local_port),
                state.remotes_patience,
            )
        };
        if !own {
            return true;
        }
        let still_the_clients = timeout(
            patience,
            self.executor
                .forward_of_a_client(profile.clone(), *local_port),
        )
        .await
        .unwrap_or(false);
        !still_the_clients
    }

    /// Takes note of a forward a call opened or ended, once the window has
    /// carried it out.
    pub(super) fn note_forward(&self, record: &Record, tool: &Tool) {
        match tool {
            Tool::AddForward {
                profile,
                local_port,
                ..
            } => self
                .state()
                .own_forwards
                .opened(record.connection, profile, *local_port),
            Tool::RemoveForward {
                profile,
                local_port,
            } => self.state().own_forwards.ended(profile, *local_port),
            _ => {}
        }
    }
}
