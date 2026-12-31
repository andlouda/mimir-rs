//! What the window reads out for an AI client: the content of a pane, the
//! agent in it and its record (`read_pane`, `read_agent`, `read_record`).
//! Moved out of `workspace/access.rs` as it stood; the rules for what a
//! client is told are in the description of that module.

use gpui::{Context, Window};
use mimir_core::access::{Carried, Refusal};
use mimir_core::reading;
use mimir_proto::control::{ReadWhat, RefusalCode};
use mimir_proto::{ErrorCode, PaneId, ReadScope, Request, Response};

use super::access::{agent_info, refusal, Answer, UNKNOWN_PANE};
use super::Workspace;

impl Workspace {
    /// `Tool::ReadPane`. `bounds`: the last so many lines, and the marker
    /// to read after; the gate has checked both.
    pub(super) fn read_for(
        &mut self,
        pane: u64,
        what: ReadWhat,
        bounds: (Option<u32>, Option<u64>),
        reply: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (lines, since) = bounds;
        let scope = match what {
            ReadWhat::Screen => ReadScope::Screen,
            ReadWhat::Scrollback => ReadScope::All,
            ReadWhat::LastOutput => {
                // What the last command wrote is known to the view of the
                // pane, which follows the marks of the shell. It has no
                // lasting row numbers, so no marker; private keys are
                // hidden on all of it before the last lines are taken.
                let output = self.panes.get(&PaneId(pane)).and_then(|held| {
                    held.view
                        .read(cx)
                        .terminal()
                        .last_command_output_for_clients()
                });
                let _ = reply.send(match output {
                    Some(output) => {
                        let (text, whole) = reading::last_lines(&output.text, lines);
                        Ok(Carried::Content {
                            pane,
                            text,
                            complete: output.complete && whole,
                            marker: None,
                            blanked: u32::try_from(output.blanked).unwrap_or(u32::MAX),
                        })
                    }
                    None => Err(refusal(
                        RefusalCode::Busy,
                        "No output of a command is known here: none was sent off in this pane since \
                         Mimir shows it, it has written nothing yet, or a full-screen program is \
                         shown. Read screen instead.",
                    )),
                });
                return;
            }
        };
        let response = self.client.send(Request::ReadPane {
            pane: PaneId(pane),
            scope,
            lines,
            since,
        });
        cx.spawn_in(window, async move |_, _| {
            let answer = match response.await {
                Response::PaneContent {
                    text,
                    complete,
                    marker,
                    blanked,
                    ..
                } => Ok(Carried::Content {
                    pane,
                    text,
                    complete,
                    marker,
                    blanked,
                }),
                _ => Err(refusal(RefusalCode::Busy, "The pane could not be read.")),
            };
            let _ = reply.send(answer);
        })
        .detach();
    }

    /// `Tool::ReadAgent`: asks the core which agent runs in the pane and
    /// answers the gate with what a client may know of it.
    pub(super) fn agent_for(
        &mut self,
        pane: u64,
        reply: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The one question the core has for this. Its answer holds the
        // session of the agent as well, for the agent panel; none of that
        // is passed on (`agent_info`).
        let response = self.client.send(Request::Agent {
            pane: PaneId(pane),
            known: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, _| {
                let _ = reply.send(this.told_of_agent(pane, response));
            });
        })
        .detach();
    }

    /// `Tool::ReadRecord`: asks the core for what a client may read of the
    /// record of the agents of the pane (nothing of a time it was
    /// isolated, nor before it) and answers the gate with it.
    pub(super) fn record_for(
        &mut self,
        pane: u64,
        limit: Option<u32>,
        reply: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = PaneId(pane);
        if !self.panes.contains_key(&id) || self.isolated.contains(&id) {
            let _ = reply.send(Err(refusal(RefusalCode::UnknownPane, UNKNOWN_PANE)));
            return;
        }
        let response = self.client.send(Request::ReadRecord {
            scope: mimir_proto::RecordScope::Pane { pane: id },
            most: limit.unwrap_or(mimir_proto::control::DEFAULT_RECORD_ENTRIES),
            for_client: true,
        });
        let locks = self.vault_locks;
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, _| {
                // The user may have isolated or closed the pane while it
                // was read: then what was read stays here.
                let answer = if !this.panes.contains_key(&id) || this.isolated.contains(&id) {
                    Err(refusal(RefusalCode::UnknownPane, UNKNOWN_PANE))
                } else if this.vault_locked_since(locks) {
                    // The vault was locked while it was read: what was
                    // opened with it before the lock goes to nobody after
                    // it (finding M9 of the third review).
                    Err(refusal(
                        RefusalCode::Locked,
                        "The record is sealed with the vault, and the vault is locked.",
                    ))
                } else {
                    match response {
                        Response::Record {
                            entries, complete, ..
                        } => Ok(Carried::Record {
                            pane,
                            entries: entries
                                .into_iter()
                                .map(mimir_proto::control::RecordInfo::from)
                                .collect(),
                            complete,
                        }),
                        // Sealed with the vault, and the vault is locked:
                        // said as such, never as an empty record. The gate
                        // gives the client its one fixed sentence for it.
                        Response::Error {
                            code: ErrorCode::Locked,
                            ..
                        } => Err(refusal(
                            RefusalCode::Locked,
                            "The record is sealed with the vault, and the vault is locked.",
                        )),
                        _ => Err(refusal(
                            RefusalCode::Busy,
                            "The core could not read the record of the pane.",
                        )),
                    }
                };
                let _ = reply.send(answer);
            });
        })
        .detach();
    }

    /// What the gate is answered about the agent of a pane, from what the
    /// core said.
    pub(super) fn told_of_agent(&self, pane: u64, response: Response) -> Result<Carried, Refusal> {
        // A host may have been asked, and that takes a while: the user may
        // have isolated or closed the pane since. Then what was learned
        // stays here, and the answer is the one for a pane that is not
        // there.
        let id = PaneId(pane);
        if !self.panes.contains_key(&id) || self.isolated.contains(&id) {
            return Err(refusal(RefusalCode::UnknownPane, UNKNOWN_PANE));
        }
        match response {
            Response::Agent { agent } => Ok(Carried::Agent {
                pane,
                known: true,
                agent: agent.map(agent_info),
            }),
            // The core cannot tell what runs in this pane. That is an
            // answer, not a failure: the client hears that nothing is
            // known.
            Response::Error {
                code: ErrorCode::Unavailable,
                ..
            } => Ok(Carried::Agent {
                pane,
                known: false,
                agent: None,
            }),
            // The core has closed the pane already.
            Response::Error {
                code: ErrorCode::UnknownPane,
                ..
            } => Err(refusal(RefusalCode::UnknownPane, UNKNOWN_PANE)),
            _ => Err(refusal(
                RefusalCode::Busy,
                "The core did not say what runs in the pane.",
            )),
        }
    }
}
