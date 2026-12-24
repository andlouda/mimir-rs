//! The page "Sessions" in the window, and resuming an earlier session of
//! Claude Code (docs/SPEC.md, "Seite Sitzungen: frühere Sitzungen
//! fortsetzen" and "Werkzeuge für frühere Sitzungen").
//!
//! The window decides nothing here and builds nothing:
//!
//! - **The list** is the core's answer to `Request::AgentSessions`, asked
//!   when the page is opened, when a machine is chosen and on "Read again".
//! - **A pane** for a session is opened on the way every pane is opened:
//!   on this machine as a new pane is, on a host as "Connect" at its
//!   profile does. There is no second way to open a pane.
//! - **The command** is the core's: the window names the session
//!   (`Request::TypeResume`) and never sees a directory or a line. The core
//!   types only into a shell that waits at its prompt, so the window asks
//!   again and again until it does, for at most [`Patience::all`] by the
//!   clock ([`Workspace::type_resume`]), and no more once the user has
//!   typed into the pane. Given up or refused, the notice line
//!   says that nothing was typed; it never holds the command or anything
//!   out of a session file.
//! - **A session a pane shows already** is not started twice: that pane
//!   gets the keyboard.
//!
//! # For AI clients
//!
//! `list_agent_sessions` and `resume_agent_session` do the same, with every
//! request sent to the core as a client's: the core then leaves out what
//! stands in a session file, and the gate has asked the user before a
//! session is resumed. The window names every pane that shows a session;
//! the gate leaves out what a client may not know. An isolated pane is
//! never typed into for a client, and never answered with.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{AppContext as _, Context, Entity, Focusable, Subscription, Window};
use mimir_core::access::{Carried, Refusal};
use mimir_proto::{ErrorCode, PaneId, Request, Response, Said};
use rust_i18n::t;
use tokio::sync::oneshot;

use super::Workspace;
use crate::overview_page::{agent_state_text, waits_text, Project};
use crate::sessions_page::{Listing, Machine, Running, SessionsPage, SessionsPageEvent};
use crate::split::Edge;

mod for_clients;
mod records;
mod wishes;

pub(super) use for_clients::LineKnown;
pub use wishes::Patience;
use wishes::Step;

/// A session to resume, as the core listed it: where its file is kept and
/// its id. Nothing out of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Wanted {
    pub(super) project: String,
    pub(super) session: String,
    /// The line that was shown to whoever said yes: the row's on the
    /// page, or the one in the question about a client's call. It goes to
    /// the core with every request, which sends its own line only if it
    /// is exactly this one (finding R3-M1 of the review of 25 December
    /// 2026). `None` where the page showed none and asked the user first.
    /// The window compares nothing and builds nothing.
    pub(super) line: Option<String>,
    /// The pane begins isolated: the session ran isolated, or Mimir could
    /// not tell (finding R3-M2). Never for a client's wish.
    pub(super) isolated: bool,
    /// It is the one further try of a wish whose first pane had taken
    /// text ([`Workspace::resume_in_one_more_pane`]): no third follows.
    again: bool,
}

impl Wanted {
    /// The session of this name, with no line shown yet and a pane like
    /// any other.
    pub(super) fn named(project: String, session: String) -> Self {
        Self {
            project,
            session,
            line: None,
            isolated: false,
            again: false,
        }
    }
}

/// Where the window hears which pane was opened for a call, or why none
/// was.
pub(super) type NewPane = oneshot::Receiver<Result<Carried, Refusal>>;

/// How typing the command into a pane ended.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Typing {
    /// The line stands in the pane.
    Typed,
    /// The shell did not wait at its prompt in time.
    GivenUp,
    /// The core refused for good, with this code and in these words.
    Refused(ErrorCode, String),
    /// The pane is gone, or another resume was started for it: nothing to
    /// say.
    Dropped,
    /// The pane asks the user something before its login and will never
    /// have a shell: the wish waits at it for the answer, and the core is
    /// not asked meanwhile.
    Parked,
    /// The core refused because the user had typed into the pane on a
    /// host (a password to `ssh`): the wish goes on to one more pane
    /// ([`Workspace::resume_in_one_more_pane`]).
    TypedFirst,
}

/// A wish to have the line typed into a pane.
struct Wish {
    /// The number of its try: a newer one for the same pane ends it.
    number: u64,
    wanted: Wanted,
    /// A client's wish: it never goes on to another pane.
    by_client: bool,
    /// It waits for the user's answer to what the pane asks.
    parked: bool,
    /// The user typed into its pane while it stood (a pane on a host,
    /// where that may have been a password to `ssh`).
    typed: bool,
    /// It is the one further try of a wish whose first pane had taken
    /// text: no third pane follows.
    second: bool,
}

/// What the window holds for the page and for resuming.
#[derive(Default)]
pub(super) struct Past {
    /// The page while it stands in the place of the panes.
    pub(super) page: Option<(Entity<SessionsPage>, Subscription)>,
    /// The session of the one connect that `Workspace::resume` starts
    /// right now. It is set right before that call and taken in it
    /// ([`Past::wish_for_connect`]), in one step of the window: it belongs
    /// to its own connect and to no other, whoever else opens a pane on the
    /// same host (finding RS-1 of the review of 24 December 2026). Never
    /// kept from one step to the next.
    next: Option<Wanted>,
    /// The panes a command is to be typed into, each with its wish: one
    /// wish for a pane, and a newer resume for the same pane ends the older
    /// one. A wish goes with its pane.
    typing: HashMap<PaneId, Wish>,
    tries: u64,
    patience: Patience,
    /// The window in which the user chose to resume last: a wish that
    /// goes on to one more pane opens it there.
    window: Option<gpui::AnyWindowHandle>,
    /// The lines that the resumes clients ask for would run, looked up for
    /// the questions that stand (`for_clients.rs`). For the user's eyes in
    /// the question and for nothing else; gone when no question stands.
    pub(super) question_lines: Vec<for_clients::QuestionLine>,
}

impl Past {
    /// The session the connect that begins now is to resume, if the user
    /// asked for one with it. Called by `connect_answered` once the
    /// connect is certain to begin, and by nothing else. A client's
    /// connect takes none, whatever waits.
    ///
    /// `asked_in` is the pane whose question before its login the user
    /// answered with this connect: the user's wish that stood at that pane
    /// goes on to the pane the answer opens, and ends there (finding RS-2
    /// of the review of 24 December 2026). The pane that asked ran nothing
    /// and never has a shell. A client's wish stays where it was.
    pub(super) fn wish_for_connect(
        &mut self,
        asked_in: Option<PaneId>,
        by_client: bool,
    ) -> Option<Wanted> {
        let own = self.next.take();
        if by_client {
            return None;
        }
        let carried = asked_in
            .filter(|pane| self.typing.get(pane).is_some_and(|wish| !wish.by_client))
            .and_then(|pane| self.typing.remove(&pane))
            .map(|wish| wish.wanted);
        own.or(carried)
    }

    /// Whether the wish with this number is still the one of the pane.
    fn is_current(&self, pane: PaneId, number: u64) -> bool {
        self.typing.get(&pane).is_some_and(|wish| wish.number == number)
    }

    /// The user typed into a pane. On this machine the wish that stands at
    /// it ends, and `true` says that one was still asking the core. On a
    /// host (`on_host`) the wish stays and notes it: what was typed may
    /// have been a password to `ssh`, the core decides whether the line may
    /// still go into the pane, and the window goes on from its answer
    /// (finding R3-M6 of the review of 25 December 2026).
    fn typed_first(&mut self, pane: PaneId, on_host: bool) -> bool {
        if on_host {
            if let Some(wish) = self.typing.get_mut(&pane) {
                wish.typed = true;
            }
            return false;
        }
        self.typing.remove(&pane).is_some_and(|wish| !wish.parked)
    }

    /// Ends the wish that stands at a pane, without a word: the user said
    /// no to what the pane asked.
    pub(super) fn end_wish(&mut self, pane: PaneId) {
        self.typing.remove(&pane);
    }
}

/// The time of this machine, in milliseconds since the Unix epoch.
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX))
}

/// The answer of the core about the sessions of a machine, as the page
/// takes it.
fn listing_of(response: Response) -> Listing {
    match response {
        Response::AgentSessions {
            connected,
            readable,
            sessions,
            more,
            marks_unknown,
            marks_why,
        } => Listing::Answered {
            connected,
            readable,
            sessions,
            more,
            now_ms: now_ms(),
            marks_unknown,
            marks_why,
        },
        Response::Error { code, message } => {
            Listing::Refused(crate::refusal::reason(code, &message))
        }
        // Not an answer to this question: nothing is known.
        _ => Listing::Answered {
            connected: false,
            readable: false,
            sessions: Vec::new(),
            more: 0,
            now_ms: now_ms(),
            marks_unknown: false,
            marks_why: None,
        },
    }
}

impl Workspace {
    /// The page "Sessions" while it stands in the place of the panes.
    pub fn sessions_page(&self) -> Option<&Entity<SessionsPage>> {
        self.past.page.as_ref().map(|(page, _)| page)
    }

    /// How long the window keeps asking the core to type a command. For
    /// tests, which do not wait two minutes.
    pub fn set_resume_patience(&mut self, patience: Patience) {
        self.past.patience = patience;
    }

    /// The user typed, pasted or dropped something into a pane. A line
    /// that was still to be typed into it is not typed any more: it would
    /// be added to what the user wrote. The window cannot know whether the
    /// input went to a shell or to a question of `ssh`, and does not type
    /// where it cannot know. A cheap look, and no gate: the input goes its
    /// way whatever this finds.
    pub(super) fn user_typed_into(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        let on_host = self.pane_profiles.contains_key(&pane);
        if self.past.typed_first(pane, on_host) {
            self.notice = Some(t!("notice.resume_typed_first", pane = pane.0).into_owned());
            cx.notify();
        }
    }

    /// How many panes a line is still to be typed into, the ones that
    /// wait for the user's answer to a question included. For tests.
    pub fn resume_wishes(&self) -> usize {
        self.past.typing.len()
    }

    /// The sessions that run in panes right now: the agents of the rows of
    /// the overview, in the order of the sidebar, isolated panes included
    /// with what the overview shows of them. No second source and no
    /// request: what the window holds already.
    fn running_sessions(&self, cx: &gpui::App) -> Vec<Running> {
        self.overview_rows(cx)
            .agents
            .into_iter()
            .map(|line| {
                let state = agent_state_text(line.state);
                Running {
                    pane: line.pane,
                    agent: format!("{} · {}", super::agent_product(line.kind), line.label),
                    state: match waits_text(line.manager) {
                        Some(waits) => format!("{state} · {waits}"),
                        None => state,
                    },
                    project: line.project.map(|project| match project {
                        Project::Folder(name) | Project::Directory(name) => name,
                    }),
                }
            })
            .collect()
    }

    /// Tells the sidebar how many sessions run, for its entry in the foot,
    /// and the page which, if it stands. Called whenever the sidebar is
    /// told its rows anew, so that the three never say different things.
    pub(super) fn tell_running_sessions(&mut self, cx: &mut Context<Self>) {
        let running = self.running_sessions(cx);
        let count = running.len();
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_running_sessions(count, cx));
        if let Some(page) = self.sessions_page().cloned() {
            page.update(cx, |page, cx| page.set_running(running, cx));
        }
    }

    /// The machines whose sessions the page can list: this one, then every
    /// profile a pane of which is open, in the order of the profiles, then
    /// the hosts that stand in the sidebar without a pane because their
    /// connection stands. The same sources the sidebar has.
    fn session_machines(&self) -> Vec<Machine> {
        let with_pane = self
            .profiles
            .iter()
            .map(|profile| profile.id.clone())
            .filter(|id| self.profile_has_pane(id));
        let mut machines = vec![Machine::this()];
        for profile in with_pane.chain(self.hosts_without_pane()) {
            if machines
                .iter()
                .any(|known| known.profile.as_deref() == Some(profile.as_str()))
            {
                continue;
            }
            let label = self.host_label(&profile);
            machines.push(Machine {
                profile: Some(profile),
                label,
            });
        }
        machines
    }

    /// Shows the page in the place of the panes and asks the core for the
    /// sessions of this machine. Open already, it keeps its machine and
    /// what it shows, and gets the keyboard.
    pub(super) fn show_sessions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings = None;
        self.ai = None;
        self.vault = None;
        self.hooks = None;
        self.overview = None;
        self.record = None;
        self.known_hosts = None;
        self.ssh_shown = false;
        self.audit_shown = false;
        let machines = self.session_machines();
        match self.sessions_page().cloned() {
            Some(page) => {
                let gone = page.update(cx, |page, cx| page.set_machines(machines, cx));
                if gone {
                    self.ask_for_sessions(None, cx);
                }
            }
            None => {
                let page = cx.new(|cx| SessionsPage::new(machines, cx));
                let events = cx.subscribe_in(&page, window, Self::handle_sessions_event);
                self.past.page = Some((page, events));
                self.tell_open_page(cx);
                self.tell_running_sessions(cx);
                self.ask_for_sessions(None, cx);
                self.ask_for_isolated_panes(cx);
            }
        }
        // Nothing the pointer held in the panes is there any more.
        self.drag = None;
        self.hovered = None;
        if let Some(page) = self.sessions_page() {
            page.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    /// Asks the core for the sessions of a machine and hands the answer to
    /// the page, if it still stands. Nothing of the answer is kept here.
    fn ask_for_sessions(&mut self, profile: Option<String>, cx: &mut Context<Self>) {
        let Some(page) = self.sessions_page().map(Entity::downgrade) else {
            return;
        };
        let answer = self.client.send(Request::AgentSessions {
            profile: profile.clone(),
        });
        cx.spawn(async move |_, cx| {
            let listing = listing_of(answer.await);
            let _ = page.update(cx, |page, cx| {
                page.set_listing(profile.as_deref(), listing, cx);
            });
        })
        .detach();
    }

    fn handle_sessions_event(
        &mut self,
        _page: &Entity<SessionsPage>,
        event: &SessionsPageEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SessionsPageEvent::Closed => self.close_settings(window, cx),
            SessionsPageEvent::ListRequested(profile) => {
                self.ask_for_sessions(profile.clone(), cx);
                self.ask_for_isolated_panes(cx);
            }
            SessionsPageEvent::ResumeRequested {
                profile,
                project,
                session,
                pane,
            } => {
                // What the row showed, read from the page that showed it:
                // the line, and whether the pane is to begin isolated. A
                // page that is gone showed nothing: no line, isolated.
                let (line, isolated) = self
                    .sessions_page()
                    .map_or((None, true), |page| page.read(cx).resume_terms(project, session));
                let wanted = Wanted {
                    line,
                    isolated,
                    ..Wanted::named(project.clone(), session.clone())
                };
                self.resume(profile.clone(), wanted, *pane, window, cx);
            }
            SessionsPageEvent::PaneRequested(pane) => {
                self.show_pane_of_session(*pane, window, cx);
            }
            SessionsPageEvent::LiftRequested {
                profile,
                project,
                session,
            } => self.lift_mark(profile.clone(), project.clone(), session.clone(), cx),
        }
    }

    /// The user's yes on the page to lifting the mark of a session that
    /// ran isolated: the core is asked, as the user, and decides and logs
    /// it. Lifted, the list is read again; refused, the page says why in
    /// the core's words. Nothing of it is kept here.
    fn lift_mark(
        &mut self,
        profile: Option<String>,
        project: String,
        session: String,
        cx: &mut Context<Self>,
    ) {
        let answer = self.client.send(Request::LiftIsolatedMark {
            profile: profile.clone(),
            project,
            session,
        });
        cx.spawn(async move |this, cx| {
            let refused = match answer.await {
                Response::Done => None,
                Response::Error { code, message } => Some(crate::refusal::reason(code, &message)),
                // No answer to this request: nothing was lifted.
                _ => Some(t!("sessions.lift_no_answer").into_owned()),
            };
            let _ = this.update(cx, |this, cx| {
                let Some(page) = this.sessions_page().cloned() else {
                    return;
                };
                match refused {
                    Some(reason) => page.update(cx, |page, cx| page.set_lift_refused(reason, cx)),
                    None => this.ask_for_sessions(profile, cx),
                }
            });
        })
        .detach();
    }

    /// Gives a pane the keyboard, and brings it back first if it is
    /// minimised. A page in the place of the panes goes.
    fn show_pane_of_session(&mut self, pane: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_minimized(pane) {
            self.restore(pane, window, cx);
        } else {
            self.activate(pane, window, cx);
        }
    }

    /// "Resume" on the page: the pane that shows the session gets the
    /// keyboard; else a pane opens on the machine of the session, on the
    /// way every pane opens, and the core is asked to type the command
    /// into it.
    fn resume(
        &mut self,
        profile: Option<String>,
        wanted: Wanted,
        shown_in: Option<PaneId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(pane) = shown_in.filter(|pane| self.panes.contains_key(pane)) {
            self.show_pane_of_session(pane, window, cx);
            return;
        }
        self.past.window = Some(window.window_handle());
        // The page goes: the new pane is what the user looks at next.
        self.close_settings(window, cx);
        match profile {
            // This machine: a new pane, as the keys for one open it.
            None => {
                let placement = self.active.map(|pane| (pane, Edge::Right));
                let (opened, answered) = oneshot::channel();
                self.open_pane_for(placement, Some(opened), window, cx);
                cx.spawn(async move |this, cx| {
                    // Why no pane opened is said where panes are opened.
                    if let Ok(Ok(Carried::Opened { pane })) = answered.await {
                        let _ = this.update(cx, |this, cx| {
                            this.type_resume(PaneId(pane), wanted, false, None, cx);
                        });
                    }
                })
                .detach();
            }
            // A host: "Connect" at its profile. The connect that begins
            // here takes the session with it (`connect_answered`), and its
            // pane alone gets the line.
            Some(id) => {
                self.past.next = Some(wanted);
                self.connect(id.clone(), window, cx);
                // Not taken: no connect began for it. Either one for this
                // profile is on its way already, the user's or a client's,
                // and its pane is not this wish's; or the profile is gone.
                // Nothing is opened and nothing is kept.
                if self.past.next.take().is_some() {
                    let words = if self.connecting.contains(&id) {
                        t!("notice.resume_connecting")
                    } else {
                        t!("notice.resume_no_pane")
                    };
                    self.notice = Some(words.into_owned());
                    cx.notify();
                }
            }
        }
    }

    /// Asks the core to type the command that resumes `wanted` into `pane`,
    /// again and again while it answers that the shell does not wait yet
    /// (`ErrorCode::Unavailable`), with the rests of [`Patience`]. It stops
    /// at once when the core has typed, refuses for another reason or does
    /// not know the pane any more, and when another resume is started for
    /// the same pane. `done` hears whether the line stands in the pane.
    ///
    /// For a client the request is the client's, and nothing is asked for a
    /// pane that is isolated.
    pub(super) fn type_resume(
        &mut self,
        pane: PaneId,
        wanted: Wanted,
        by_client: bool,
        done: Option<oneshot::Sender<bool>>,
        cx: &mut Context<Self>,
    ) {
        // A session that ran isolated comes back isolated: the pane is
        // isolated the way the user isolates one, before the core is asked
        // anything for it (finding R3-M2). A client's wish never isolates.
        if wanted.isolated && !by_client {
            self.set_isolated(pane, true, cx);
        }
        self.past.tries += 1;
        let number = self.past.tries;
        // A wish that waited at a pane which is gone went with it.
        let open = &self.panes;
        self.past
            .typing
            .retain(|pane, wish| !wish.parked || open.contains_key(pane));
        let wish = Wish {
            number,
            wanted: wanted.clone(),
            by_client,
            parked: false,
            typed: false,
            second: wanted.again,
        };
        self.past.typing.insert(pane, wish);
        let patience = self.past.patience;
        // The clock of the window: the time of the wish is counted by it,
        // with whatever the core takes to answer (finding RS-5 of the
        // review of 24 December 2026). Tests move it.
        let clock = cx.background_executor().clone();
        let began = clock.now();
        cx.spawn(async move |this, cx| {
            let outcome = loop {
                // Looked at before each request and after each answer.
                if patience.rest_after(clock.now().duration_since(began)).is_none() {
                    break Typing::GivenUp;
                }
                let asked = this.update(cx, |this, cx| {
                    // A newer resume for this pane has taken over, the wish
                    // went on to another pane or ended, or the pane was
                    // isolated under a client's hands.
                    let current = this.past.is_current(pane, number);
                    let withheld = by_client && this.isolated.contains(&pane);
                    if !current || withheld {
                        return Step::End;
                    }
                    // The pane asks before its login: no shell comes here.
                    let asks = this
                        .panes
                        .get(&pane)
                        .is_some_and(|shown| shown.view.read(cx).asks_before_login());
                    if asks {
                        return Step::Park;
                    }
                    let request = Request::TypeResume {
                        pane,
                        project: wanted.project.clone(),
                        session: wanted.session.clone(),
                        // The line that was shown, for the core to hold
                        // its own against.
                        expected: wanted.line.clone().map(Said::new),
                    };
                    Step::Ask(if by_client {
                        this.client.send_for_client(request)
                    } else {
                        this.client.send(request)
                    })
                });
                let answer = match asked {
                    Ok(Step::Ask(answer)) => answer,
                    Ok(Step::Park) => break Typing::Parked,
                    Ok(Step::End) | Err(_) => break Typing::Dropped,
                };
                match answer.await {
                    Response::Done => break Typing::Typed,
                    // The shell does not wait yet, or its host cannot tell
                    // yet: later it may.
                    Response::Error {
                        code: ErrorCode::Unavailable,
                        ..
                    } => {}
                    // The pane was closed meanwhile.
                    Response::Error {
                        code: ErrorCode::UnknownPane,
                        ..
                    } => break Typing::Dropped,
                    Response::Error { code, message } => {
                        // Refused for good after the user typed into this
                        // pane on a host: the core takes no line after
                        // text. One more pane, once the login here ended.
                        let goes_on = code == ErrorCode::Invalid
                            && this
                                .update(cx, |this, _| this.past.goes_on_after_text(pane, number))
                                .unwrap_or(false);
                        break if goes_on {
                            Typing::TypedFirst
                        } else {
                            Typing::Refused(code, message)
                        };
                    }
                    // No answer to this request: nothing was typed.
                    _ => break Typing::GivenUp,
                }
                let Some(rest) = patience.rest_after(clock.now().duration_since(began)) else {
                    break Typing::GivenUp;
                };
                clock.timer(rest).await;
            };
            let _ = this.update(cx, |this, cx| {
                if this.past.is_current(pane, number) {
                    match this.past.typing.get_mut(&pane) {
                        // The user's wish stays at the pane until the user
                        // has answered, for no longer than a wish has; a
                        // client's ends here.
                        Some(wish) if outcome == Typing::Parked && !by_client => {
                            wish.parked = true;
                            this.end_parked_wish_in_time(pane, number, cx);
                        }
                        // The wish stays while its further pane is on its
                        // way, so that nothing else takes its place.
                        Some(_) if outcome == Typing::TypedFirst => {
                            this.resume_in_one_more_pane(pane, number, began, cx);
                        }
                        _ => {
                            this.past.typing.remove(&pane);
                        }
                    }
                }
                // The words name the pane and the core's reason, never the
                // command or anything out of the session.
                match &outcome {
                    Typing::Typed | Typing::Dropped | Typing::Parked | Typing::TypedFirst => {}
                    Typing::GivenUp => {
                        this.notice =
                            Some(t!("notice.resume_not_typed", pane = pane.0).into_owned());
                    }
                    Typing::Refused(code, message) => {
                        let reason = crate::refusal::reason(*code, message);
                        this.notice = Some(
                            t!("notice.resume_refused", pane = pane.0, reason = reason)
                                .into_owned(),
                        );
                    }
                }
                cx.notify();
            });
            if let Some(done) = done {
                let _ = done.send(outcome == Typing::Typed);
            }
        })
        .detach();
    }
}
