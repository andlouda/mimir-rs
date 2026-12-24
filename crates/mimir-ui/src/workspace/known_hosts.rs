//! The page "Known hosts" in the window (docs/SPEC.md, "Seite 'Bekannte
//! Hosts' und ein geänderter Host-Schlüssel"; owner's decision D12).
//!
//! It is reached from the page "SSH", and from the line in a pane whose
//! host sent another key than the known one; then it is about that host as
//! well. The window decides nothing: it asks the core what the files say,
//! hands on the user's word to remove one old entry of Mimir's own file,
//! and shows what the core answers. A wish that was refused is said in the
//! core's words, and the files are read again.

use gpui::{prelude::*, ClipboardItem, Context, Entity, Focusable, Window};
use mimir_proto::ssh::ConnectFailure;
use mimir_proto::{PaneId, Request, Response};
use rust_i18n::t;

use super::Workspace;
use crate::known_hosts_page::{Changed, Known, KnownHostsEvent, KnownHostsPage};

impl Workspace {
    /// The page "Known hosts" while it stands in the place of the panes.
    pub fn known_hosts_page(&self) -> Option<&Entity<KnownHostsPage>> {
        self.known_hosts.as_ref().map(|(page, _)| page)
    }

    /// Whether the line of this pane leads to the old entry: its host sent
    /// another key, and `ssh` named its fingerprint.
    pub(super) fn leads_to_known_hosts(&self, pane: PaneId) -> bool {
        matches!(
            self.unreached.get(&pane),
            Some(ConnectFailure::HostKeyChanged {
                fingerprint: Some(_),
                ..
            })
        )
    }

    /// Shows the page in the place of the panes and has the files read. With
    /// a pane it is about the host of that pane, whose key changed.
    pub(super) fn show_known_hosts(
        &mut self,
        about: Option<PaneId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings = None;
        self.ai = None;
        self.vault = None;
        self.hooks = None;
        self.overview = None;
        self.record = None;
        self.past.page = None;
        self.ssh_shown = false;
        self.audit_shown = false;
        // Nothing is taken from an earlier look: the page says that the
        // files are being read until the core has answered.
        let page = cx.new(KnownHostsPage::new);
        let events = cx.subscribe_in(&page, window, Self::handle_known_hosts_event);
        page.focus_handle(cx).focus(window, cx);
        self.known_hosts = Some((page, events));
        self.changed_key_of = about;
        self.tell_open_page(cx);
        self.drag = None;
        self.hovered = None;
        self.read_known_hosts(cx);
        cx.notify();
    }

    /// Asks the core for the files, and for the host whose key changed
    /// where the page is about one.
    fn read_known_hosts(&mut self, cx: &mut Context<Self>) {
        let known = self.client.send(Request::KnownHosts {});
        let about = self.changed_key_of;
        let changed = about.map(|pane| self.client.send(Request::ChangedHostKey { pane }));
        let Some(page) = self.known_hosts_page().map(Entity::downgrade) else {
            return;
        };
        cx.spawn(async move |_, cx| {
            // First what the user came for.
            if let (Some(changed), Some(pane)) = (changed, about) {
                let answer = changed.await;
                let _ = page.update(cx, |page, cx| match answer {
                    Response::ChangedHostKey {
                        host,
                        sent,
                        told_by,
                        old,
                        complete,
                    } => page.set_changed(
                        Some(Changed {
                            pane,
                            host,
                            sent,
                            told_by,
                            old,
                            complete,
                        }),
                        cx,
                    ),
                    Response::Error { message, .. } => {
                        page.set_changed(None, cx);
                        page.set_problem(Some(message), cx);
                    }
                    _ => {}
                });
            }
            let answer = known.await;
            let _ = page.update(cx, |page, cx| match answer {
                Response::KnownHosts {
                    own_file,
                    own_check,
                    own_digest,
                    own,
                    other_lines,
                    others,
                    unread,
                } => page.set_known(
                    Known {
                        own_file: own_file.map(String::from),
                        own_check,
                        own_digest: own_digest.map(String::from),
                        own,
                        other_lines,
                        others,
                        unread,
                    },
                    cx,
                ),
                Response::Error { message, .. } => page.set_problem(Some(message), cx),
                _ => {}
            });
        })
        .detach();
    }

    /// Hands a wish of the page on to the core. Done or refused, the page
    /// shows what the files say now, and why it was refused.
    fn ask_about_known_hosts(&mut self, wish: Request, cx: &mut Context<Self>) {
        let done = self.client.send(wish);
        cx.spawn(async move |this, cx| {
            let answer = done.await;
            let _ = this.update(cx, |this, cx| {
                this.read_known_hosts(cx);
                if let (Response::Error { message, .. }, Some(page)) =
                    (answer, this.known_hosts_page().cloned())
                {
                    page.update(cx, |page, cx| page.set_problem(Some(message), cx));
                }
            });
        })
        .detach();
    }

    fn handle_known_hosts_event(
        &mut self,
        _page: &Entity<KnownHostsPage>,
        event: &KnownHostsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            KnownHostsEvent::Closed => self.close_settings(window, cx),
            KnownHostsEvent::RefreshRequested => self.read_known_hosts(cx),
            KnownHostsEvent::RemoveRequested {
                pane,
                line,
                old,
                sent,
                typed,
            } => {
                let wish = Request::RemoveHostKey {
                    pane: *pane,
                    line: *line,
                    old: old.clone(),
                    sent: sent.clone(),
                    typed: typed.clone(),
                };
                self.ask_about_known_hosts(wish, cx);
            }
            KnownHostsEvent::ConfirmRequested(digest) => {
                let digest = digest.clone();
                self.ask_about_known_hosts(Request::ConfirmKnownHosts { digest }, cx);
            }
            KnownHostsEvent::CommandCopied(command) => {
                cx.write_to_clipboard(ClipboardItem::new_string(command.clone()));
                self.note = Some(t!("known_hosts.copied").into_owned());
                cx.notify();
            }
            // A new pane for the profile; `ssh` asks there about the new
            // key. The pane that failed ran nothing: it goes.
            KnownHostsEvent::ConnectRequested(pane) => {
                let Some(profile) = self.pane_profiles.get(pane).cloned() else {
                    return;
                };
                self.connect(profile, window, cx);
                drop(self.client.send(Request::ClosePane { pane: *pane }));
            }
        }
    }
}
