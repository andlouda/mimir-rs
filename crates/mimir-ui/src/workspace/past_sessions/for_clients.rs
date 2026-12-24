//! The two tools for earlier sessions, carried out by the window:
//! `list_agent_sessions` and `resume_agent_session` (docs/SPEC.md,
//! "Werkzeuge für frühere Sitzungen"). Every request goes to the core as a
//! client's, so that nothing out of a session file is in an answer; the
//! gate has asked the user and leaves out what a client may not know.

use gpui::{Context, Window};
use mimir_core::access::{Carried, Refusal};
use mimir_proto::control::{AgentSessionInfo, RefusalCode, THIS_MACHINE};
use mimir_proto::{PaneId, Request, Response};
use rust_i18n::t;
use tokio::sync::oneshot;

use super::super::{access, Workspace};
use super::{NewPane, Wanted};
use crate::split::Edge;

/// What a client is told for a session that is not there, is not one it
/// may know of, or is on no machine the window knows.
const NO_SUCH_SESSION: &str = "There is no such session.";

fn refusal(code: RefusalCode, words: &str) -> Refusal {
    Refusal {
        code,
        message: words.to_owned(),
    }
}

impl Workspace {
    /// The machine a tool names: `None` for this machine, the id of a
    /// profile the window has, or a refusal.
    fn machine_for_client(&self, profile: String) -> Result<Option<String>, Refusal> {
        if profile == THIS_MACHINE {
            return Ok(None);
        }
        if self.profiles.iter().any(|known| known.id == profile) {
            Ok(Some(profile))
        } else {
            Err(refusal(
                RefusalCode::Invalid,
                "There is no profile with this id.",
            ))
        }
    }

    /// `Tool::ListAgentSessions`: asks the core as a client, so that
    /// nothing out of a session file is in the answer, and tells what the
    /// listing says. Every pane that shows a session is named: the gate
    /// leaves out what a client may not know.
    pub(crate) fn agent_sessions_for_client(
        &mut self,
        profile: String,
        asked: access::Answer,
        cx: &mut Context<Self>,
    ) {
        let profile = match self.machine_for_client(profile) {
            Ok(profile) => profile,
            Err(refused) => {
                let _ = asked.send(Err(refused));
                return;
            }
        };
        let response = self
            .client
            .send_for_client(Request::AgentSessions { profile });
        cx.spawn(async move |_, _| {
            let answer = match response.await {
                Response::AgentSessions {
                    connected,
                    readable,
                    sessions,
                    more,
                } => Ok(Carried::AgentSessions {
                    connected,
                    readable,
                    // The fields of the listing, one by one: what the core
                    // read out of a file has no place to go.
                    sessions: sessions
                        .into_iter()
                        .map(|session| AgentSessionInfo {
                            project: session.project,
                            session: session.session,
                            modified_ms: session.modified_ms,
                            pane: session.pane.map(|pane| pane.0),
                        })
                        .collect(),
                    more,
                }),
                // The words of the core may name a path: fixed words.
                _ => Err(refusal(
                    RefusalCode::Busy,
                    "The sessions could not be listed.",
                )),
            };
            let _ = asked.send(answer);
        })
        .detach();
    }

    /// `Tool::ResumeAgentSession`: what "Resume" on the page does, for a
    /// client. The session has to be one the core lists for a client. One
    /// that a pane shows gets the keyboard; else a pane opens the way a
    /// client's pane opens (`pane` is where its answer goes: the first end
    /// is handed to whoever opens it, the second hears which pane it
    /// became), the core is asked to type as for a client, and the client
    /// is answered when that has ended.
    pub(crate) fn resume_for_client(
        &mut self,
        profile: String,
        wanted: Wanted,
        pane: (access::Answer, NewPane),
        reply: access::Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (opened, answered) = pane;
        let profile = match self.machine_for_client(profile) {
            Ok(profile) => profile,
            Err(refused) => {
                let _ = reply.send(Err(refused));
                return;
            }
        };
        let listed = self.client.send_for_client(Request::AgentSessions {
            profile: profile.clone(),
        });
        cx.spawn_in(window, async move |this, cx| {
            let shown_in = match listed.await {
                Response::AgentSessions { sessions, .. } => sessions
                    .into_iter()
                    .find(|listed| {
                        listed.project == wanted.project && listed.session == wanted.session
                    })
                    .map(|listed| listed.pane),
                _ => None,
            };
            // Not among the sessions the core lists: not there.
            let Some(shown_in) = shown_in else {
                let _ = reply.send(Err(refusal(RefusalCode::Invalid, NO_SUCH_SESSION)));
                return;
            };
            let begun = this.update_in(cx, |this, window, cx| {
                match shown_in.filter(|pane| this.panes.contains_key(pane)) {
                    // The session of an isolated pane is none for a client.
                    Some(pane) if this.isolated.contains(&pane) => {
                        Err(refusal(RefusalCode::Invalid, NO_SUCH_SESSION))
                    }
                    Some(pane) => {
                        this.show_pane_of_session(pane, window, cx);
                        Ok(Some(pane))
                    }
                    None => {
                        match profile {
                            None => {
                                let placement = this
                                    .beside_for_client()
                                    .or(this.active)
                                    .map(|pane| (pane, Edge::Right));
                                this.open_pane_for(placement, Some(opened), window, cx);
                            }
                            Some(id) => this.connect_for(id, Some(opened), window, cx),
                        }
                        Ok(None)
                    }
                }
            });
            match begun {
                Ok(Ok(Some(pane))) => {
                    let _ = reply.send(Ok(Carried::Resumed {
                        pane: pane.0,
                        typed: false,
                        was_open: true,
                    }));
                    return;
                }
                Ok(Ok(None)) => {}
                Ok(Err(refused)) => {
                    let _ = reply.send(Err(refused));
                    return;
                }
                Err(_) => {
                    let _ = reply.send(Err(refusal(
                        RefusalCode::Busy,
                        "The window is gone.",
                    )));
                    return;
                }
            }
            // The pane, or why there is none.
            let pane = match answered.await {
                Ok(Ok(Carried::Opened { pane })) => PaneId(pane),
                Ok(Err(refused)) => {
                    let _ = reply.send(Err(refused));
                    return;
                }
                _ => {
                    let _ = reply.send(Err(refusal(
                        RefusalCode::Busy,
                        "The pane was not opened.",
                    )));
                    return;
                }
            };
            let (done, typed) = oneshot::channel();
            let started = this.update(cx, |this, cx| {
                this.type_resume(pane, wanted, true, Some(done), cx);
            });
            let typed = started.is_ok() && typed.await.unwrap_or(false);
            let _ = this.update(cx, |this, cx| {
                // The user sees that a client did this, and in which pane.
                if typed && !this.isolated.contains(&pane) {
                    this.note = Some(t!("notice.ai_resumed", pane = pane.0).into_owned());
                    cx.notify();
                }
            });
            let _ = reply.send(Ok(Carried::Resumed {
                pane: pane.0,
                typed,
                was_open: false,
            }));
        })
        .detach();
    }
}
