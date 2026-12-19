//! The window as the gate of the control interface sees it.
//!
//! The gate in the core has decided before anything arrives here: access
//! is on, the level is on, the pane is not isolated, the user has confirmed
//! what needs confirming, and the call is in the audit log. The window
//! carries out and never widens: a pane that is isolated or not there is
//! refused here once more, by the same words, whatever let the call
//! through.

use mimir_core::access::{Carried, Refusal};
use mimir_proto::control::{PaneInfo, ReadWhat, RefusalCode, Side, Tool};
use mimir_proto::{PaneId, ReadScope, Request, Response};
use rust_i18n::t;
use tokio::sync::oneshot;

use gpui::{Context, Window};

use super::Workspace;
use crate::split::Edge;

/// Where the answer to a tool goes.
pub type Answer = oneshot::Sender<Result<Carried, Refusal>>;

/// What the gate asks of the window.
pub enum Ask {
    /// Every pane there is, isolated ones included: the gate leaves those
    /// out and counts them.
    Panes(oneshot::Sender<Vec<PaneInfo>>),
    /// Carry out a tool that passed every check of the gate.
    CarryOut(Tool, Answer),
}

/// The one answer for a pane a client may not reach, whether it is
/// isolated or does not exist. The gate says the same.
const UNKNOWN_PANE: &str = "There is no such pane.";

fn refusal(code: RefusalCode, message: &str) -> Refusal {
    Refusal {
        code,
        message: message.to_owned(),
    }
}

/// Whether a program would take some of this text as key presses.
fn has_keys(text: &str) -> bool {
    text.chars()
        .any(|character| character != '\t' && character.is_control())
}

impl Workspace {
    /// Answers the gate.
    pub fn handle_ask(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        match ask {
            Ask::Panes(reply) => {
                let _ = reply.send(self.pane_infos());
            }
            Ask::CarryOut(tool, reply) => self.carry_out(tool, reply, window, cx),
        }
    }

    /// The panes in the order of the sidebar, each with what a client may
    /// know of it. Title and host come from programs and profiles: data.
    fn pane_infos(&self) -> Vec<PaneInfo> {
        self.panes_by_host()
            .into_iter()
            .flat_map(|(host, panes)| panes.into_iter().map(move |pane| (host.clone(), pane)))
            .map(|(host, pane)| PaneInfo {
                pane: pane.0,
                title: self.pane_label(pane).unwrap_or_default(),
                host,
                active: self.active == Some(pane),
                minimized: self.is_minimized(pane),
                zoomed: self.zoomed == Some(pane),
            })
            .collect()
    }

    fn carry_out(
        &mut self,
        tool: Tool,
        reply: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The pane a tool touches has to be there and must not be
        // isolated: checked here too, with the answer the gate gives.
        if let Some(pane) = tool.pane().map(PaneId) {
            if !self.panes.contains_key(&pane) || self.isolated.contains(&pane) {
                let _ = reply.send(Err(refusal(RefusalCode::UnknownPane, UNKNOWN_PANE)));
                return;
            }
        }
        match tool {
            Tool::ListPanes {} => {
                let _ = reply.send(Err(refusal(
                    RefusalCode::Invalid,
                    "The list of panes is not for the window to carry out.",
                )));
            }
            Tool::FocusPane { pane } => {
                let pane = PaneId(pane);
                if self.is_minimized(pane) {
                    self.restore(pane, window, cx);
                } else {
                    self.activate(pane, window, cx);
                }
                let _ = reply.send(Ok(Carried::Done));
            }
            Tool::MinimizePane { pane } => {
                let pane = PaneId(pane);
                if !self.is_minimized(pane) {
                    self.minimize(pane, window, cx);
                }
                let _ = reply.send(Ok(Carried::Done));
            }
            Tool::RestorePane { pane } => {
                let pane = PaneId(pane);
                if self.is_minimized(pane) {
                    self.restore(pane, window, cx);
                }
                let _ = reply.send(Ok(Carried::Done));
            }
            Tool::ZoomPane { pane } => {
                let pane = PaneId(pane);
                if self.is_minimized(pane) {
                    self.restore(pane, window, cx);
                }
                self.toggle_zoom(pane, window, cx);
                let _ = reply.send(Ok(Carried::Done));
            }
            Tool::OpenPane { beside, side } => {
                let edge = match side {
                    Some(Side::Below) => Edge::Bottom,
                    Some(Side::Right) | None => Edge::Right,
                };
                let placement = beside.map(PaneId).or(self.active).map(|pane| (pane, edge));
                self.open_pane_for(placement, Some(reply), window, cx);
            }
            Tool::ClosePane { pane } => {
                self.notice = Some(t!("notice.ai_closed", pane = pane).into_owned());
                self.send_for(Request::ClosePane { pane: PaneId(pane) }, reply, window, cx);
            }
            Tool::ReadPane { pane, what } => self.read_for(pane, what, reply, window, cx),
            Tool::WriteText { pane, text } => {
                // The user sees that a client wrote, and where: never what.
                self.notice = Some(t!("notice.ai_wrote", pane = pane).into_owned());
                let pane = PaneId(pane);
                let request = if has_keys(&text) {
                    // The gate has asked the user for this one: it goes in
                    // as the keys it is.
                    Request::Input {
                        pane,
                        bytes: text.into_bytes(),
                    }
                } else {
                    // Text, as if pasted: the program can tell it from
                    // typed keys where it knows how.
                    Request::Paste {
                        pane,
                        text,
                        confirmed: true,
                    }
                };
                self.send_for(request, reply, window, cx);
            }
            Tool::SendEnter { pane } => {
                self.notice = Some(t!("notice.ai_entered", pane = pane).into_owned());
                let request = Request::Input {
                    pane: PaneId(pane),
                    bytes: b"\r".to_vec(),
                };
                self.send_for(request, reply, window, cx);
            }
        }
        cx.notify();
    }

    /// Sends a request to the core and answers the gate with what became
    /// of it.
    fn send_for(
        &mut self,
        request: Request,
        reply: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let response = self.client.send(request);
        cx.spawn_in(window, async move |_, _| {
            let answer = match response.await {
                Response::Done => Ok(Carried::Done),
                Response::Error { .. } => Err(refusal(
                    RefusalCode::Busy,
                    "The pane did not take it: its program has ended or does not read.",
                )),
                _ => Err(refusal(
                    RefusalCode::Busy,
                    "The core did not answer as expected.",
                )),
            };
            let _ = reply.send(answer);
        })
        .detach();
    }

    fn read_for(
        &mut self,
        pane: u64,
        what: ReadWhat,
        reply: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scope = match what {
            ReadWhat::Screen => ReadScope::Screen,
            ReadWhat::Scrollback => ReadScope::All,
            ReadWhat::LastOutput => {
                // What the last command wrote is known to the view of the
                // pane, which follows the marks of the shell.
                let output = self
                    .panes
                    .get(&PaneId(pane))
                    .and_then(|held| held.view.read(cx).terminal().last_command_output());
                let _ = reply.send(match output {
                    Some(output) => Ok(Carried::Content {
                        pane,
                        text: output.text,
                        complete: output.complete,
                    }),
                    None => Err(refusal(
                        RefusalCode::Busy,
                        "No command has finished in this pane that could be read.",
                    )),
                });
                return;
            }
        };
        let response = self.client.send(Request::ReadPane {
            pane: PaneId(pane),
            scope,
        });
        cx.spawn_in(window, async move |_, _| {
            let answer = match response.await {
                Response::PaneContent { text, .. } => Ok(Carried::Content {
                    pane,
                    text,
                    complete: true,
                }),
                _ => Err(refusal(RefusalCode::Busy, "The pane could not be read.")),
            };
            let _ = reply.send(answer);
        })
        .detach();
    }
}
