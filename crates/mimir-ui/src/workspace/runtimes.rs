//! What panes run in, for the window (`docs/SPEC.md`, "Laufzeit eines
//! Panes"): the page Settings gets what the core says, the user's choice goes
//! to the core and into the settings, and one pane is opened without a box
//! where the user asks for it by a click.

use mimir_proto::PaneRuntime;

use super::*;
use crate::runtime_view::RuntimeState;

impl Workspace {
    /// A pane was not opened, or not opened again, for want of a box.
    pub(super) fn say_no_box(&mut self, why: mimir_proto::WhyNoBox, link: Option<&str>) {
        self.notice = Some(crate::runtime_view::not_opened(why, link));
    }

    /// The core says what a pane it has just opened runs in: a box is a tag of
    /// the pane.
    pub(super) fn pane_runs_in(&mut self, runs: mimir_proto::PaneRunsIn, cx: &mut Context<Self>) {
        let changed = match runs.runtime {
            PaneRuntime::Box => self.boxed.insert(runs.pane),
            PaneRuntime::Plain => self.boxed.remove(&runs.pane),
        };
        if changed {
            self.update_sidebar(cx);
            cx.notify();
        }
    }

    /// The box of a pane names no sender any more: said for each pane on its
    /// own (`super::said`), and gone with the pane.
    pub(super) fn say_senders_unnamed(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        let is_said = self.box_senders.iter().any(|(said, _)| *said == pane);
        if is_said || !self.panes.contains_key(&pane) {
            return;
        }
        let words = t!("notice.box_senders_unnamed", pane = pane.0).into_owned();
        self.box_senders.push((pane, words));
        cx.notify();
    }

    /// Asks the core what every pane runs in, for the page Settings.
    pub(super) fn ask_runtimes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let response = self.client.send(Request::PaneRuntimes {});
        cx.spawn_in(window, async move |this, cx| {
            let response = response.await;
            let _ = this.update(cx, |this, cx| {
                let Response::PaneRuntimes {
                    set,
                    no_box,
                    link,
                    panes,
                } = response
                else {
                    return;
                };
                let state = RuntimeState {
                    set,
                    no_box,
                    link,
                    panes,
                };
                if let Some((page, _)) = &this.ai {
                    let state = state.clone();
                    page.update(cx, |page, cx| page.set_runtimes(state, cx));
                }
                if let Some((page, _)) = &this.settings {
                    let display = std::env::var_os("DISPLAY").is_some_and(|name| !name.is_empty());
                    page.update(cx, |page, cx| page.set_runtimes(state, display, cx));
                }
            });
        })
        .detach();
    }

    /// The user chose what new panes run in: the core is told, and the choice
    /// is kept. Where it cannot be kept, the user hears that it ends with
    /// this run.
    pub(super) fn choose_pane_runtime(
        &mut self,
        runtime: PaneRuntime,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kept = match &self.text_size_entries {
            Some(entries) => entries
                .save_pane_runtime(runtime)
                .map_err(|error| error.to_string()),
            None => Err(t!("notice.runtime_no_place").into_owned()),
        };
        if let Err(reason) = kept {
            self.notice = Some(t!("notice.runtime_not_kept", reason = reason).into_owned());
        }
        let told = self.client.send(Request::SetPaneRuntime { runtime });
        cx.spawn_in(window, async move |this, cx| {
            let _ = told.await;
            // What holds is the core's to say, and not what was clicked.
            let _ = this.update_in(cx, |this, window, cx| this.ask_runtimes(window, cx));
        })
        .detach();
        cx.notify();
    }

    /// The user wants one pane without a box. Only from their own click: no
    /// call of a client leads here.
    pub(super) fn open_without_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_settings(window, cx);
        self.wished_runtime = Some(PaneRuntime::Plain);
        self.open_pane(None, window, cx);
        // For that pane and no other, also if none was asked for.
        self.wished_runtime = None;
    }

    /// The request for a new pane: in what the user asked for it alone; in a
    /// box for one a client opens, whatever is set, wherever this machine
    /// makes one; else in what is set. A client has no way to ask for one
    /// without a box. `directory`: where the gate said that a client's pane
    /// begins; else at home.
    pub(super) fn request_for_pane(
        &mut self,
        session: Option<String>,
        by_client: bool,
        directory: Option<String>,
    ) -> Request {
        let (columns, rows) = (FIRST_COLUMNS, FIRST_ROWS);
        // A session that runs already keeps what it has.
        let is_new = session
            .as_ref()
            .is_none_or(|name| self.made_here.contains(name));
        let for_client =
            (by_client && is_new && !self.machine_has_no_box).then_some(PaneRuntime::Box);
        match self.wished_runtime.take().or(for_client) {
            Some(runtime) => Request::OpenPaneIn {
                runtime,
                command: None,
                directory,
                session,
                columns,
                rows,
            },
            None => Request::OpenPane {
                command: None,
                directory,
                session,
                columns,
                rows,
            },
        }
    }
}
