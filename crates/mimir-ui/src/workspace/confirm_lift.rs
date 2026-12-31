//! The confirmation before the window widens what AI clients reach in a
//! pane (`docs/SPEC.md`, "Aufheben braucht eine Bestätigung"; finding T2 of
//! the threat model, 24 December 2026).
//!
//! Lifting the isolation of a pane (Ctrl+Shift+I, the page "AI") and
//! letting simple AI commands run unasked in one (Ctrl+Shift+X, the menu of
//! a pane, the overview, the page "AI") happened at one key press, and any
//! program of the desktop session that can make a key press could do it.
//! Neither happens at one press or click any more: the window puts a bar at
//! its bottom that says what AI clients will reach, and does nothing until
//! the user says yes there. The safe answer needs nothing: the bar goes
//! with "no", with its time, with the pane, and when the user asks for the
//! same thing again (which only starts its rest anew). A yes counts only
//! once the bar was read to its end and has rested, as with the questions of
//! AI clients (`asking_bar`, shared with the settings presets), and the audit
//! log gets an entry that says how the yes came
//! ([`WorkspaceEvent::Confirmed`]).
//!
//! The bar has its own answer and shares none with the questions of AI
//! clients (finding GF-M1 of the review of this branch): it is answered by
//! a press of the pointer on its buttons, never by Ctrl+Shift+Y or
//! Ctrl+Shift+N. A client keeps a question standing whenever it likes and
//! takes it back whenever it likes, so a shared key could be made to land
//! on the other bar. For the same reason the yes is not offered while a
//! question of a client stands (the bar says to answer that first), the
//! rest starts anew whenever the questions change, and while this bar
//! stands the keys of the questions answer nothing.
//!
//! Making things stricter stays one press: isolating a pane, asking about
//! simple commands again, switching access or a level off.
//!
//! The same bar stands before everything else on the page "AI" that gives
//! an AI more (finding GF-M4): access on, a level on, a higher highest
//! level for a pane, a set of approvals on in a pane, the developer mode
//! and its switch SSH. And the gate holds it: the window tells whoever
//! owns the gate that it asks ([`WorkspaceEvent::WideningAsked`], a
//! ticket), and presents the ticket with the user's yes
//! ([`WorkspaceEvent::Confirmed`]). The gate checks the ticket and its
//! rest itself, writes the entry and only then lets the widening through
//! (`mimir_core::access::Widening`); the window's own rest is the first
//! of two.
//!
//! One bar can ask for several levels at once (`docs/SPEC.md`, "Alle
//! Stufen mit einem Ja"): the action "all levels on" of the page "AI". It
//! names each level on a line of its own, the gate holds one ticket for
//! the list ([`WorkspaceEvent::WideningsAsked`]), and the one yes is for
//! all of them or for none.
//!
//! This does not close made input (a program can press the second chord
//! as well; that waits for the owner's decision on the hardware key,
//! `docs/BLOCKED.md`). It removes the path of one key press, and what was
//! confirmed stands in the log with its way.

use std::time::Duration;

use gpui::{Context, Div, Window};
use mimir_core::access::{usable_client_name, AnswerWay, DeveloperSwitch, ListedClient, Widening};
use mimir_proto::control::Level;
use mimir_proto::PaneId;
use rust_i18n::t;

use super::asking_bar::{Asking, Looked, Names};
use super::{Workspace, WorkspaceEvent};
use crate::ai_page::{as_asked, AiPageEvent};

/// For how long the bar stands without an answer before it goes, as a no.
pub const LIFT_PATIENCE: Duration = Duration::from_secs(60);

/// What the window asks the user to confirm right now.
pub(super) struct Lift {
    /// Tells this bar from one that stood before it, and is its ticket at
    /// the gate.
    id: u64,
    what: Widening,
    /// What else the same yes is asked for, in the order the bar names it:
    /// empty but for the levels the page "AI" wants on all at once, of which
    /// `what` is the first.
    more: Vec<Widening>,
    /// Whether the gate holds the ticket as one for a list, whatever its
    /// length: then anything taken away since the question ends it.
    is_list: bool,
    /// The switch of the page "AI" that asked for it, to be passed on with
    /// the yes; `None` for what the window does itself (an isolation, the
    /// simple commands of a pane).
    page: Option<AiPageEvent>,
    /// How far the user has got with it: a yes waits for that.
    looked: Looked,
}

/// What the bar says.
struct Said {
    asks: String,
    /// One for each thing the one yes is for, where it is for several.
    entries: Vec<String>,
    /// What stands after them.
    then: Option<String>,
    /// The words on its yes.
    yes: String,
}

impl Workspace {
    /// Whether the user has just confirmed this: the one moment in which
    /// the window does it ([`Workspace::answer_lift`]).
    pub(super) fn lift_is_confirmed(&self, what: &Widening) -> bool {
        self.lift_confirmed.as_ref() == Some(what)
    }

    /// Puts the bar before the user in the place of doing it, and tells
    /// the owner of the gate that it asks. One that stands already gives
    /// way: asking twice confirms nothing, it starts the rest anew.
    pub(super) fn ask_to_lift(
        &mut self,
        what: Widening,
        page: Option<AiPageEvent>,
        cx: &mut Context<Self>,
    ) {
        self.put_lift(what, Vec::new(), false, page, cx);
    }

    /// The same for several things with one yes, each named on a line of
    /// its own: all of them or none. Nothing is asked for an empty list.
    fn ask_to_lift_all(&mut self, list: Vec<Widening>, page: AiPageEvent, cx: &mut Context<Self>) {
        let mut list = list.into_iter();
        if let Some(first) = list.next() {
            self.put_lift(first, list.collect(), true, Some(page), cx);
        }
    }

    /// The bar before the user's one switch goes on (`open_mode`): one yes
    /// for the switch and for access and every level that is off, each on a
    /// line of its own. The window does what follows itself
    /// ([`Workspace::open_confirmed`]); no page asked for it.
    pub(super) fn ask_to_open(&mut self, list: Vec<Widening>, cx: &mut Context<Self>) {
        let mut list = list.into_iter();
        if let Some(first) = list.next() {
            self.put_lift(first, list.collect(), true, None, cx);
        }
    }

    /// Whether the bar that stands asks for the user's one switch.
    pub fn lift_asks_to_open(&self) -> bool {
        self.lift_asked_all().contains(&Widening::Open)
    }

    fn put_lift(
        &mut self,
        what: Widening,
        more: Vec<Widening>,
        is_list: bool,
        page: Option<AiPageEvent>,
        cx: &mut Context<Self>,
    ) {
        self.drop_lift(cx);
        self.drop_preset_question(cx);
        self.take_back_void();
        self.lifts_asked = self.lifts_asked.wrapping_add(1);
        let id = self.lifts_asked;
        if is_list {
            let all = std::iter::once(&what).chain(&more);
            cx.emit(WorkspaceEvent::WideningsAsked {
                ticket: id,
                what: all.cloned().collect(),
            });
        } else {
            cx.emit(WorkspaceEvent::WideningAsked {
                ticket: id,
                what: what.clone(),
            });
        }
        self.lifting = Some(Lift {
            id,
            what,
            more,
            is_list,
            page,
            looked: Looked::default(),
        });
        // Without an answer it goes by itself: no yes waits for a click
        // hours later.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LIFT_PATIENCE).await;
            let _ = this.update(cx, |this, cx| {
                if this.lifting.as_ref().is_some_and(|lift| lift.id == id) {
                    this.drop_lift(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Takes the bar away without a yes, and tells the owner of the gate
    /// that its ticket is no longer asked with.
    pub(super) fn drop_lift(&mut self, cx: &mut Context<Self>) {
        if let Some(lift) = self.lifting.take() {
            cx.emit(WorkspaceEvent::WideningDropped { ticket: lift.id });
            cx.notify();
        }
    }

    /// What the window asks the user to confirm, if it asks. For tests and
    /// the test interface.
    pub fn lift_asked(&self) -> Option<Widening> {
        self.lifting.as_ref().map(|lift| lift.what.clone())
    }

    /// Everything the one yes of the bar is asked for, if it stands: one
    /// thing but for the levels asked for all at once. For tests.
    pub fn lift_asked_all(&self) -> Vec<Widening> {
        let lift = self.lifting.iter();
        lift.flat_map(|lift| std::iter::once(&lift.what).chain(&lift.more))
            .cloned()
            .collect()
    }

    /// What the bar says it asks about, if it stands. For tests.
    pub fn lift_says(&self) -> Option<String> {
        let lift = self.lifting.as_ref()?;
        let Said {
            asks,
            entries,
            then,
            ..
        } = self.lift_said(lift);
        let lines: Vec<String> = [asks].into_iter().chain(entries).chain(then).collect();
        Some(lines.join(" "))
    }

    /// A pane is gone: nothing is asked about it any more.
    pub(super) fn lift_gone_with(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        let about_it = self
            .lifting
            .as_ref()
            .is_some_and(|lift| lift.what.pane() == Some(pane.0));
        if about_it {
            self.drop_lift(cx);
        }
    }

    /// A switch of the page "AI" that the window does not decide: passed
    /// on to the owner of the gate at once if it gives an AI nothing more,
    /// and after the user's yes to the bar if it does.
    ///
    /// A level the gate cannot switch on right now is not asked about: a yes to
    /// it would come to nothing. The user hears why, and what helps.
    pub(super) fn page_asks(&mut self, event: &AiPageEvent, cx: &mut Context<Self>) {
        if let (AiPageEvent::LevelToggled(level, true), Some(wait)) =
            (event, self.ai_state.levels_wait)
        {
            if wait.levels.allows(*level) {
                let said = crate::void_texts::level_waits(*level, wait.why);
                self.say_void(said, false, cx);
                return;
            }
        }
        if let AiPageEvent::LevelsOn(levels) = event {
            self.page_asks_for_levels(levels, cx);
            return;
        }
        match self.widening_of_page(event) {
            Some(what) => self.ask_to_lift(what, Some(event.clone()), cx),
            None => cx.emit(WorkspaceEvent::Ai(event.clone())),
        }
    }

    /// The page "AI" wants these levels on with one yes. Asked about are
    /// those of them that are off as the window knows the state, each once,
    /// lowest first; the event that follows the yes names exactly those. If
    /// one of them cannot be switched on right now nothing is asked, as with
    /// its own switch: the yes would come to nothing for all of them. A single
    /// one is asked about as by its own switch.
    fn page_asks_for_levels(&mut self, levels: &[Level], cx: &mut Context<Self>) {
        let off: Vec<Level> = Level::ALL
            .into_iter()
            .filter(|level| levels.contains(level) && !self.ai_state.levels.allows(*level))
            .collect();
        match off.as_slice() {
            [] => {
                self.levels_are_on_already(cx);
                return;
            }
            [level] => {
                self.page_asks(&AiPageEvent::LevelToggled(*level, true), cx);
                return;
            }
            _ => {}
        }
        let waits = self.ai_state.levels_wait;
        let waiting = waits.and_then(|wait| {
            let held = off.iter().find(|level| wait.levels.allows(**level));
            held.map(|level| (*level, wait.why))
        });
        if let Some((level, why)) = waiting {
            let said = crate::void_texts::level_waits(level, why);
            self.say_void(said, false, cx);
            return;
        }
        let list = off.iter().copied().map(Widening::LevelOn).collect();
        self.ask_to_lift_all(list, AiPageEvent::LevelsOn(off), cx);
    }

    /// The page asked for levels this window knows to be on: it showed an
    /// older state. Nothing is asked and nothing given; the page gets the
    /// state of the window, and the user hears why no question came.
    fn levels_are_on_already(&mut self, cx: &mut Context<Self>) {
        let state = self.ai_state.clone();
        if let Some((page, _)) = &self.ai {
            page.update(cx, |page, cx| page.set_state(state, cx));
        }
        self.say_void(t!("notice.levels_on_already").into_owned(), false, cx);
    }

    /// What a switch of the page "AI" would give an AI, as the window knows
    /// the state; the gate decides it again by its own.
    fn widening_of_page(&self, event: &AiPageEvent) -> Option<Widening> {
        match event {
            AiPageEvent::AccessToggled(true) => Some(Widening::AccessOn),
            AiPageEvent::LevelToggled(level, true) => Some(Widening::LevelOn(*level)),
            AiPageEvent::PaneLevelChosen(pane, highest) => {
                let now = self
                    .ai_state
                    .pane_levels
                    .get(pane)
                    .copied()
                    .unwrap_or(Level::Run);
                (*highest > now).then_some(Widening::PaneLevelRaised {
                    pane: *pane,
                    highest: *highest,
                })
            }
            AiPageEvent::PaneSetToggled {
                pane,
                set,
                on: true,
            } => Some(Widening::PaneSetOn {
                pane: *pane,
                set: set.clone(),
            }),
            AiPageEvent::DeveloperChanged(DeveloperSwitch::Mode, true) => {
                Some(Widening::DeveloperOn)
            }
            AiPageEvent::DeveloperChanged(DeveloperSwitch::Ssh, true) => {
                Some(Widening::DeveloperSshOn)
            }
            AiPageEvent::DeveloperChanged(DeveloperSwitch::OffAtStart, false) => {
                Some(Widening::DeveloperStays)
            }
            AiPageEvent::ClientAdded(name, highest) => Some(Widening::ClientMade {
                name: usable_client_name(name)?,
                highest: *highest,
            }),
            AiPageEvent::ClientLevelChosen(client, highest) => {
                let now = self.ai_client(client)?.highest;
                (*highest > now).then(|| Widening::ClientLevelRaised {
                    client: client.clone(),
                    highest: *highest,
                })
            }
            AiPageEvent::ClientsChecked => Some(Widening::ClientsChecked),
            AiPageEvent::ClientUnpinned(client) => Some(Widening::ClientUnpinned {
                client: client.clone(),
            }),
            _ => None,
        }
    }

    /// The user's answer to the bar. A no takes it away at once. A yes
    /// counts only where the bar offers it
    /// ([`Workspace::takes_yes_now`]); then the owner of the gate is told, with the
    /// ticket and the way the yes came, and the window does what was
    /// asked, by the same way as before, which looks at everything once
    /// more. The gate checks the ticket itself and lets nothing through
    /// without it.
    pub(super) fn answer_lift(&mut self, yes: bool, way: AnswerWay, cx: &mut Context<Self>) {
        let Some(lift) = self.lifting.as_ref() else {
            return;
        };
        if !yes {
            self.drop_lift(cx);
            return;
        }
        if !self.takes_yes_now(&lift.looked, cx) {
            return;
        }
        let Some(Lift {
            id,
            what,
            more,
            page,
            ..
        }) = self.lifting.take()
        else {
            return;
        };
        cx.notify();
        if what
            .pane()
            .is_some_and(|pane| !self.panes.contains_key(&PaneId(pane)))
        {
            cx.emit(WorkspaceEvent::WideningDropped { ticket: id });
            return;
        }
        cx.emit(WorkspaceEvent::Confirmed {
            ticket: id,
            what: what.clone(),
            way,
        });
        // The user's one switch, with what was asked beside it: the window
        // passes each on in the order of the list, the switch last.
        if what == Widening::Open || more.contains(&Widening::Open) {
            let all: Vec<Widening> = std::iter::once(what).chain(more).collect();
            self.open_confirmed(&all, cx);
            return;
        }
        self.lift_confirmed = Some(what.clone());
        match (&what, page) {
            (_, Some(event)) => cx.emit(WorkspaceEvent::Ai(event)),
            (Widening::IsolationLifted { pane }, None) => {
                self.isolate_by_user(PaneId(*pane), false, cx)
            }
            (Widening::SimpleCommandsUnasked { pane }, None) => {
                if !self.simple_commands_unasked(PaneId(*pane)) {
                    self.toggle_simple_commands_of(PaneId(*pane), cx);
                }
            }
            (Widening::AutoMode { pane }, None) => self.auto_mode_confirmed(PaneId(*pane), cx),
            // Only the page asks for the others.
            (_, None) => {}
        }
        self.lift_confirmed = None;
    }

    /// Whether the yes of the bar is offered: no question of a client
    /// stands, and the end of the bar's text was in view.
    pub fn lift_is_offered(&self) -> bool {
        let lift = self.lifting.as_ref();
        self.questions.is_empty() && lift.is_some_and(|lift| lift.looked.end_seen())
    }

    /// The questions of clients changed: what the bar has rested does not
    /// count any more.
    pub(super) fn lift_rests_anew(&mut self) {
        if let Some(lift) = &self.lifting {
            lift.looked.rests_anew();
        }
    }

    /// The client with this id as the page "AI" lists it.
    fn ai_client(&self, id: &str) -> Option<&ListedClient> {
        let mut clients = self.ai_state.ai_clients.iter();
        clients.find(|client| client.id == id)
    }

    /// What the bar says: one text but for a list, which has a line for each
    /// of its entries.
    fn lift_said(&self, lift: &Lift) -> Said {
        if !lift.is_list {
            let (asks, yes) = self.lift_words(&lift.what);
            return Said {
                asks,
                entries: Vec::new(),
                then: None,
                yes,
            };
        }
        let asked = std::iter::once(&lift.what).chain(&lift.more);
        let entries = asked.map(|what| match what {
            Widening::LevelOn(level) => crate::ai_page::level_in_short(*level),
            // Anything else is said as its own bar says it.
            other => self.lift_words(other).0,
        });
        // The user's one switch has words of its own around the list: what
        // an open pane is, what still asks, and how it ends.
        let opens = lift.what == Widening::Open || lift.more.contains(&Widening::Open);
        if opens {
            return Said {
                asks: t!("lift.open").into_owned(),
                entries: entries.collect(),
                then: Some(self.open_lift_then()),
                yes: t!("lift.open_yes").into_owned(),
            };
        }
        Said {
            asks: t!("lift.levels").into_owned(),
            entries: entries.collect(),
            then: Some(t!("lift.levels_then").into_owned()),
            yes: t!("lift.levels_yes").into_owned(),
        }
    }

    /// What the bar says for a widening, and the words on its yes.
    fn lift_words(&self, what: &Widening) -> (String, String) {
        // The switch SSH of the developer mode is on already, and comes with
        // the mode.
        let ssh = self.ai_state.developer.ssh;
        let on = || t!("lift.switch_on").into_owned();
        // What the user called it; an entry is a file: data.
        let named = |id: &str| {
            let name = self.ai_client(id).map_or(id, |client| client.name.as_str());
            as_asked(name)
        };
        match what {
            Widening::IsolationLifted { pane } => (
                t!("lift.isolation", pane = *pane).into_owned(),
                t!("lift.isolation_yes").into_owned(),
            ),
            Widening::SimpleCommandsUnasked { pane } => (
                t!("lift.simple", pane = *pane).into_owned(),
                t!("lift.simple_yes").into_owned(),
            ),
            // Where the pane runs is said by the window from what it knows
            // itself; nothing a program or a client wrote stands in it.
            Widening::AutoMode { pane } => (
                self.auto_lift_words(PaneId(*pane)),
                t!("lift.auto_yes").into_owned(),
            ),
            // As a line of its list; alone it is never asked.
            Widening::Open => (
                t!("lift.open_entry").into_owned(),
                t!("lift.open_yes").into_owned(),
            ),
            // Without a client nobody can connect: said here, where the user
            // switches it on.
            Widening::AccessOn => {
                let says = if self.ai_state.lets_nobody_in() {
                    [t!("lift.access"), t!("lift.access_no_client")].join(" ")
                } else {
                    t!("lift.access").into_owned()
                };
                (says, on())
            }
            Widening::ClientMade { name, highest } => (
                t!(
                    "lift.client_made",
                    name = as_asked(name),
                    level = highest.number()
                )
                .into_owned(),
                t!("lift.client_made_yes").into_owned(),
            ),
            Widening::ClientLevelRaised { client, highest } => (
                t!(
                    "lift.client_level",
                    name = named(client),
                    level = highest.number()
                )
                .into_owned(),
                on(),
            ),
            Widening::ClientUnpinned { client } => (
                t!("lift.client_unpin", name = named(client)).into_owned(),
                t!("lift.client_unpin_yes").into_owned(),
            ),
            Widening::ClientsChecked => (
                t!("lift.clients_checked").into_owned(),
                t!("lift.clients_checked_yes").into_owned(),
            ),
            Widening::LevelOn(level) => {
                (t!("lift.level", level = level.number()).into_owned(), on())
            }
            Widening::PaneLevelRaised { pane, highest } => (
                t!("lift.pane_level", pane = *pane, level = highest.number()).into_owned(),
                on(),
            ),
            Widening::PaneSetOn { pane, .. } => {
                (t!("lift.pane_set", pane = *pane).into_owned(), on())
            }
            Widening::DeveloperOn if ssh => {
                let says = [t!("lift.developer"), t!("lift.developer_with_ssh")];
                (says.join(" "), on())
            }
            Widening::DeveloperOn => (t!("lift.developer").into_owned(), on()),
            Widening::DeveloperStays => (
                t!("lift.developer_stays").into_owned(),
                t!("lift.developer_stays_yes").into_owned(),
            ),
            Widening::DeveloperSshOn => (t!("lift.developer_ssh").into_owned(), on()),
            // Asked by a preset alone, in a bar of its own (`presets`).
            Widening::StandingCounts(list) => {
                (crate::preset_view::comes_back(list).join(" "), on())
            }
        }
    }

    /// The bar with what is to be confirmed, if anything is.
    pub(super) fn lift_bar(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let lift = self.lifting.as_ref()?;
        let said = self.lift_said(lift);
        let asking = Asking {
            id: lift.id,
            names: Names {
                bar: "lift",
                text: "lift-text",
                line: "lift-line",
                no: "lift-keep",
                yes: "lift-confirm",
            },
            asks: said.asks,
            entries: said.entries,
            then: said.then,
            no: t!("lift.keep").into_owned(),
            yes: said.yes,
            answer: |this, yes, cx| this.answer_lift(yes, AnswerWay::Click, cx),
        };
        Some(self.asking_bar(asking, &lift.looked, window, cx))
    }
}
