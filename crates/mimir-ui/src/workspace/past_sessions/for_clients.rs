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
/// What a client is told where a pane would have to be opened for a
/// session whose line the user was not shown in the question.
const NO_LINE_SHOWN: &str = "The line that would run was not shown to the user: nothing was started.";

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

impl QuestionLine {
    /// Whether it is the line of this session: profile or the word for
    /// this machine, project, id.
    fn names(&self, named: &[String; 3]) -> bool {
        self.profile == named[0] && self.project == named[1] && self.session == named[2]
    }
}

/// What the window knows of the line a resume would run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LineKnown {
    /// The core is still asked.
    Asked,
    /// The line as the core told it to the user's window. The core is
    /// handed it back with the request and sends its own only if it is
    /// exactly this one.
    Line(String),
    /// The core gave no line, and a pane shows the session: it gets the
    /// keyboard, and nothing runs while it does.
    Shown,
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
    /// the line that would run, so that the question can show it; a line
    /// it looked up for the gate a moment ago ([`Self::resume_line_shown`])
    /// is the one. Called before the question is put; with no question
    /// standing the lines of earlier ones are dropped.
    pub(crate) fn look_up_resume_line(
        &mut self,
        tool: &mimir_proto::control::Tool,
        no_question_stands: bool,
        cx: &mut Context<Self>,
    ) {
        let named = match tool {
            mimir_proto::control::Tool::ResumeAgentSession {
                profile,
                project,
                session,
                ..
            } => Some([profile.clone(), project.clone(), session.clone()]),
            _ => None,
        };
        if no_question_stands {
            self.past
                .question_lines
                .retain(|kept| named.as_ref().is_some_and(|named| kept.names(named)));
        }
        let Some(named) = named else {
            return;
        };
        let known = self
            .past
            .question_lines
            .iter()
            .any(|kept| kept.names(&named) && matches!(kept.line, Some(LineKnown::Line(_))));
        if !known {
            self.resume_line_shown(named, None, cx);
        }
    }

    /// `Executor::shows_resume_line`: whether the window can show, in the
    /// question that follows, the exact line a client's resume of this
    /// session (profile or the word for this machine, project, id) would
    /// run. It asks the core as the user, keeps the line for that question
    /// and for nothing else, and says yes only if the core gave one.
    /// Nothing of the line goes to the gate, the client or a log.
    pub(crate) fn resume_line_shown(
        &mut self,
        named: [String; 3],
        answer: Option<oneshot::Sender<bool>>,
        cx: &mut Context<Self>,
    ) {
        self.past.question_lines.retain(|kept| !kept.names(&named));
        if self.past.question_lines.len() >= MAX_QUESTION_LINES {
            self.past.question_lines.remove(0);
        }
        let [profile, project, session] = named.clone();
        let machine = (profile != THIS_MACHINE).then(|| profile.clone());
        self.past.question_lines.push(QuestionLine {
            profile,
            project,
            session,
            line: None,
        });
        // As the user: only this answer carries the line.
        let listed = self.client.send(Request::AgentSessions { profile: machine });
        cx.spawn(async move |this, cx| {
            let listed = match listed.await {
                Response::AgentSessions { sessions, .. } => sessions
                    .into_iter()
                    .find(|listed| listed.project == named[1] && listed.session == named[2]),
                _ => None,
            };
            // The line wherever the core gave one, also for a session a
            // pane shows: the gate asks for it then too, and that pane may
            // be gone by the time the call is carried out.
            let known = match listed {
                Some(listed) => match (listed.resume_line, listed.pane) {
                    (Some(line), _) => LineKnown::Line(line.into_string()),
                    (None, Some(_)) => LineKnown::Shown,
                    (None, None) => LineKnown::Unknown,
                },
                None => LineKnown::Unknown,
            };
            let found = matches!(known, LineKnown::Line(_));
            let kept = this.update(cx, |this, cx| {
                let kept = this
                    .past
                    .question_lines
                    .iter_mut()
                    .find(|kept| kept.names(&named));
                let Some(kept) = kept else {
                    return false;
                };
                kept.line = Some(known);
                cx.notify();
                true
            });
            if let Some(answer) = answer {
                // Yes only for a line that is kept and will be shown.
                let _ = answer.send(found && kept.unwrap_or(false));
            }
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

    /// Whether a question cannot be answered with a yes: it is about a
    /// client's resume, and the line that would run does not stand in it
    /// (the core is still asked, or named none). Nobody says yes to a line
    /// they could not read (finding R3-M1 of the review of 25 December
    /// 2026).
    pub(crate) fn resume_line_unread(&self, tool: &mimir_proto::control::Tool) -> bool {
        match tool {
            mimir_proto::control::Tool::ResumeAgentSession {
                profile,
                project,
                session,
                ..
            } => matches!(
                self.resume_line_for_question(profile, project, session),
                LineKnown::Asked | LineKnown::Unknown
            ),
            _ => false,
        }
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
                    // Why is the window's to know, not a client's.
                    marks_why: _,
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
        // The line that stood in the question the user answered, and no
        // other: without one no pane is opened for this call.
        let shown = match self.resume_line_for_question(&profile, &wanted.project, &wanted.session)
        {
            LineKnown::Line(line) => Some(line),
            _ => None,
        };
        let wanted = Wanted {
            line: shown,
            ..wanted
        };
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
                    // Nothing shows it (any more), and the user read no
                    // line for this call: nothing is opened.
                    None if wanted.line.is_none() => {
                        Err(refusal(RefusalCode::Invalid, NO_LINE_SHOWN))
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
