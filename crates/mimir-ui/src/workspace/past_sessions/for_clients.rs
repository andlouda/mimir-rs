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

/// The most lines kept for questions that stand: the oldest goes first.
const MAX_QUESTION_LINES: usize = 8;

/// The line a client's resume would run, as the core told the user's own
/// window: looked up when the question about that resume comes in, shown
/// in that question and nowhere else. Nothing of it goes to the client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) struct QuestionLine {
    profile: String,
    project: String,
    session: String,
    /// `None` while the core is asked.
    line: Option<LineKnown>,
}

/// What the window knows of the line a resume would run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LineKnown {
    /// The core is still asked.
    Asked,
    /// The line, exactly as the core will type and send it.
    Line(String),
    /// The core named none: it reads the directory only when the session
    /// is resumed, or does not list the session for the user.
    Unknown,
}

fn refusal(code: RefusalCode, words: &str) -> Refusal {
    Refusal {
        code,
        message: words.to_owned(),
    }
}

impl Workspace {
    /// A question about a call comes in. For `Tool::ResumeAgentSession`
    /// the window asks the core, as the user and for the user's eyes, for
    /// the line that would run, so that the question can show it. Called
    /// before the question is put; with no question standing the lines of
    /// earlier ones are dropped.
    pub(crate) fn look_up_resume_line(
        &mut self,
        tool: &mimir_proto::control::Tool,
        no_question_stands: bool,
        cx: &mut Context<Self>,
    ) {
        if no_question_stands {
            self.past.question_lines.clear();
        }
        let mimir_proto::control::Tool::ResumeAgentSession {
            profile,
            project,
            session,
            ..
        } = tool
        else {
            return;
        };
        let (profile, project, session) = (profile.clone(), project.clone(), session.clone());
        let names = |kept: &QuestionLine| {
            kept.profile == profile && kept.project == project && kept.session == session
        };
        self.past.question_lines.retain(|kept| !names(kept));
        if self.past.question_lines.len() >= MAX_QUESTION_LINES {
            self.past.question_lines.remove(0);
        }
        self.past.question_lines.push(QuestionLine {
            profile: profile.clone(),
            project: project.clone(),
            session: session.clone(),
            line: None,
        });
        let machine = (profile != THIS_MACHINE).then(|| profile.clone());
        // As the user: only this answer carries the line.
        let listed = self.client.send(Request::AgentSessions { profile: machine });
        cx.spawn(async move |this, cx| {
            let line = match listed.await {
                Response::AgentSessions { sessions, .. } => sessions
                    .into_iter()
                    .find(|listed| listed.project == project && listed.session == session)
                    .and_then(|listed| listed.resume_line)
                    .map(|line| line.into_string()),
                _ => None,
            };
            let _ = this.update(cx, |this, cx| {
                let kept = this.past.question_lines.iter_mut().find(|kept| {
                    kept.profile == profile && kept.project == project && kept.session == session
                });
                if let Some(kept) = kept {
                    kept.line = Some(line.map_or(LineKnown::Unknown, LineKnown::Line));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// What the window knows of the line the resume a question is about
    /// would run.
    pub(crate) fn resume_line_for_question(
        &self,
        profile: &str,
        project: &str,
        session: &str,
    ) -> LineKnown {
        self.past
            .question_lines
            .iter()
            .find(|kept| {
                kept.profile == profile && kept.project == project && kept.session == session
            })
            .map_or(LineKnown::Unknown, |kept| {
                kept.line.clone().unwrap_or(LineKnown::Asked)
            })
    }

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
                    marks_unknown,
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
                    // Why the list is empty where the core could not tell
                    // which sessions ran isolated.
                    marks_unknown,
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
