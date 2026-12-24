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
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{AppContext as _, Context, Entity, Focusable, Subscription, Window};
use mimir_core::access::{Carried, Refusal};
use mimir_proto::control::{AgentSessionInfo, RefusalCode, THIS_MACHINE};
use mimir_proto::{ErrorCode, PaneId, Request, Response};
use rust_i18n::t;
use tokio::sync::oneshot;

use super::{access, Workspace};
use crate::sessions_page::{Listing, Machine, SessionsPage, SessionsPageEvent};
use crate::split::Edge;

/// What a client is told for a session that is not there, is not one it
/// may know of, or is on no machine the window knows.
const NO_SUCH_SESSION: &str = "There is no such session.";

/// How long, and how often, the window asks the core to type the command
/// that resumes a session while the shell of its pane does not wait yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Patience {
    /// How long to rest between two tries at first.
    pub fast_every: Duration,
    /// For how long the tries come that fast.
    pub fast_for: Duration,
    /// How long to rest between two tries after that.
    pub slow_every: Duration,
    /// After how long in all the window gives up: by the clock, from the
    /// moment the wish began, with the time the core takes to answer.
    pub all: Duration,
}

impl Default for Patience {
    /// Every half second for ten seconds, then every two seconds, for two
    /// minutes in all: a login with a password takes that long.
    fn default() -> Self {
        Self {
            fast_every: Duration::from_millis(500),
            fast_for: Duration::from_secs(10),
            slow_every: Duration::from_secs(2),
            all: Duration::from_secs(120),
        }
    }
}

impl Patience {
    /// How long to rest before the next try, this long after the wish
    /// began; `None` once the time is over. Never beyond the end of it.
    fn rest_after(&self, passed: Duration) -> Option<Duration> {
        let left = self.all.checked_sub(passed).filter(|left| !left.is_zero())?;
        let rest = if passed < self.fast_for {
            self.fast_every
        } else {
            self.slow_every
        };
        Some(rest.min(left))
    }
}

/// A session to resume, as the core listed it: where its file is kept and
/// its id. Nothing out of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Wanted {
    pub(super) project: String,
    pub(super) session: String,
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
}

/// What the loop of a wish does next.
enum Step<T> {
    Ask(T),
    Park,
    End,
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

    /// Ends the wish that stands at a pane, and says whether there was one
    /// that was still asking the core.
    fn typed_first(&mut self, pane: PaneId) -> bool {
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
        } => Listing::Answered {
            connected,
            readable,
            sessions,
            more,
            now_ms: now_ms(),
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
        },
    }
}

fn refusal(code: RefusalCode, words: &str) -> Refusal {
    Refusal {
        code,
        message: words.to_owned(),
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
        if self.past.typed_first(pane) {
            self.notice = Some(t!("notice.resume_typed_first", pane = pane.0).into_owned());
            cx.notify();
        }
    }

    /// How many panes a line is still to be typed into, the ones that
    /// wait for the user's answer to a question included. For tests.
    pub fn resume_wishes(&self) -> usize {
        self.past.typing.len()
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
                self.ask_for_sessions(None, cx);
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
            }
            SessionsPageEvent::ResumeRequested {
                profile,
                project,
                session,
                pane,
            } => {
                let wanted = Wanted {
                    project: project.clone(),
                    session: session.clone(),
                };
                self.resume(profile.clone(), wanted, *pane, window, cx);
            }
        }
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
                    Response::Error { code, message } => break Typing::Refused(code, message),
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
                        // has answered; a client's ends here.
                        Some(wish) if outcome == Typing::Parked && !by_client => {
                            wish.parked = true;
                        }
                        _ => {
                            this.past.typing.remove(&pane);
                        }
                    }
                }
                // The words name the pane and the core's reason, never the
                // command or anything out of the session.
                match &outcome {
                    Typing::Typed | Typing::Dropped | Typing::Parked => {}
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
