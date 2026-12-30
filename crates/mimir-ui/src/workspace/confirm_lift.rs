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
//! once the bar has stood for [`ANSWER_REST`], as with the questions of AI
//! clients, and the audit log gets an entry that says how the yes came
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
//! This does not close made input (a program can press the second chord
//! as well; that waits for the owner's decision on the hardware key,
//! `docs/BLOCKED.md`). It removes the path of one key press, and what was
//! confirmed stands in the log with its way.

use std::cell::Cell;
use std::time::Duration;

use gpui::{div, prelude::*, rgb, Context, Div, MouseButton, Window};
use mimir_core::access::{usable_client_name, AnswerWay, DeveloperSwitch, ListedClient, Widening};
use mimir_proto::control::Level;
use mimir_proto::PaneId;
use rust_i18n::t;

use super::{Workspace, WorkspaceEvent};
use crate::ai_page::{as_asked, AiPageEvent};
use crate::answer_rest::{Standing, ANSWER_REST};
use crate::theme;

/// For how long the bar stands without an answer before it goes, as a no.
pub const LIFT_PATIENCE: Duration = Duration::from_secs(60);

/// What the window asks the user to confirm right now.
pub(super) struct Lift {
    /// Tells this bar from one that stood before it, and is its ticket at
    /// the gate.
    id: u64,
    what: Widening,
    /// The switch of the page "AI" that asked for it, to be passed on with
    /// the yes; `None` for what the window does itself (an isolation, the
    /// simple commands of a pane).
    page: Option<AiPageEvent>,
    /// Since when it has stood before the user.
    standing: Cell<Standing>,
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
        self.drop_lift(cx);
        self.drop_preset_question(cx);
        self.take_back_void();
        self.lifts_asked = self.lifts_asked.wrapping_add(1);
        let id = self.lifts_asked;
        cx.emit(WorkspaceEvent::WideningAsked {
            ticket: id,
            what: what.clone(),
        });
        self.lifting = Some(Lift {
            id,
            what,
            page,
            standing: Cell::default(),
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

    /// What the bar says it asks about, if it stands. For tests.
    pub fn lift_says(&self) -> Option<String> {
        let lift = self.lifting.as_ref()?;
        Some(self.lift_words(&lift.what).0)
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
        match self.widening_of_page(event) {
            Some(what) => self.ask_to_lift(what, Some(event.clone()), cx),
            None => cx.emit(WorkspaceEvent::Ai(event.clone())),
        }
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
    /// counts only once the bar has stood before the user for
    /// [`ANSWER_REST`]; then the owner of the gate is told, with the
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
        // Not while a question of a client stands: one at a time, and that
        // one first.
        if !self.questions.is_empty() {
            return;
        }
        // A click got here: the user is at this window, whatever the
        // desktop says of it. Where the bar was never drawn in the active
        // window, the first try starts its time.
        let now = cx.background_executor().now();
        let mut standing = lift.standing.get();
        let first = standing.seen(now);
        lift.standing.set(standing);
        if first {
            self.draw_lift_when_it_counts(cx);
            return;
        }
        if !standing.takes_yes(now) {
            return;
        }
        let Some(Lift { id, what, page, .. }) = self.lifting.take() else {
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
    /// stands.
    pub fn lift_is_offered(&self) -> bool {
        self.lifting.is_some() && self.questions.is_empty()
    }

    /// The questions of clients changed: what the bar has rested does not
    /// count any more.
    pub(super) fn lift_rests_anew(&mut self) {
        if let Some(lift) = &self.lifting {
            lift.standing.set(Standing::default());
        }
    }

    /// Draws the bar anew once its yes counts: until then it is pale.
    fn draw_lift_when_it_counts(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ANSWER_REST).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// The client with this id as the page "AI" lists it.
    fn ai_client(&self, id: &str) -> Option<&ListedClient> {
        let mut clients = self.ai_state.ai_clients.iter();
        clients.find(|client| client.id == id)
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
                if self.is_local_pane(PaneId(*pane)) {
                    t!("lift.auto_local", pane = *pane).into_owned()
                } else {
                    t!("lift.auto_host", pane = *pane).into_owned()
                },
                t!("lift.auto_yes").into_owned(),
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
        let now = cx.background_executor().now();
        let offered = self.questions.is_empty();
        if window.is_window_active() && offered {
            let mut standing = lift.standing.get();
            let first = standing.seen(now);
            lift.standing.set(standing);
            if first {
                self.draw_lift_when_it_counts(cx);
            }
        }
        let counts = offered && lift.standing.get().takes_yes(now);
        let (asks, yes) = self.lift_words(&lift.what);
        let button = |name: &'static str, label: String| {
            div()
                .id(name)
                .debug_selector(move || name.into())
                .flex_none()
                .px(theme::m(theme::PAD))
                .border_1()
                .border_color(rgb(theme::LINE))
                .text_color(rgb(theme::TEXT))
                .hover(|style| style.bg(rgb(theme::SURFACE_RAISED)))
                .child(label)
        };
        // The safe answer stands first and never waits.
        let keep = button("lift-keep", t!("lift.keep").into_owned()).on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window: &mut Window, cx| {
                // The keyboard stays where the user has it.
                window.prevent_default();
                this.answer_lift(false, AnswerWay::Click, cx)
            }),
        );
        // While a question of a client stands the yes is not there at
        // all, and the bar says why.
        let confirm = offered.then(|| {
            button("lift-confirm", yes)
                .when(!counts, |button| button.opacity(0.5))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window: &mut Window, cx| {
                        // The keyboard stays where the user has it.
                        window.prevent_default();
                        this.answer_lift(true, AnswerWay::Click, cx)
                    }),
                )
        });
        let text = if offered {
            format!("{asks} {}", t!("lift.by_click"))
        } else {
            format!("{asks} {}", t!("lift.question_first"))
        };
        Some(
            div()
                .debug_selector(|| "lift".into())
                .flex_shrink_0()
                .flex()
                .items_start()
                .gap(theme::m(theme::PAD))
                .px(theme::m(theme::PAD))
                .py(theme::m(theme::PAD_SMALL))
                .border_t_1()
                .border_color(rgb(theme::LINE))
                .bg(rgb(theme::SURFACE_RAISED))
                .text_color(rgb(theme::TEXT))
                .font_family(theme::PROSE_FONT)
                .text_size(theme::m(theme::PROSE_SIZE))
                .line_height(theme::m(theme::PROSE_LINE))
                .child(div().flex_1().min_w_0().child(text))
                .child(keep)
                .children(confirm),
        )
    }
}
