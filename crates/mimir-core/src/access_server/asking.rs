//! A client that waits hears why (`docs/SPEC.md`, "Automodus eines Panes",
//! "Ein Aufruf, der fragt, sagt das sofort").
//!
//! The answer to a call stays the one answer, and it comes with the user's.
//! A client that called with `ClientMessage::CallWithNotice` gets one line
//! more before it, at the moment the gate puts the call to the user:
//! `ServerMessage::Asking`. It changes nothing about the call: the question
//! stands as long as it would, and a client that goes takes it along.

use mimir_proto::control::{ServerMessage, Tool};
use tokio::sync::oneshot;

use super::{gone, send, Listed, Shared, Stream};

/// The answer to one call. `None`: the client has gone, and with it the
/// call.
pub(super) async fn answered(
    stream: &mut Stream,
    shared: &Shared,
    listed: &Listed<'_>,
    id: u64,
    tool: Tool,
    wants_notice: bool,
) -> Option<ServerMessage> {
    let pane = tool.pane();
    let (told, mut asked) = oneshot::channel();
    let mut call = if wants_notice {
        shared
            .service
            .call_telling(listed.connection, &listed.client, id, tool, told)
    } else {
        drop(told);
        shared
            .service
            .call_from(listed.connection, &listed.client, id, tool)
    };
    let mut waits_for_word = wants_notice;
    loop {
        tokio::select! {
            biased;
            answer = &mut call => return Some(answer),
            word = &mut asked, if waits_for_word => {
                waits_for_word = false;
                if word.is_ok() && !send(stream, &ServerMessage::Asking { id, pane }).await {
                    return None;
                }
            }
            // Returning drops the future of the call.
            () = gone(stream.get_ref()) => return None,
        }
    }
}
