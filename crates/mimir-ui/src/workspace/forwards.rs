//! Port forwards of SSH profiles in the window: what the tools of the
//! control interface have it do (`list_forwards`, `add_forward`,
//! `remove_forward`) and what the page "SSH" asks for. Moved out of
//! `workspace.rs` as it stood; which forwards a client opened is
//! `client_forwards`.

use gpui::{Context, Window};
use mimir_core::access::{Carried, Refusal, SERVER_PROFILE};
use mimir_proto::control::RefusalCode;
use mimir_proto::{Request, Response};
use rust_i18n::t;

use super::{access, forward_refusal, no_such, Workspace};

impl Workspace {
    /// `Tool::ListForwards`: the forwards the core lists, as they are.
    pub(crate) fn forwards_for_client(
        &mut self,
        asked: access::Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let response = self.client.send(Request::ListForwards {});
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, _| {
                let answer = match response {
                    // Nothing of a server reaches a client, its forwards
                    // neither, nor those of a profile that is gone (the
                    // gate leaves them out as well).
                    Response::Forwards { forwards } => {
                        this.forwards_stand(&forwards);
                        Ok(Carried::Forwards(
                            forwards
                                .into_iter()
                                .filter(|forward| !this.is_server_or_gone(&forward.profile))
                                .collect(),
                        ))
                    }
                    _ => Err(Refusal {
                        code: RefusalCode::Busy,
                        message: "The core did not say which ports are forwarded.".to_owned(),
                    }),
                };
                let _ = asked.send(answer);
            });
        })
        .detach();
    }

    /// `Tool::AddForward`, with the user's yes: the core opens the forward
    /// over the connection that stands, and the user sees that a client
    /// did this, where it listens and where it leads.
    pub(crate) fn add_forward_for_client(
        &mut self,
        forward: mimir_proto::PortForward,
        asked: access::Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .profiles
            .iter()
            .any(|known| known.id == forward.profile)
        {
            let _ = asked.send(Err(no_such("There is no profile with this id.")));
            return;
        }
        // The gate refused already; this is the second layer.
        if self.is_server_profile(&forward.profile) {
            let _ = asked.send(Err(Refusal {
                code: RefusalCode::Barred,
                message: SERVER_PROFILE.to_owned(),
            }));
            return;
        }
        let label = self.profile_name(&forward.profile);
        let local = forward.local_port;
        let target = format!("{}:{}", forward.remote_host, forward.remote_port);
        let of = forward.profile.clone();
        let response = self.client.send(Request::AddForward { forward });
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| {
                let answer = match response {
                    Response::Done => {
                        // Only this client may end it unasked.
                        this.client_forward_opened(&of, local);
                        this.note = Some(
                            t!(
                                "notice.ai_forwarded",
                                local = local,
                                target = target,
                                profile = label
                            )
                            .into_owned(),
                        );
                        Ok(Carried::Done)
                    }
                    Response::ForwardRefused { problem } => Err(forward_refusal(problem)),
                    _ => Err(forward_refusal(mimir_proto::ForwardProblem::Refused)),
                };
                let _ = asked.send(answer);
                this.ask_forwards(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// `Tool::RemoveForward`: ends the forward of the profile on that port.
    pub(crate) fn remove_forward_for_client(
        &mut self,
        profile: String,
        local_port: u16,
        asked: access::Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_server_profile(&profile) {
            let _ = asked.send(Err(Refusal {
                code: RefusalCode::Barred,
                message: SERVER_PROFILE.to_owned(),
            }));
            return;
        }
        let label = self.profile_name(&profile);
        // Whatever stands there afterwards is no client's.
        self.forward_is_the_users(&profile, local_port);
        let response = self.client.send(Request::RemoveForward {
            profile,
            local_port,
        });
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| {
                let answer = match response {
                    Response::Done => {
                        this.note = Some(
                            t!(
                                "notice.ai_forward_ended",
                                local = local_port,
                                profile = label
                            )
                            .into_owned(),
                        );
                        Ok(Carried::Done)
                    }
                    Response::ForwardRefused { problem } => Err(forward_refusal(problem)),
                    _ => Err(forward_refusal(mimir_proto::ForwardProblem::Refused)),
                };
                let _ = asked.send(answer);
                this.ask_forwards(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks the core which ports are forwarded and hands that to the page
    /// "SSH", if it is there.
    pub(crate) fn ask_forwards(&mut self, cx: &mut Context<Self>) {
        if self.ssh.is_none() {
            return;
        }
        let response = self.client.send(Request::ListForwards {});
        cx.spawn(async move |this, cx| {
            let forwards = match response.await {
                Response::Forwards { forwards } => forwards,
                _ => Vec::new(),
            };
            let _ = this.update(cx, |this, cx| {
                this.forwards_stand(&forwards);
                if let Some((page, _)) = &this.ssh {
                    page.update(cx, |page, cx| page.set_forwards(forwards, cx));
                }
            });
        })
        .detach();
    }

    /// The page "SSH" asks for a forward: the core opens it, and the page
    /// hears whether it did, and why not.
    pub(super) fn add_forward_from_page(
        &mut self,
        forward: mimir_proto::PortForward,
        cx: &mut Context<Self>,
    ) {
        // What the user opens is the user's (`client_forwards`).
        self.forward_is_the_users(&forward.profile, forward.local_port);
        let response = self.client.send(Request::AddForward { forward });
        cx.spawn(async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| {
                let problem = match response {
                    Response::Done => None,
                    Response::ForwardRefused { problem } => Some(problem),
                    _ => Some(mimir_proto::ForwardProblem::Refused),
                };
                if let Some((page, _)) = &this.ssh {
                    page.update(cx, |page, cx| page.forward_answered(problem, cx));
                }
                this.ask_forwards(cx);
            });
        })
        .detach();
    }

    /// The page "SSH" asks to end a forward.
    pub(super) fn remove_forward_from_page(
        &mut self,
        profile: String,
        local_port: u16,
        cx: &mut Context<Self>,
    ) {
        self.forward_is_the_users(&profile, local_port);
        let response = self.client.send(Request::RemoveForward {
            profile,
            local_port,
        });
        cx.spawn(async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| {
                if let Response::ForwardRefused { problem } = response {
                    // Gone already is what was wanted.
                    if problem != mimir_proto::ForwardProblem::NotForwarded {
                        let reason = crate::ssh_page::forward_problem_text(problem);
                        this.notice =
                            Some(t!("notice.forward_not_ended", reason = reason).into_owned());
                    }
                }
                this.ask_forwards(cx);
                cx.notify();
            });
        })
        .detach();
    }
}
